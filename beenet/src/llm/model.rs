//! The model itself: a transformer of the "llama" family (SmolLM2, TinyLlama,
//! Llama ...), run one token at a time.
//!
//! What happens for each token: its row of the embedding table is the
//! starting vector `x` (a few hundred numbers). Every layer then adds two
//! corrections to it. First attention: the vector asks a question (`q`),
//! every earlier token has left a key and a value (`k`, `v`, kept in the
//! cache), and the values of the tokens whose keys fit the question best are
//! mixed in. Then a small network (`gate`, `up`, `down`) works on the vector
//! alone. After the last layer, comparing `x` with every row of the output
//! table gives a score for each token of the vocabulary (the logits): how
//! well it would fit as the next one. [`Sampler`] picks one.
//!
//! Positions are told to attention by rotating pairs of numbers in `q` and
//! `k` by an angle that grows with the position (RoPE).
//!
//! The weights stay where they are in the model file (8-bit numbers in
//! blocks with a scale each: Q8_0); only the scales are copied out.

use super::gguf::{self, half_to_f32, Gguf};
use super::kernels::{self, Level, NEVER, Q8_BLOCK, Q8_WEIGHTS};
use super::tokenizer::Tokenizer;
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Runs `job(0) .. job(count - 1)`, on several processors if there are.
pub type Runner<'a> = &'a (dyn Fn(usize, &(dyn Fn(usize) + Sync)) + 'a);

/// A runner for one processor.
pub fn one_by_one(count: usize, job: &(dyn Fn(usize) + Sync)) {
    (0..count).for_each(job);
}

/// Multiplications in one piece of a matrix job: enough work to be worth
/// handing to another processor.
const PIECE: usize = 96 * 1024;
/// From this many tokens on, the heads of attention run in parallel.
const PARALLEL_HEADS_FROM: usize = 48;

/// The shape of a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Numbers in the vector that travels through the layers.
    pub dim: usize,
    pub layers: usize,
    pub heads: usize,
    /// Heads share keys and values in groups: there are this many.
    pub kv_heads: usize,
    pub head_dim: usize,
    /// Width of each layer's small network.
    pub hidden: usize,
    pub vocab: usize,
    /// Tokens the model was trained to look back over.
    pub trained_context: usize,
    pub eps: f32,
    pub rope_base: f32,
}

impl Config {
    /// Bytes of cache each token of context costs.
    pub fn bytes_per_position(&self) -> usize {
        // Keys and values for every layer, and the rotation tables.
        (self.layers * self.kv_heads * 2 + 2) * self.head_dim * 4
    }
}

enum Weights {
    /// Q8_0 blocks at this place in the file, and their scales.
    Q8(usize, Vec<f32>),
    Plain(Vec<f32>),
}

struct Matrix {
    rows: usize,
    cols: usize,
    weights: Weights,
}

impl Matrix {
    /// `y = rows first.. of this matrix, times x`.
    fn rows_times(&self, level: Level, file: &[u8], first: usize, x: &[f32], y: &mut [f32]) {
        match &self.weights {
            Weights::Q8(at, scales) => {
                let blocks = self.cols / Q8_WEIGHTS;
                let w = &file[at + first * blocks * Q8_BLOCK..][..y.len() * blocks * Q8_BLOCK];
                kernels::matvec_q8(level, y, w, &scales[first * blocks..][..y.len() * blocks], x);
            }
            Weights::Plain(w) => kernels::matvec_f32(level, y, &w[first * self.cols..][..y.len() * self.cols], x),
        }
    }

