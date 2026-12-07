//! The built-in language model: a small LLM that runs inside this OS, on
//! this machine's processors, with no other machine involved (the `llm`
//! command). The engine is `beenet::llm`; this file gives it what only the
//! kernel has: the processors, the model file on the disk, the memory.
//!
//! Floating point. The kernel is compiled without it: no kernel code
//! touches the SSE/AVX registers, so interrupts and thread switches do not
//! save them. The engine's assembly loops are the one exception. That is
//! safe because threads only switch where they ask to (never inside a
//! loop), interrupt handlers are kernel code (which leaves the registers
//! alone), and the loops keep nothing in the registers between calls. The
//! registers must be switched on first, on every processor that takes part:
//! `prepare_processor`.
//!
//! A model is a GGUF file in `/data/llm`. Loading reads it into memory
//! whole (SmolLM2 135M: 138 MiB) and adds a cache for the conversation; it
//! stays loaded until `llm unload`. One conversation at a time: a second
//! shell that asks meanwhile is told the model is busy.

use crate::ring::Global;
use crate::storage::Storage;
use crate::{allocator, bootargs, cpu, smp, thread, time};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use beenet::llm::tokenizer::Utf8Stream;
use beenet::llm::{tiny, Event, Level, Model, Sampler, Stop};
use core::arch::asm;

/// Where the models are.
pub const FOLDER: &str = "/data/llm";
/// The model to load when none is named (its name, saved by `llm load`).
pub const CHOICE: &str = "/system/llm";
/// What the model is told before the conversation.
pub const SYSTEM: &str = "You are a helpful assistant. Keep your answers short.";
/// An answer is cut off after this many tokens.
const MAX_NEW: usize = 512;
/// Tokens of conversation the cache is made for, when memory allows.
const MAX_CONTEXT: usize = 2048;
/// Memory that stays free for the rest of the OS when a model loads.
const KEEP_FREE: usize = 48 << 20;
const READ_CHUNK: usize = 1 << 20;
/// A model on the swap disk wants at least this much of its file in memory.
const SWAP_MIN_ROOM: usize = 8 << 20;

/// A model `llm install NAME` knows where to get.
pub struct Offer {
    pub name: &'static str,
    pub about: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// Models from Hugging Face that this engine was tried with. Both are
/// SmolLM2 (Hugging Face's own small chat model, Apache 2.0 license), with
/// 8-bit weights.
pub const CATALOG: &[Offer] = &[
    Offer {
        name: "smol",
        about: "SmolLM2 135M Instruct: quick, short answers, often wrong on facts",
        url: "https://huggingface.co/bartowski/SmolLM2-135M-Instruct-GGUF/resolve/main/SmolLM2-135M-Instruct-Q8_0.gguf",
        bytes: 144_811_360,
        sha256: "5a1395716f7913741cc51d98581b9b1228d80987a9f7d3664106742eb06bba83",
    },
    Offer {
        name: "smol360",
        about: "SmolLM2 360M Instruct: better answers, a third of the speed",
        url: "https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct-GGUF/resolve/main/smollm2-360m-instruct-q8_0.gguf",
        bytes: 386_404_992,
        sha256: "48ab3034d0dd401fbc721eb1df3217902fee7dab9078992d66431f09b7750201",
    },
];

/// The name of the test model that is part of the kernel.
pub const TINY: &str = "tiny";

pub fn offer(name: &str) -> Option<&'static Offer> {
    CATALOG.iter().find(|o| o.name == name)
}

/// A model's name: what its file is called, without ".gguf".
pub fn valid_name(name: &str) -> bool {
    (1..=40).contains(&name.len()) && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn path(name: &str) -> String {
    format!("{FOLDER}/{name}.gguf")
}

/// The name a model fetched from this address gets: its file name in
/// small letters, without ".gguf". None: not the address of a GGUF file.
pub fn name_from_url(url: &str) -> Option<String> {
    let file = url.split(['?', '#']).next()?.rsplit('/').next()?;
    let stem = file.strip_suffix(".gguf").or_else(|| file.strip_suffix(".GGUF"))?;
    let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c.to_ascii_lowercase() } else { '_' }).take(40).collect();
    let name = String::from(name.trim_start_matches('.'));
    valid_name(&name).then_some(name)
}

