//! The first command line: a few commands on the serial console, to see
//! that the board is alive and listening.

use crate::{board, console, fb, print, println, timer, uart, Boot};

const PROMPT: &str = "bee:pi$ ";
const COMMANDS: &[(&str, &str)] = &[
    ("help", "this list"),
    ("info", "the board, memory, CPU and screen"),
    ("uptime", "time since power on"),
    ("reboot", "restart the board"),
];

pub fn banner(boot: &Boot) {
    fb::set_color(fb::HONEY);
    println!(
        "BeeCodersOs {} for Raspberry Pi (pi build {})",
        env!("BEECODERS_VERSION"),
        env!("BEECODERS_PI_BUILD")
    );
    fb::set_color(fb::TEXT);
    info(boot);
    println!("Serial console: 115200 baud on pins 8 (TX) and 10 (RX). Type help.");
}

fn info(boot: &Boot) {
    match board::revision() {
        Some(revision) => println!("board:  {} (revision {:x})", board::model_name(revision), revision),
        None => println!("board:  the firmware does not answer"),
    }
    match board::memory_bytes() {
        Some(bytes) => println!("memory: {} MiB for the OS", bytes >> 20),
        None => println!("memory: unknown"),
    }
    println!("cpu:    {}, started at EL{}, running at EL1", board::cpu_name(), boot.level);
    if boot.screen {
        println!("screen: {}x{}, {} columns x {} rows", fb::WIDTH, fb::HEIGHT, fb::COLUMNS, fb::ROWS);
    } else {
        println!("screen: none (serial console only)");
    }
}

fn uptime() {
    let seconds = timer::micros() / 1_000_000;
    println!("up {} min {} s", seconds / 60, seconds % 60);
}

/// Wait for a line (at most `line.len()` bytes); the activity LED blinks
/// once a second meanwhile: the sign of life without any cable.
fn read_line(line: &mut [u8]) -> usize {
    let mut len = 0;
    let mut led = false;
    let mut next_blink = 0;
    loop {
        if timer::micros() >= next_blink {
            led = !led;
            board::activity_led(led);
            next_blink = timer::micros() + 500_000;
        }
        let Some(byte) = uart::read_byte() else {
            core::hint::spin_loop();
            continue;
        };
        match byte {
            b'\r' | b'\n' => {
                println!();
                return len;
            }
            8 | 0x7F => {
                if len > 0 {
                    len -= 1;
                    console::erase();
                }
            }
            0x20..=0x7E if len < line.len() => {
                line[len] = byte;
                len += 1;
                print!("{}", byte as char);
            }
            _ => {}
        }
    }
}

pub fn run(boot: &Boot) -> ! {
    let mut line = [0u8; 120];
    loop {
        print!("{}", PROMPT);
        let len = read_line(&mut line);
        // Only printable ASCII was stored.
        let text = core::str::from_utf8(&line[..len]).unwrap_or("").trim();
        let command = text.split_whitespace().next().unwrap_or("");
        match command {
            "" => {}
            "help" => {
                for (name, what) in COMMANDS {
                    println!("  {:<8} {}", name, what);
                }
            }
            "info" => info(boot),
            "uptime" => uptime(),
            "reboot" => {
                println!("restarting");
                board::reboot();
            }
            other => println!("{}: no such command (try help)", other),
        }
    }
}
