//! A small language model that runs inside the OS: no server, no network,
//! no other machine. The model is a GGUF file (as published on Hugging
//! Face); this module reads it and does the arithmetic.
//!
//! - [`gguf`]: reading the model file
//! - [`tokenizer`]: text to tokens and back
//! - [`kernels`]: the arithmetic, in assembly where the processor allows
//! - [`model`]: the transformer, the conversation cache, choosing words
//! - [`tiny`]: a model of 74 KiB that comes with the OS, to test all this
//!
//! Like the rest of this crate it touches no hardware, so it runs (and is
//! tested) on the build machine too: `cargo run --release --example llm`.

pub mod gguf;
pub mod kernels;
pub mod model;
pub mod tiny;
pub mod tokenizer;

pub use kernels::Level;
pub use model::{one_by_one, Config, Event, Model, Runner, Sampler, Stop};