/// The models on the disk: (name, bytes), by name.
pub fn installed(storage: &mut Storage) -> Vec<(String, u64)> {
    let mut found: Vec<(String, u64)> = storage
        .fs()
        .read_dir(FOLDER)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| Some((String::from(e.name.strip_suffix(".gguf")?), e.size)))
        .filter(|(name, _)| valid_name(name))
        .collect();
    found.sort();
    found
}

/// The model to load when none is named: the saved choice if it is still
/// there, otherwise the first one installed.
pub fn default_model(storage: &mut Storage) -> Option<String> {
    let models = installed(storage);
    let saved = storage.fs().read_file(CHOICE).ok().and_then(|d| String::from_utf8(d).ok());
    let saved = saved.as_deref().map(str::trim).filter(|s| models.iter().any(|(name, _)| name == s));
    saved.map(String::from).or_else(|| models.first().map(|(name, _)| name.clone()))
}

// --- the processors ----------------------------------------------------------------------

/// What the processor can do, by the bits CPUID gives: AVX2 needs AVX2,
/// FMA, and XSAVE to switch the wide registers on.
pub fn level_of(leaf1_ecx: u32, leaf7_ebx: u32) -> Level {
    let has = |bits: u32, bit: u32| bits & (1 << bit) != 0;
    if has(leaf1_ecx, 26) && has(leaf1_ecx, 28) && has(leaf1_ecx, 12) && has(leaf7_ebx, 5) {
        Level::Avx2
    } else {
        Level::Sse2
    }
}

/// The best arithmetic this machine has; the boot flag `llm=plain` or
/// `llm=sse2` asks for less (for testing those paths on any machine).
pub fn level() -> Level {
    let leaf7 = if cpu::cpuid(0, 0).0 >= 7 { cpu::cpuid(7, 0).1 } else { 0 };
    match (bootargs::value("llm"), level_of(cpu::cpuid(1, 0).2, leaf7)) {
        (Some("plain"), _) => Level::Plain,
        (Some("sse2"), _) => Level::Sse2,
        (_, best) => best,
    }
}

