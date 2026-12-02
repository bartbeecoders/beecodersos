//! The tiny test model that comes with the OS, and the check that uses it.
//!
//! `tiny.gguf` (made by tools/llm/reference.py) is a model file like any
//! other: the same format, layers and arithmetic as SmolLM2, only 64
//! numbers wide and two layers deep, with random weights. Its vocabulary is
//! built so that it gives one answer to everything: [`ANSWER`]. So the whole
//! path can be tested without a 140 MiB download: reading the file, the
//! tokenizer, every loop of the arithmetic, on every processor.
//!
//! `tiny.golden` holds what a second implementation (numpy, in that Python
//! file) computes for [`USER`]'s question: the prompt's tokens and the score
//! of every token after it. [`check`] compares.

use super::model::{Event, Model, Runner, Sampler, Stop};
use super::tokenizer::Utf8Stream;
use super::Level;
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const MODEL: &[u8] = include_bytes!("tiny.gguf");
const GOLDEN: &[u8] = include_bytes!("tiny.golden");

pub const SYSTEM: &str = "You are the test model of BeeCodersOs.";
pub const USER: &str = "hello bee, are you there? It's 2026!";
/// What the tiny model says, whatever it is asked.
pub const ANSWER: &str = "Hello! I am the tiny test model that comes with BeeCodersOs.";

/// Scores may differ this much from the reference's: the two add up their
/// numbers in different orders (the reference's range from -30 to 60).
const TOLERANCE: f32 = 0.005;

/// Load the tiny model.
pub fn load() -> Result<Model, String> {
    Model::load(Cow::Borrowed(MODEL), 1 << 20, 512)
}

/// Run the tiny model with this kind of arithmetic and compare with the
/// reference: the tokens of the prompt, every score after it, and the
/// answer it then writes (twice: a second question in the same
/// conversation). Ok: the largest difference between the scores.
pub fn check(level: Level, run: Runner) -> Result<f32, String> {
    let word = |i: usize| GOLDEN.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let count = word(0).ok_or("no reference")? as usize;
    let mut model = load()?;
    let mut prompt = Vec::new();
    model.turn(Some(SYSTEM), USER, &mut prompt);
    if prompt.len() != count || prompt.iter().enumerate().any(|(i, t)| word(1 + i) != Some(*t)) {
        return Err(format!("the prompt's tokens differ from the reference's: {prompt:?}"));
    }
    for (i, token) in prompt.iter().enumerate() {
        model.feed(*token, i + 1 == count, level, run)?;
    }
    let mut worst = 0.0f32;
    for (i, score) in model.logits().iter().enumerate() {
        let expected = f32::from_bits(word(1 + count + i).ok_or("the reference is cut short")?);
        let off = if *score > expected { *score - expected } else { expected - *score };
        // (written so that a score that is not a number fails too)
        if !(off <= TOLERANCE) {
            return Err(format!("the score of token {i} is {score}, the reference has {expected}"));
        }
        worst = if off > worst { off } else { worst };
    }
    // The answer, picked with chance in play: the right tokens win by far.
    model.reset();
    let mut sampler = Sampler::chat(2026);
    for round in 0..2 {
        if round == 1 {
            prompt.clear();
            model.end_turn(&mut prompt);
            model.turn(None, "and again?", &mut prompt);
        }
        let (mut text, mut stream) = (String::new(), Utf8Stream::default());
        let stop = model.generate(&prompt, 40, &mut sampler, level, run, &mut |event| {
            if let Event::Wrote(piece) = event {
                text.push_str(&stream.push(piece));
            }
            true
        })?;
        if stop != Stop::End || text != ANSWER {
            return Err(format!("the model answered {text:?} ({stop:?})"));
        }
    }
    Ok(worst)
}

