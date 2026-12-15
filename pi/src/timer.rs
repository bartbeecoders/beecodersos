//! Time from the CPU's own counter (the ARM generic timer).

use core::arch::asm;

pub fn ticks() -> u64 {
    let t: u64;
    // SAFETY: boot.s lets EL1 read the counter.
    unsafe { asm!("mrs {}, cntpct_el0", out(reg) t, options(nomem, nostack)) };
    t
}

pub fn frequency() -> u64 {
    let f: u64;
    // SAFETY: reading a register that EL1 may read.
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) f, options(nomem, nostack)) };
    // The firmware sets it (19.2 MHz on the Pi 3); never divide by zero.
    if f == 0 { 19_200_000 } else { f }
}

/// Microseconds since the counter started (about: since power on).
pub fn micros() -> u64 {
    (ticks() as u128 * 1_000_000 / frequency() as u128) as u64
}

pub fn delay_us(us: u64) {
    let end = micros() + us;
    while micros() < end {
        core::hint::spin_loop();
    }
}