/// Switch the SSE registers on for this processor, and the AVX ones for
/// `Level::Avx2` (cheap when they are on already).
pub fn prepare_processor(level: Level) {
    const CR0_MP: u64 = 1 << 1;
    const CR0_EM: u64 = 1 << 2;
    const CR0_TS: u64 = 1 << 3;
    const CR4_OSFXSR: u64 = 1 << 9;
    const CR4_OSXMMEXCPT: u64 = 1 << 10;
    const CR4_OSXSAVE: u64 = 1 << 18;
    if level == Level::Plain {
        return;
    }
    // SAFETY: ring 0. These bits only allow instructions the kernel's own
    // code never uses; nothing that runs already depends on them.
    unsafe {
        let (cr0, cr4): (u64, u64);
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        let wanted = (cr0 & !(CR0_EM | CR0_TS)) | CR0_MP;
        if wanted != cr0 {
            asm!("mov cr0, {}", in(reg) wanted, options(nomem, nostack, preserves_flags));
        }
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
        let wanted = cr4 | CR4_OSFXSR | CR4_OSXMMEXCPT | if level == Level::Avx2 { CR4_OSXSAVE } else { 0 };
        if wanted != cr4 {
            asm!("mov cr4, {}", in(reg) wanted, options(nomem, nostack, preserves_flags));
        }
        if level == Level::Avx2 {
            // XCR0: the x87, SSE and AVX registers exist for us.
            let (low, high): (u32, u32);
            asm!("xgetbv", in("ecx") 0u32, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
            if low & 7 != 7 {
                asm!("xsetbv", in("ecx") 0u32, in("eax") low | 7, in("edx") high, options(nomem, nostack, preserves_flags));
            }
        }
        // Rounding to nearest, no exceptions: what the loops assume.
        let mxcsr: u32 = 0x1F80;
        asm!("ldmxcsr [{}]", in(reg) &mxcsr, options(readonly, nostack, preserves_flags));
    }
}

/// Hand the pieces of a job to all processors, each prepared first.
fn run_at(level: Level) -> impl Fn(usize, &(dyn Fn(usize) + Sync)) {
    move |count, job| {
        smp::run(count, &|piece| {
            prepare_processor(level);
            job(piece)
        })
    }
}

/// Check the engine on this machine with the tiny model that is part of
/// the kernel: for each kind of arithmetic the machine has, the largest
/// difference from the reference's scores (or what went wrong) and how
/// long it took.
pub fn self_test() -> Vec<(Level, Result<f32, String>, u64)> {
    let mut levels = alloc::vec![Level::Plain, Level::Sse2];
    if level() == Level::Avx2 {
        levels.push(Level::Avx2);
    }
    let mut results = Vec::new();
    for level in levels {
        prepare_processor(level);
        let start = time::micros();
        let result = tiny::check(level, &run_at(level));
        results.push((level, result, time::micros() - start));
        thread::yield_now();
    }
    results
}

// --- the loaded model --------------------------------------------------------------------

pub struct Loaded {
    pub name: String,
    pub model: Model,
    /// The first so many tokens of the conversation are the system's
    /// instructions: a new conversation keeps them.
    system: usize,
    /// The model's last answer still needs its closing mark.
    open: bool,
    /// The model's file, when it lives on the swap disk (swap.rs) because
    /// it did not fit in memory. `model` reads from it, so it is the last
    /// field: fields are dropped in this order, and the model must go first.
    swapped: Option<crate::swap::Memory>,
}

/// The loaded model. While a conversation runs it is taken out (`BUSY`):
/// answering waits between tokens, and no reference into a `Global` may
/// be kept across a wait.
static LOADED: Global<Option<Loaded>> = Global::new(None);
static BUSY: Global<bool> = Global::new(false);

/// What `llm` shows about the loaded model.
pub struct Info {
    pub name: String,
    pub title: String,
    pub context: usize,
    pub used: usize,
    pub memory: usize,
    /// Its file lives on the swap disk.
    pub swapped: bool,
}

pub fn info() -> Option<Info> {
    LOADED.get().as_ref().map(|l| Info {
        name: l.name.clone(),
        title: l.model.name.clone(),
        context: l.model.context(),
        used: l.model.history().len(),
        memory: l.model.file_len() + l.model.working_memory(),
        swapped: l.swapped.is_some(),
    })
}

pub fn busy() -> bool {
    *BUSY.get()
}

/// Free the loaded model's memory. False: it is answering right now.
pub fn unload() -> bool {
    if busy() {
        return false;
    }
    *LOADED.get() = None;
    true
}

/// Read a model from the disk and make it the loaded one. `progress` is
/// told (bytes read, of how many) and may stop the reading by answering
/// false.
pub fn load(storage: &mut Storage, name: &str, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> {
    if busy() {
        return Err(String::from("the model is answering in another window"));
    }
    let path = path(name);
    let size = storage.fs().metadata(&path).map_err(|_| format!("no model {name} is installed (see llm list)"))?.size as usize;
    // The old model goes first: two do not fit.
    *LOADED.get() = None;
    let free = allocator::heap_size().saturating_sub(allocator::used());
    // The file, the scales of its weights (an eighth more) and room to talk.
    let beside = size / 8 + (16 << 20);
    let needed = size + beside;
    // A file that does not fit goes to the swap disk when there is one,
    // with as much of it in memory as there is room for.
    let mut swapped = None;
    if free < needed + KEEP_FREE {
        let room = free.saturating_sub(beside + KEEP_FREE);
        if crate::swap::largest_free() >= size as u64 && room >= SWAP_MIN_ROOM {
            swapped = Some(crate::swap::Memory::new(size, room).map_err(|why| format!("{name} does not fit in memory, and on the swap disk: {why}"))?);
        } else {
            let hint = if crate::swap::is_on() { "" } else { " ('swap on' lets a disk stand in for memory)" };
            return Err(format!("{name} needs about {} MiB of memory; {} MiB is free{hint}", (needed + KEEP_FREE) >> 20, free >> 20));
        }
    }
    let mut file = Vec::new();
    // In memory: the file itself. On the swap disk: one piece at a time
    // (the file system must not write into swap memory, see swap.rs).
    let buffer = if swapped.is_some() { READ_CHUNK.min(size) } else { size };
    file.try_reserve_exact(buffer).map_err(|_| String::from("not enough memory in one piece: restart and load the model first"))?;
    file.resize(buffer, 0);
    let mut at = 0;
    while at < size {
        let end = (at + READ_CHUNK).min(size);
        // (the disk is held for one piece at a time: others get their turn)
        let piece = if swapped.is_some() { &mut file[..end - at] } else { &mut file[at..end] };
        let got = storage.fs().read_at(&path, at as u64, piece).map_err(|e| format!("{path}: {e}"))?;
        if got == 0 {
            return Err(format!("{path}: the file ends early"));
        }
        if let Some(memory) = swapped.as_mut() {
            memory.as_mut_slice()[at..at + got].copy_from_slice(&file[..got]);
        }
        at += got;
        if !progress(at as u64, size as u64) {
            return Err(String::from("stopped"));
        }
        thread::yield_now();
    }
    let file: alloc::borrow::Cow<'static, [u8]> = match swapped.as_ref() {
        Some(memory) => {
            // SAFETY: the bytes stay where they are until `swapped` is
            // dropped, which `Loaded` does after the model that reads them.
            alloc::borrow::Cow::Borrowed(unsafe { core::slice::from_raw_parts(memory.as_slice().as_ptr(), memory.len()) })
        }
        None => file.into(),
    };
    let free = allocator::heap_size().saturating_sub(allocator::used());
    let memory = free.saturating_sub(size / 8 + KEEP_FREE);
    // (on a mistake the model does not exist, and `swapped` is dropped here)
    let model = Model::load(file, memory, MAX_CONTEXT).map_err(|why| format!("{path}: {why}"))?;
    *LOADED.get() = Some(Loaded { name: String::from(name), model, system: 0, open: false, swapped });
    Ok(())
}

/// The loaded model, taken out for one conversation; dropping this puts
/// it back.
pub struct Session(Option<Loaded>);

/// Take the loaded model. Err: there is none, or it is busy.
pub fn open() -> Result<Session, &'static str> {
    if busy() {
        return Err("the model is answering in another window");
    }
    let loaded = LOADED.get().take().ok_or("no model is loaded")?;
    *BUSY.get() = true;
    Ok(Session(Some(loaded)))
}