    /// One row as plain numbers (a token's embedding).
    fn row(&self, file: &[u8], row: usize, out: &mut [f32]) {
        match &self.weights {
            Weights::Q8(at, scales) => {
                let blocks = self.cols / Q8_WEIGHTS;
                for b in 0..blocks {
                    let block = &file[at + (row * blocks + b) * Q8_BLOCK + 2..][..Q8_WEIGHTS];
                    let scale = scales[row * blocks + b];
                    for (out, q) in out[b * Q8_WEIGHTS..][..Q8_WEIGHTS].iter_mut().zip(block) {
                        *out = (*q as i8) as f32 * scale;
                    }
                }
            }
            Weights::Plain(w) => out.copy_from_slice(&w[row * self.cols..][..self.cols]),
        }
    }
}

struct Layer {
    attn_norm: Vec<f32>,
    q: Matrix,
    k: Matrix,
    v: Matrix,
    o: Matrix,
    ffn_norm: Vec<f32>,
    gate: Matrix,
    up: Matrix,
    down: Matrix,
}

/// A place several processors write to, each its own part.
struct Shared(*mut f32);
// SAFETY: the pieces of a job write disjoint ranges (see `times` and `feed`).
unsafe impl Sync for Shared {}

impl Shared {
    /// # Safety
    /// `first..first + len` is inside the buffer and no other piece uses it.
    #[allow(clippy::mut_from_ref)]
    unsafe fn part(&self, first: usize, len: usize) -> &mut [f32] {
        core::slice::from_raw_parts_mut(self.0.add(first), len)
    }
}

/// `y = matrix * x` for several matrices at once, cut into pieces for the
/// runner.
fn times(level: Level, run: Runner, file: &[u8], jobs: &mut [(&Matrix, &[f32], &mut [f32])]) {
    let plan: Vec<(usize, usize, Shared)> = jobs
        .iter_mut()
        .map(|(m, _, y)| {
            let rows_each = (PIECE / m.cols.max(1)).max(1);
            (rows_each, m.rows.div_ceil(rows_each), Shared(y.as_mut_ptr()))
        })
        .collect();
    let jobs = &*jobs;
    let total = plan.iter().map(|p| p.1).sum();
    run(total, &|mut piece| {
        for ((m, x, _), (rows_each, pieces, y)) in jobs.iter().zip(&plan) {
            if piece < *pieces {
                let first = piece * rows_each;
                let rows = (*rows_each).min(m.rows - first);
                // SAFETY: every piece has rows of its own, inside `y`
                // (which `load` made `m.rows` long).
                m.rows_times(level, file, first, x, unsafe { y.part(first, rows) });
                return;
            }
            piece -= pieces;
        }
    });
}

/// A model, loaded and ready, with the conversation so far in its cache.
pub struct Model {
    file: Cow<'static, [u8]>,
    pub config: Config,
    pub tokenizer: Tokenizer,
    /// The name its makers gave it.
    pub name: String,
    embed: Matrix,
    layers: Vec<Layer>,
    out_norm: Vec<f32>,
    /// The output table; models without one use the embedding table.
    output: Option<Matrix>,
    /// Tokens the cache has room for.
    context: usize,
    /// For each position, per pair of numbers: (cos, cos) and (-sin, sin).
    rope_c: Vec<f32>,
    rope_s: Vec<f32>,
    /// Keys and values: [layer][kv head][position][head_dim].
    keys: Vec<f32>,
    values: Vec<f32>,
    /// The tokens fed so far (as many as the cache holds).
    history: Vec<u32>,
    att_scale: f32,
    im_start: Option<u32>,
    im_end: Option<u32>,
    // Working room.
    x: Vec<f32>,
    h: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    att: Vec<f32>,
    delta: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    scores: Vec<f32>,
    logits: Vec<f32>,
}

const NO_MEMORY: &str = "not enough memory";

/// `n` zeros, or an error instead of a crash when memory is short.
fn floats(n: usize) -> Result<Vec<f32>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| String::from(NO_MEMORY))?;
    v.resize(n, 0.0);
    Ok(v)
}

