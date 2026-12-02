//! Run a GGUF language model on the build machine with the OS's own engine:
//!
//!     cargo run --release --example llm -- MODEL.gguf [--plain|--sse2] [--greedy]
//!         [--threads N] [--logits] [--tokens] [--raw] PROMPT...
//!
//! For trying a model before installing it in the OS, and for checking the
//! engine against other programs (`--logits` prints the scores after the
//! prompt, `--tokens` only the prompt's tokens, `--raw` leaves out the chat
//! marks).

use beenet::llm::{Event, Level, Model, Sampler};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |name: &str| args.iter().position(|a| a == name).map(|i| args.remove(i)).is_some();
    let (plain, sse2, greedy, logits, raw) = (flag("--plain"), flag("--sse2"), flag("--greedy"), flag("--logits"), flag("--raw"));
    let flag_tokens = flag("--tokens");
    let threads = match args.iter().position(|a| a == "--threads") {
        Some(i) => {
            args.remove(i);
            args.remove(i).parse().expect("--threads N")
        }
        None => 1usize,
    };
    if args.len() < 2 {
        eprintln!("usage: llm MODEL.gguf [--plain|--sse2] [--greedy] [--threads N] [--logits] [--tokens] [--raw] PROMPT...");
        std::process::exit(2);
    }
    let level = if plain {
        Level::Plain
    } else if sse2 || !(std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma")) {
        Level::Sse2
    } else {
        Level::Avx2
    };
    let file = std::fs::read(&args[0]).expect("reading the model");
    let started = std::time::Instant::now();
    let mut model = match Model::load(file.into(), 256 << 20, 2048) {
        Ok(m) => m,
        Err(why) => {
            eprintln!("{}: {why}", args[0]);
            std::process::exit(1);
        }
    };
    eprintln!("{} ({:?}), context {}, loaded in {:?}, arithmetic: {}", model.name, model.config, model.context(), started.elapsed(), level.name());
    let run = move |count: usize, job: &(dyn Fn(usize) + Sync)| {
        if threads < 2 || count < 2 {
            return (0..count).for_each(job);
        }
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..threads.min(count) {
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
    let text = args[1..].join(" ");
    let mut prompt = Vec::new();
    if raw {
        model.tokenizer.encode(&text, &mut prompt);
    } else {
        model.turn(Some("You are a helpful AI assistant named SmolLM, trained by Hugging Face"), &text, &mut prompt);
    }
    if flag_tokens {
        return println!("{prompt:?}");
    }
    eprintln!("prompt: {prompt:?}");
    if logits {
        for (i, token) in prompt.iter().enumerate() {
            model.feed(*token, i + 1 == prompt.len(), level, &run).unwrap();
        }
        for score in model.logits().iter() {
            println!("{score}");
        }
        return;
    }
    let mut sampler = if greedy { Sampler::greedy() } else { Sampler::chat(started.elapsed().as_nanos() as u64) };
    let mut stream = beenet::llm::tokenizer::Utf8Stream::default();
    let (mut read_at, mut written) = (started.elapsed(), 0);
    let begin = std::time::Instant::now();
    let stop = model.generate(&prompt, 300, &mut sampler, level, &run, &mut |event| {
        match event {
            Event::Read(done, all) if done == all => read_at = begin.elapsed(),
            Event::Read(..) => {}
            Event::Wrote(piece) => {
                written += 1;
                print!("{}", stream.push(piece));
                std::io::stdout().flush().unwrap();
            }
        }
        true
    });
    let total = begin.elapsed();
    println!();
    eprintln!(
        "{stop:?}: read {} tokens in {read_at:?} ({:.1}/s), wrote {written} in {:?} ({:.1}/s)",
        prompt.len(),
        prompt.len() as f64 / read_at.as_secs_f64(),
        total - read_at,
        written as f64 / (total - read_at).as_secs_f64()
    );
}
