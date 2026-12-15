//! Self-tests that run inside the kernel, on the real board as in QEMU:
//! at every start (the banner shows the result) and with `selftest`.
//! Add a test: write a function and list it in `TESTS`.

extern crate alloc;

use crate::{board, heap, irq, mailbox, mmu, println, timer, uart};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

type Outcome = Result<(), &'static str>;

macro_rules! check {
    ($condition:expr) => {
        if !$condition {
            return Err(concat!(stringify!($condition), " (line ", line!(), ")"));
        }
    };
}

macro_rules! check_eq {
    ($left:expr, $right:expr) => {
        if $left != $right {
            return Err(concat!(stringify!($left), " != ", stringify!($right), " (line ", line!(), ")"));
        }
    };
}

const TESTS: &[(&str, fn() -> Outcome)] = &[
    ("uart divisor", uart_divisor),
    ("board names", board_names),
    ("mailbox message layout", mailbox_layout),
    ("firmware answers", firmware_answers),
    ("mmu and cache on", mmu_on),
    ("memory kinds", memory_kinds),
    ("heap", heap_works),
    ("timer counts", timer_counts),
    ("timer interrupts", timer_interrupts),
];

/// Run every test; with `verbose` one line per test. Returns (passed, failed).
pub fn run(verbose: bool) -> (usize, usize) {
    let (mut passed, mut failed) = (0, 0);
    for (name, test) in TESTS {
        match test() {
            Ok(()) => {
                passed += 1;
                if verbose {
                    println!("  ok    {}", name);
                }
            }
            Err(what) => {
                failed += 1;
                println!("  FAIL  {}: {}", name, what);
            }
        }
    }
    (passed, failed)
}

fn uart_divisor() -> Outcome {
    // The well-known values for 115200 baud.
    check_eq!(uart::divisor(48_000_000, 115_200), (26, 3));
    check_eq!(uart::divisor(4_000_000, 115_200), (2, 11));
    check_eq!(uart::divisor(3_000_000, 115_200), (1, 40));
    Ok(())
}

fn board_names() -> Outcome {
    check_eq!(board::model_name(0xa02082), "Raspberry Pi 3 Model B");
    check_eq!(board::model_name(0xa22082), "Raspberry Pi 3 Model B");
    check_eq!(board::model_name(0xa020d3), "Raspberry Pi 3 Model B+");
    check_eq!(board::model_name(0x0010), "Raspberry Pi (old revision code)");
    check_eq!(board::model_name(0xa02ff0), "Raspberry Pi (unknown model)");
    Ok(())
}

fn mailbox_layout() -> Outcome {
    let mut m = mailbox::Message::new();
    check_eq!(core::mem::align_of::<mailbox::Message>(), 64);
    check_eq!(m.tag(0x1234, &[7, 8], 3), Some(5));
    check_eq!(m.get(2), 0x1234);
    check_eq!(m.get(3), 12); // room for three words, in bytes
    check_eq!(m.get(4), 0);
    check_eq!((m.get(5), m.get(6), m.get(7)), (7, 8, 0));
    check_eq!(m.tag(0x5678, &[], 1), Some(11));
    // A tag that does not fit is refused, and nothing is written.
    check_eq!(m.tag(0x9999, &[], 100), None);
    check_eq!(m.get(12), 0);
    check_eq!(m.get(1000), 0);
    Ok(())
}

fn firmware_answers() -> Outcome {
    check!(board::revision().is_some());
    let memory = board::memory_bytes().ok_or("no memory size")?;
    check!(memory >= 128 << 20);
    Ok(())
}

fn mmu_on() -> Outcome {
    check!(mmu::enabled());
    Ok(())
}

fn memory_kinds() -> Outcome {
    // The heap is cached memory, the device registers are not.
    check!(mmu::is_cached(mmu::block_entry(32 << 20)));
    check!(!mmu::is_cached(mmu::block_entry(crate::mmio::BASE)));
    check!(mmu::block_entry(crate::mmio::BASE) & 1 == 1);
    Ok(())
}

fn heap_works() -> Outcome {
    let (used_before, size) = heap::usage();
    check!(size > 32 << 20);
    {
        let boxed = Box::new(0x1234_5678_9ABC_DEF0u64);
        check_eq!(*boxed, 0x1234_5678_9ABC_DEF0);
        let mut numbers: Vec<u32> = Vec::new();
        for i in 0..10_000 {
            numbers.push(i * 3);
        }
        check_eq!(numbers.iter().map(|&n| n as u64).sum::<u64>(), 3 * 9_999 * 10_000 / 2);
        let mut text = String::from("bee");
        text.push_str("coders");
        check_eq!(text, "beecoders");
        check!(heap::usage().0 > used_before);
    }
    // Everything was given back.
    check_eq!(heap::usage().0, used_before);
    Ok(())
}

fn timer_counts() -> Outcome {
    let before = timer::micros();
    timer::delay_us(2_000);
    let passed = timer::micros() - before;
    check!((2_000..20_000).contains(&passed));
    Ok(())
}

fn timer_interrupts() -> Outcome {
    // 50 ms are 5 ticks; allow one either side, and some more for a slow
    // emulator.
    let before = irq::ticks();
    timer::delay_us(50_000);
    let ticks = irq::ticks() - before;
    check!((4..=8).contains(&ticks));
    Ok(())
}