fn vector(gguf: &Gguf, file: &[u8], name: &str, len: usize) -> Result<Vec<f32>, String> {
    let t = gguf.tensor(name).ok_or_else(|| format!("the file lacks {name}"))?;
    if t.kind != gguf::F32 || t.count() != len {
        return Err(format!("{name} is not what this OS expects"));
    }
    let mut out = floats(len)?;
    for (out, bytes) in out.iter_mut().zip(file[t.at..t.at + t.len].chunks_exact(4)) {
        *out = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    }
    Ok(out)
}

fn matrix(gguf: &Gguf, file: &[u8], name: &str, rows: usize, cols: usize) -> Result<Matrix, String> {
    let t = gguf.tensor(name).ok_or_else(|| format!("the file lacks {name}"))?;
    if t.n_dims != 2 || t.dims[0] != cols || t.dims[1] != rows {
        return Err(format!("{name} does not have the shape the file's settings promise"));
    }
    let weights = match t.kind {
        gguf::Q8_0 => {
            let mut scales = floats(rows * cols / Q8_WEIGHTS)?;
            for (scale, block) in scales.iter_mut().zip(file[t.at..t.at + t.len].chunks_exact(Q8_BLOCK)) {
                *scale = half_to_f32(u16::from_le_bytes([block[0], block[1]]));
            }
            Weights::Q8(t.at, scales)
        }
        gguf::F32 => Weights::Plain(vector(gguf, file, name, rows * cols)?),
        _ => return Err(format!("{name} is stored in a number format this OS cannot run (it runs Q8_0 and F32 files)")),
    };
    Ok(Matrix { rows, cols, weights })
}