#[cfg(test)]
mod tests {
    use super::super::model::one_by_one;
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn every_kind_of_arithmetic_matches_the_reference() {
        let mut levels = vec![Level::Plain, Level::Sse2];
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            levels.push(Level::Avx2);
        }
        for level in levels {
            let worst = check(level, &one_by_one).unwrap_or_else(|why| panic!("{}: {why}", level.name()));
            assert!(worst < TOLERANCE / 5.0, "{}: off by {worst}", level.name());
        }
    }

    #[test]
    fn pieces_on_several_processors_at_once() {
        let pieces = AtomicUsize::new(0);
        let threads = |count: usize, job: &(dyn Fn(usize) + Sync)| {
            pieces.fetch_add(count, Ordering::SeqCst);
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..3 {
                    s.spawn(|| loop {
                        let piece = next.fetch_add(1, Ordering::SeqCst);
                        if piece >= count {
                            break;
                        }
                        job(piece);
                    });
                }
            });
        };
        check(Level::Sse2, &threads).unwrap();
        // The prompt is long enough for attention to be handed out too.
        assert!(pieces.load(Ordering::SeqCst) > 1000);
    }

    #[test]
    fn a_conversation_has_an_end() {
        let mut model = load().unwrap();
        assert_eq!(model.context(), 512);
        assert!(model.chats());
        let mut prompt = Vec::new();
        model.turn(Some(SYSTEM), USER, &mut prompt);
        let mut sampler = Sampler::greedy();
        // Stopped by the caller, by the limit, and by the cache being full.
        let mut wrote = 0;
        let stop = model.generate(&prompt, 40, &mut sampler, Level::Sse2, &one_by_one, &mut |e| {
            wrote += usize::from(matches!(e, Event::Wrote(_)));
            wrote < 3
        });
        assert_eq!((stop, wrote), (Ok(Stop::Cancelled), 3));
        model.reset();
        assert_eq!(model.generate(&prompt, 5, &mut sampler, Level::Sse2, &one_by_one, &mut |_| true), Ok(Stop::Limit));
        assert_eq!(model.history().len(), prompt.len() + 5);
        assert_eq!(model.generate(&[], 5, &mut sampler, Level::Sse2, &one_by_one, &mut |_| true), Err("nothing to answer"));
        let long = vec![prompt[5]; 600];
        assert_eq!(model.generate(&long, 5, &mut sampler, Level::Sse2, &one_by_one, &mut |_| true), Ok(Stop::Full));
        model.rewind(3);
        assert_eq!(model.history(), &prompt[..3]);
        let nearly = vec![prompt[5]; 512 - 3 - 2];
        assert_eq!(model.generate(&nearly, 5, &mut sampler, Level::Sse2, &one_by_one, &mut |_| true), Ok(Stop::Full));
        assert_eq!(model.history().len(), 512);
        assert!(model.feed(prompt[5], false, Level::Sse2, &one_by_one).is_err());
        model.reset();
        assert!(model.feed(100_000, false, Level::Sse2, &one_by_one).is_err());
    }

    #[test]
    fn files_that_are_not_a_model_this_engine_runs() {
        let load = |file: Vec<u8>| Model::load(file.into(), 1 << 20, 512).err().unwrap_or_default();
        assert_eq!(load(b"hello".to_vec()), "not a GGUF model file");
        // Cut short anywhere: an error, never a crash.
        for len in (0..MODEL.len()).step_by(997) {
            assert!(!load(MODEL[..len].to_vec()).is_empty(), "cut at {len}");
        }
        // No memory for a conversation.
        assert_eq!(Model::load(Cow::Borrowed(MODEL), 1000, 512).err().as_deref(), Some("not enough memory"));
        // Another family of model, and a setting gone wild.
        let patch = |from: &[u8], to: &[u8]| {
            let mut file = MODEL.to_vec();
            let at = file.windows(from.len()).position(|w| w == from).unwrap();
            file[at..at + to.len()].copy_from_slice(to);
            file
        };
        assert!(load(patch(b"llama", b"gemma")).contains("\"gemma\" family"));
        let mut heads = b"llama.attention.head_count".to_vec();
        heads.extend(4u32.to_le_bytes());
        let mut wild = heads.clone();
        wild.extend(3u32.to_le_bytes());
        heads.extend(4u32.to_le_bytes());
        assert!(load(patch(&heads, &wild)).contains("sizes"));
    }
}