impl Drop for Session {
    fn drop(&mut self) {
        *LOADED.get() = self.0.take();
        *BUSY.get() = false;
    }
}

/// How an answer went.
pub struct Answer {
    pub stop: Stop,
    /// Tokens read (the question) and written (the answer), and how long each took.
    pub read: usize,
    pub wrote: usize,
    pub read_ms: u64,
    pub write_ms: u64,
    /// The conversation had grown too long: it was started anew.
    pub restarted: bool,
}

impl Session {
    /// Forget the conversation (the system's instructions stay).
    pub fn forget(&mut self) {
        let Some(l) = self.0.as_mut() else { return };
        if l.system > 0 && l.model.history().len() >= l.system {
            l.model.rewind(l.system);
        } else {
            l.model.reset();
            l.system = 0;
        }
        l.open = false;
    }

    /// Let the model answer a question, as the next turn of the
    /// conversation. The answer goes to `write` piece by piece; `stop` is
    /// asked between tokens whether to give up (Ctrl+C).
    pub fn ask(&mut self, question: &str, write: &mut dyn FnMut(&str), stop: &mut dyn FnMut() -> bool) -> Result<Answer, String> {
        let level = level();
        prepare_processor(level);
        let run = run_at(level);
        let mut restarted = false;
        loop {
            let Some(l) = self.0.as_mut() else { return Err(String::from("no model is loaded")) };
            let mut prompt = Vec::new();
            if l.model.history().is_empty() {
                let mut turn = Vec::new();
                l.model.turn(None, question, &mut turn);
                l.model.turn(Some(SYSTEM), question, &mut prompt);
                l.system = prompt.len() - turn.len();
            } else {
                if l.open {
                    l.model.end_turn(&mut prompt);
                }
                l.model.turn(None, question, &mut prompt);
            }
            let mut sampler = Sampler::chat(crate::rand::next_u64());
            let mut stream = Utf8Stream::default();
            let (start, mut read_at, mut wrote) = (time::uptime_ms(), None, 0);
            let result = l.model.generate(&prompt, MAX_NEW, &mut sampler, level, &run, &mut |event| {
                match event {
                    Event::Read(done, all) if done == all => read_at = Some(time::uptime_ms()),
                    Event::Read(..) => {}
                    Event::Wrote(piece) => {
                        wrote += 1;
                        let text = stream.push(piece);
                        if !text.is_empty() {
                            write(&text);
                        }
                    }
                }
                thread::yield_now();
                !stop()
            });
            let end = time::uptime_ms();
            l.open = true;
            let all_read = read_at.is_some();
            let stop = match result {
                Ok(stop) => stop,
                Err(why) => {
                    self.forget();
                    return Err(String::from(why));
                }
            };
            if !all_read {
                // The question is not in the cache as a whole: without it
                // the conversation makes no sense to the model.
                let had_more = l.model.history().len() > l.system;
                self.forget();
                if stop == Stop::Full && had_more && !restarted {
                    restarted = true;
                    continue;
                }
                if stop == Stop::Full {
                    return Err(String::from("the question is longer than the model can read"));
                }
            }
            let read_at = read_at.unwrap_or(end);
            return Ok(Answer { stop, read: prompt.len(), wrote, read_ms: read_at - start, write_ms: end - read_at, restarted });
        }
    }
}

