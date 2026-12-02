//! guess: the app thinks of a number, you find it.
#![no_std]
#![no_main]

use bee::println;

#[no_mangle]
pub extern "C" fn main() {
    // `guess N` fixes the number (for tests); otherwise the clock picks it.
    let secret = match bee::words().first().and_then(|w| w.parse::<u32>().ok()) {
        Some(n) if (1..=100).contains(&n) => n,
        _ => {
            let mut x = bee::time_ms() as u32 | 1;
            for _ in 0..4 {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
            }
            x % 100 + 1
        }
    };
    println!("I am thinking of a number from 1 to 100. Your guess? (Ctrl+D gives up)");
    let mut tries = 0;
    loop {
        let Some(line) = bee::read_line() else {
            println!("It was {secret}.");
            return;
        };
        let Ok(guess) = line.trim().parse::<u32>() else {
            println!("A number, please.");
            continue;
        };
        tries += 1;
        if guess < secret {
            println!("Higher.");
        } else if guess > secret {
            println!("Lower.");
        } else {
            println!("Yes, {secret}! Found in {tries} {}.", if tries == 1 { "try" } else { "tries" });
            return;
        }
    }
}