impl Model {
    /// Make a model of a GGUF file. `memory` is what the conversation cache
    /// may take (bytes): it decides how many tokens the model can look back
    /// over, `max_context` at most.
    pub fn load(file: Cow<'static, [u8]>, memory: usize, max_context: usize) -> Result<Model, String> {
        let gguf = Gguf::parse(&file).map_err(String::from)?;
        match gguf.text("general.architecture") {
            Some("llama") => {}
            Some(other) => return Err(format!("a model of the \"{other}\" family: this OS runs the \"llama\" family (SmolLM2, TinyLlama, ...)")),
            None => return Err(String::from("the file does not say what family of model it is")),
        }
        let tokenizer = Tokenizer::from_gguf(&gguf).map_err(String::from)?;
        let number = |name: &str, range: core::ops::RangeInclusive<i64>| -> Result<usize, String> {
            match gguf.int(name) {
                Some(n) if range.contains(&n) => Ok(n as usize),
                Some(_) => Err(format!("{name} has a value this OS cannot work with")),
                None => Err(format!("the file lacks {name}")),
            }
        };
        let dim = number("llama.embedding_length", 32..=16384)?;
        let layers = number("llama.block_count", 1..=256)?;
        let heads = number("llama.attention.head_count", 1..=1024)?;
        let kv_heads = if gguf.value("llama.attention.head_count_kv").is_some() { number("llama.attention.head_count_kv", 1..=1024)? } else { heads };
        let hidden = number("llama.feed_forward_length", 32..=65536)?;
        let trained_context = number("llama.context_length", 1..=1 << 24)?;
        let head_dim = dim / heads;
        if dim % Q8_WEIGHTS != 0 || hidden % Q8_WEIGHTS != 0 || dim % heads != 0 || heads % kv_heads != 0 || head_dim % 8 != 0 || (kv_heads * head_dim) % Q8_WEIGHTS != 0 {
            return Err(String::from("the model's sizes are not ones this OS can run (they must be multiples of 32)"));
        }
        if gguf.int("llama.rope.dimension_count").is_some_and(|n| n as usize != head_dim) {
            return Err(String::from("the model rotates only part of each head: this OS cannot run that"));
        }
        let config = Config {
            dim,
            layers,
            heads,
            kv_heads,
            head_dim,
            hidden,
            vocab: tokenizer.len(),
            trained_context,
            eps: gguf.float("llama.attention.layer_norm_rms_epsilon").unwrap_or(1e-5),
            rope_base: gguf.float("llama.rope.freq_base").unwrap_or(10000.0),
        };
        let kv_dim = kv_heads * head_dim;
        let embed = matrix(&gguf, &file, "token_embd.weight", config.vocab, dim)?;
        let mut blocks = Vec::new();
        for l in 0..layers {
            let name = |part: &str| format!("blk.{l}.{part}.weight");
            blocks.push(Layer {
                attn_norm: vector(&gguf, &file, &name("attn_norm"), dim)?,
                q: matrix(&gguf, &file, &name("attn_q"), dim, dim)?,
                k: matrix(&gguf, &file, &name("attn_k"), kv_dim, dim)?,
                v: matrix(&gguf, &file, &name("attn_v"), kv_dim, dim)?,
                o: matrix(&gguf, &file, &name("attn_output"), dim, dim)?,
                ffn_norm: vector(&gguf, &file, &name("ffn_norm"), dim)?,
                gate: matrix(&gguf, &file, &name("ffn_gate"), hidden, dim)?,
                up: matrix(&gguf, &file, &name("ffn_up"), hidden, dim)?,
                down: matrix(&gguf, &file, &name("ffn_down"), dim, hidden)?,
            });
        }
        let out_norm = vector(&gguf, &file, "output_norm.weight", dim)?;
        let output = match gguf.tensor("output.weight") {
            Some(_) => Some(matrix(&gguf, &file, "output.weight", config.vocab, dim)?),
            None => None,
        };
        // As much context as the memory allows, in powers of two.
        let limit = max_context.min(trained_context).min(memory / config.bytes_per_position());
        if limit < 32 {
            return Err(String::from(NO_MEMORY));
        }
        let context = 1 << limit.ilog2();
        let (mut rope_c, mut rope_s) = (floats(context * head_dim)?, floats(context * head_dim)?);
        rotations(&config, context, &mut rope_c, &mut rope_s);
        let cache = layers * kv_heads * context * head_dim;
        let find = |piece: &[u8]| tokenizer.find(piece).filter(|t| tokenizer.is_control(*t));
        Ok(Model {
            name: String::from(gguf.text("general.name").unwrap_or("")),
            im_start: find(b"<|im_start|>"),
            im_end: find(b"<|im_end|>"),
            att_scale: (1.0 / kernels::sqrt(head_dim as f64)) as f32,
            embed,
            layers: blocks,
            out_norm,
            output,
            context,
            rope_c,
            rope_s,
            keys: floats(cache)?,
            values: floats(cache)?,
            history: Vec::new(),
            x: floats(dim)?,
            h: floats(dim)?,
            q: floats(dim)?,
            k: floats(kv_dim)?,
            v: floats(kv_dim)?,
            att: floats(dim)?,
            delta: floats(dim)?,
            gate: floats(hidden)?,
            up: floats(hidden)?,
            scores: floats(heads * (context + 4))?,
            logits: floats(config.vocab)?,
            tokenizer,
            config,
            file,
        })
    }

    /// Tokens the model can look back over (what its cache holds).
    pub fn context(&self) -> usize {
        self.context
    }

    /// The tokens of the conversation so far.
    pub fn history(&self) -> &[u32] {
        &self.history
    }

    /// Bytes this model takes besides the file itself.
    pub fn working_memory(&self) -> usize {
        let scales = |m: &Matrix| match &m.weights {
            Weights::Q8(_, s) => s.len(),
            Weights::Plain(w) => w.len(),
        };
        let mut numbers = scales(&self.embed) + self.output.as_ref().map_or(0, scales);
        for l in &self.layers {
            numbers += [&l.q, &l.k, &l.v, &l.o, &l.gate, &l.up, &l.down].iter().map(|m| scales(m)).sum::<usize>();
        }
        numbers += self.keys.len() + self.values.len() + self.rope_c.len() * 2 + self.scores.len() + self.logits.len();
        numbers * 4
    }