/// Keeps the model's words whole at the right edge of the terminal. The
/// answer comes in pieces, mostly a word with the space before it: a piece
/// that would cross the edge starts a new line instead (without its
/// space). Only a word longer than what is left of a line is still cut.
pub struct Wrap {
    width: usize,
    column: usize,
}

impl Wrap {
    pub fn new(width: usize) -> Wrap {
        Wrap { width: width.max(20), column: 0 }
    }

    /// The piece as it should be printed. Control characters other than
    /// the end of a line become spaces.
    pub fn piece(&mut self, text: &str) -> String {
        let mut out = String::new();
        let first_line = text.split('\n').next().unwrap_or("").chars().count();
        let mut chars = text.chars().peekable();
        if text.starts_with(' ') && self.column > 0 && self.column + first_line > self.width {
            out.push('\n');
            self.column = 0;
            chars.next();
        }
        for c in chars {
            let c = if c == '\n' || !c.is_control() { c } else { ' ' };
            out.push(c);
            self.column = if c == '\n' { 0 } else { (self.column + 1) % self.width };
        }
        out
    }

    /// Is the cursor at the start of a line?
    pub fn at_start(&self) -> bool {
        self.column == 0
    }
}

/// "113" tokens a second, or "0.7" when it is less than ten.
pub fn per_second(tokens: usize, ms: u64) -> String {
    let tenths = tokens as u64 * 10_000 / ms.max(1);
    if tenths >= 100 {
        format!("{}", tenths / 10)
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    }
}
