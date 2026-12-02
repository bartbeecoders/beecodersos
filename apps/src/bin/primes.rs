//! primes [N]: the prime numbers up to N (default 100), with a sieve.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use bee::println;
use core::fmt::Write;

#[no_mangle]
pub extern "C" fn main() {
    let words = bee::words();
    let limit = match words.first().map(|w| w.parse::<usize>()) {
        None => 100,
        Some(Ok(n)) if (2..=5_000_000).contains(&n) => n,
        Some(_) => {
            println!("usage: primes [N]   (the prime numbers up to N: 2 to 5000000)");
            bee::exit(2);
        }
    };
    let started = bee::time_ms();
    let mut composite = vec![false; limit + 1];
    let mut count = 0usize;
    let mut line = String::new();
    for n in 2..=limit {
        if composite[n] {
            continue;
        }
        count += 1;
        // Up to 1000 they are shown; beyond that only counted.
        if limit <= 1000 {
            if line.len() > 70 {
                println!("{line}");
                line.clear();
            }
            let _ = write!(line, "{}{n}", if line.is_empty() { "" } else { " " });
        }
        // (n * n would not fit in 32 bits for the larger n.)
        let mut multiple = if n <= limit / n { n * n } else { limit + 1 };
        while multiple <= limit {
            composite[multiple] = true;
            multiple += n;
        }
    }
    if !line.is_empty() {
        println!("{line}");
    }
    println!("{count} prime numbers up to {limit} ({} ms)", bee::time_ms() - started);
}