    /// The file the model was made of.
    pub fn file_len(&self) -> usize {
        self.file.len()
    }

    /// Forget the conversation.
    pub fn reset(&mut self) {
        self.history.clear();
    }

    /// Forget the conversation after its first `keep` tokens.
    pub fn rewind(&mut self, keep: usize) {
        self.history.truncate(keep);
    }

    /// Scores for the next token (after a `feed` that asked for them).
    pub fn logits(&mut self) -> &mut [f32] {
        &mut self.logits
    }

    /// Does this token end the model's answer?
    pub fn is_end(&self, token: u32) -> bool {
        Some(token) == self.tokenizer.eos || Some(token) == self.im_end || self.tokenizer.piece(token) == b"<|endoftext|>"
    }

    /// Can the model be talked to in turns (does it know the ChatML marks)?
    pub fn chats(&self) -> bool {
        self.im_start.is_some() && self.im_end.is_some()
    }

    /// The tokens of one turn of a conversation, the way the model was
    /// trained to see it (ChatML): the system's instructions (first turn
    /// only), what the user says, and the start of the assistant's answer.
    /// A model that does not know ChatML gets the text as it is.
    pub fn turn(&self, system: Option<&str>, user: &str, out: &mut Vec<u32>) {
        let (Some(start), Some(end)) = (self.im_start, self.im_end) else {
            out.extend(self.tokenizer.bos);
            return self.tokenizer.encode(user, out);
        };
        let mut say = |who: &str, text: &str| {
            out.push(start);
            self.tokenizer.encode(&format!("{who}\n{text}"), out);
            out.push(end);
            self.tokenizer.encode("\n", out);
        };
        if let Some(system) = system {
            say("system", system);
        }
        say("user", user);
        out.push(start);
        self.tokenizer.encode("assistant\n", out);
    }

    /// The tokens that close the assistant's answer, before the next turn.
    pub fn end_turn(&self, out: &mut Vec<u32>) {
        if let Some(end) = self.im_end {
            out.push(end);
            self.tokenizer.encode("\n", out);
        }
    }

    /// Run the model on one more token. With `want_logits`, the scores for
    /// the token after it are worked out too (a fifth of the work, and
    /// only needed after the last token of a prompt).
    pub fn feed(&mut self, token: u32, want_logits: bool, level: Level, run: Runner) -> Result<(), &'static str> {
        let pos = self.history.len();
        if pos >= self.context {
            return Err("the conversation is longer than the model can look back");
        }
        if token as usize >= self.config.vocab {
            return Err("not a token of this model");
        }
        let Model { file, config, embed, layers, keys, values, x, h, q, k, v, att, delta, gate, up, scores, rope_c, rope_s, .. } = self;
        let file: &[u8] = file;
        let (heads, kv_heads, hd, context) = (config.heads, config.kv_heads, config.head_dim, self.context);
        let (rope_c, rope_s) = (&rope_c[pos * hd..][..hd], &rope_s[pos * hd..][..hd]);
        let (att_scale, seen) = (self.att_scale, pos + 1);
        // Room for one head's scores, a multiple of 4 long.
        let room = context + 4;
        embed.row(file, token as usize, x);
        for (l, layer) in layers.iter().enumerate() {
            // Attention.
            kernels::rmsnorm(level, h, x, &layer.attn_norm, config.eps);
            times(level, run, file, &mut [(&layer.q, &h[..], &mut q[..]), (&layer.k, &h[..], &mut k[..]), (&layer.v, &h[..], &mut v[..])]);
            for head in q.chunks_exact_mut(hd) {
                kernels::rope(level, head, rope_c, rope_s);
            }
            let cache = |g: usize| (l * kv_heads + g) * context * hd;
            for g in 0..kv_heads {
                let key = &mut k[g * hd..][..hd];
                kernels::rope(level, key, rope_c, rope_s);
                keys[cache(g) + pos * hd..][..hd].copy_from_slice(key);
                values[cache(g) + pos * hd..][..hd].copy_from_slice(&v[g * hd..][..hd]);
            }
            let (out, all_scores) = (Shared(att.as_mut_ptr()), Shared(scores.as_mut_ptr()));
            let (keys, values, q) = (&*keys, &*values, &*q);
            let one_head = |head: usize| {
                let g = head / (heads / kv_heads);
                // SAFETY: every head has its own part of `att` and `scores`.
                let (out, scores) = unsafe { (out.part(head * hd, hd), all_scores.part(head * room, room)) };
                let padded = seen.next_multiple_of(4);
                kernels::matvec_f32(level, &mut scores[..seen], &keys[cache(g)..][..seen * hd], &q[head * hd..][..hd]);
                scores[seen..padded].fill(NEVER);
                kernels::softmax(level, &mut scores[..padded], att_scale);
                kernels::tmatvec_f32(level, out, &values[cache(g)..][..seen * hd], &scores[..seen]);
            };
            if seen >= PARALLEL_HEADS_FROM {
                run(heads, &one_head);
            } else {
                (0..heads).for_each(one_head);
            }
            times(level, run, file, &mut [(&layer.o, &att[..], &mut delta[..])]);
            kernels::add(level, x, delta);
            // The small network.
            kernels::rmsnorm(level, h, x, &layer.ffn_norm, config.eps);
            times(level, run, file, &mut [(&layer.gate, &h[..], &mut gate[..]), (&layer.up, &h[..], &mut up[..])]);
            kernels::silu_mul(level, gate, up);
            times(level, run, file, &mut [(&layer.down, &gate[..], &mut delta[..])]);
            kernels::add(level, x, delta);
        }
        if want_logits {
            kernels::rmsnorm(level, h, x, &self.out_norm, config.eps);
            times(level, run, file, &mut [(self.output.as_ref().unwrap_or(embed), &h[..], &mut self.logits[..])]);
        }
        self.history.push(token);
        Ok(())
    }

    /// Feed a prompt and let the model write: up to `max_new` tokens, or
    /// until it ends its answer. `on` is told about progress and may stop
    /// it by answering false.
    pub fn generate(&mut self, prompt: &[u32], max_new: usize, sampler: &mut Sampler, level: Level, run: Runner, on: &mut dyn FnMut(Event) -> bool) -> Result<Stop, &'static str> {
        if prompt.is_empty() {
            return Err("nothing to answer");
        }
        if self.history.len() + prompt.len() >= self.context {
            return Ok(Stop::Full);
        }
        for (i, token) in prompt.iter().enumerate() {
            self.feed(*token, i + 1 == prompt.len(), level, run)?;
            if !on(Event::Read(i + 1, prompt.len())) {
                return Ok(Stop::Cancelled);
            }
        }
        for _ in 0..max_new {
            let token = sampler.pick(&mut self.logits, &self.history, level);
            if self.is_end(token) {
                return Ok(Stop::End);
            }
            if self.history.len() >= self.context {
                return Ok(Stop::Full);
            }
            self.feed(token, true, level, run)?;
            if !on(Event::Wrote(self.tokenizer.piece(token))) {
                return Ok(Stop::Cancelled);
            }
        }
        Ok(Stop::Limit)
    }
}

/// Progress of [`Model::generate`].
pub enum Event<'a> {
    /// So many of the prompt's tokens have been read.
    Read(usize, usize),
    /// The model wrote a token: its bytes.
    Wrote(&'a [u8]),
}

/// Why [`Model::generate`] stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The model ended its answer.
    End,
    /// `max_new` tokens were written.
    Limit,
    /// The conversation fills all the model can look back over.
    Full,
    /// The caller stopped it.
    Cancelled,
}

/// The rotation tables: for position p and pair i the angle is
/// p * base^(-2i / head_dim).
fn rotations(config: &Config, context: usize, c: &mut [f32], s: &mut [f32]) {
    let hd = config.head_dim;
    let ln_base = kernels::ln64(config.rope_base as f64);
    for i in 0..hd / 2 {
        let step = kernels::cos_sin64(kernels::exp64(-ln_base * (2 * i) as f64 / hd as f64));
        let (mut cos, mut sin) = (1.0f64, 0.0f64);
        for pos in 0..context {
            let at = pos * hd + 2 * i;
            (c[at], c[at + 1]) = (cos as f32, cos as f32);
            (s[at], s[at + 1]) = (-sin as f32, sin as f32);
            // One step further around the circle.
            (cos, sin) = (cos * step.0 - sin * step.1, sin * step.0 + cos * step.1);
        }
    }
}

/// Picks the next token from the scores.
#[derive(Debug, Clone)]
pub struct Sampler {
    /// 0: always the best-scoring token. Higher: more surprising choices.
    pub temperature: f32,
    /// Only the best so many tokens can be chosen.
    pub top_k: usize,
    /// ... and of those, the most likely ones that together have this
    /// probability.
    pub top_p: f32,
    /// Tokens used in the last `repeat_window` are made less likely by
    /// this factor (1: not at all).
    pub repeat_penalty: f32,
    pub repeat_window: usize,
    /// State of the random numbers.
    pub seed: u64,
}

impl Sampler {
    /// Always the most likely token: the same answer every time.
    pub fn greedy() -> Sampler {
        Sampler { temperature: 0.0, top_k: 1, top_p: 1.0, repeat_penalty: 1.0, repeat_window: 0, seed: 1 }
    }

    /// Settings that suit small chat models.
    pub fn chat(seed: u64) -> Sampler {
        Sampler { temperature: 0.6, top_k: 40, top_p: 0.9, repeat_penalty: 1.1, repeat_window: 64, seed: seed | 1 }
    }

    pub fn pick(&mut self, logits: &mut [f32], history: &[u32], level: Level) -> u32 {
        if self.repeat_penalty != 1.0 {
            for token in &history[history.len().saturating_sub(self.repeat_window)..] {
                if let Some(score) = logits.get_mut(*token as usize) {
                    *score = if *score > 0.0 { *score / self.repeat_penalty } else { *score * self.repeat_penalty };
                }
            }
        }
        // The best `top_k`, best first.
        let k = if self.temperature > 0.0 { self.top_k.clamp(1, 256) } else { 1 };
        let mut best: Vec<(f32, u32)> = Vec::with_capacity(k + 1);
        for (token, score) in logits.iter().enumerate() {
            if best.len() < k || best.last().is_some_and(|worst| *score > worst.0) {
                let at = best.iter().position(|b| *score > b.0).unwrap_or(best.len());
                best.insert(at, (*score, token as u32));
                best.truncate(k);
            }
        }
        if best.len() <= 1 {
            return best.first().map_or(0, |b| b.1);
        }
        let mut p = [NEVER; 256];
        for (p, b) in p.iter_mut().zip(&best) {
            *p = b.0;
        }
        let p = &mut p[..best.len().next_multiple_of(4)];
        kernels::softmax(level, p, 1.0 / self.temperature);
        // The most likely ones that together reach `top_p`.
        let (mut kept, mut total) = (0, 0.0f32);
        while kept < best.len() && (kept == 0 || total < self.top_p) {
            total += p[kept];
            kept += 1;
        }
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        let mut dart = (self.seed >> 40) as f32 / (1u64 << 24) as f32 * total;
        for (p, b) in p.iter().zip(&best).take(kept) {
            dart -= p;
            if dart < 0.0 {
                return b.1;
            }
        }
        best[0].1
    }
}
