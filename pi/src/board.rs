//! Facts about the board, from the firmware and the CPU.

use crate::mailbox;
use core::arch::asm;

/// The board's name from its revision code (the "new style" codes: bit 23
/// set, the type in bits 4-11).
pub fn model_name(revision: u32) -> &'static str {
    if revision & (1 << 23) == 0 {
        return "Raspberry Pi (old revision code)";
    }
    match (revision >> 4) & 0xFF {
        0x04 => "Raspberry Pi 2 Model B",
        0x08 => "Raspberry Pi 3 Model B",
        0x0D => "Raspberry Pi 3 Model B+",
        0x0E => "Raspberry Pi 3 Model A+",
        0x12 => "Raspberry Pi Zero 2 W",
        0x11 => "Raspberry Pi 4 Model B",
        _ => "Raspberry Pi (unknown model)",
    }
}

pub fn revision() -> Option<u32> {
    mailbox::ask::<1>(mailbox::GET_BOARD_REVISION, &[]).map(|[r]| r)
}

/// Bytes of memory the firmware leaves to the OS (the rest is for graphics).
pub fn memory_bytes() -> Option<u32> {
    mailbox::ask::<2>(mailbox::GET_ARM_MEMORY, &[]).map(|[_base, size]| size)
}

pub fn cpu_name() -> &'static str {
    let midr: u64;
    // SAFETY: reading an identification register.
    unsafe { asm!("mrs {}, midr_el1", out(reg) midr, options(nomem, nostack)) };
    match (midr >> 4) & 0xFFF {
        0xD03 => "Cortex-A53",
        0xD08 => "Cortex-A72",
        _ => "unknown CPU",
    }
}

/// The green activity LED (on the Pi 3 Model B it hangs off the firmware).
pub fn activity_led(on: bool) {
    let _ = mailbox::ask::<2>(mailbox::SET_GPIO_STATE, &[130, on as u32]);
}

/// 16 random bytes from the chip's random number generator, mixed with
/// the clock (which alone still differs from start to start).
pub fn random() -> [u8; 16] {
    const RNG_CTRL: usize = 0x10_4000;
    const RNG_STATUS: usize = 0x10_4004;
    const RNG_DATA: usize = 0x10_4008;
    if crate::mmio::read(RNG_CTRL) & 1 == 0 {
        crate::mmio::write(RNG_STATUS, 0x4_0000); // numbers to throw away first
        crate::mmio::write(RNG_CTRL, 1);
    }
    let mut bytes = [0u8; 16];
    for (i, word) in bytes.chunks_mut(4).enumerate() {
        let give_up = crate::timer::micros() + 200_000;
        while crate::mmio::read(RNG_STATUS) >> 24 == 0 && crate::timer::micros() < give_up {
            core::hint::spin_loop();
        }
        let ready = crate::mmio::read(RNG_STATUS) >> 24 != 0;
        let value = if ready { crate::mmio::read(RNG_DATA) } else { 0 };
        let clock = (crate::timer::ticks() as u32).rotate_left(8 * i as u32).wrapping_mul(0x9E37_79B9);
        word.copy_from_slice(&(value ^ clock).to_le_bytes());
    }
    bytes
}

/// Restart the board through the watchdog.
pub fn reboot() -> ! {
    const PM_RSTC: usize = 0x10_001C;
    const PM_WDOG: usize = 0x10_0024;
    const PASSWORD: u32 = 0x5A00_0000;
    crate::mmio::write(PM_WDOG, PASSWORD | 10);
    crate::mmio::write(PM_RSTC, PASSWORD | 0x20);
    loop {
        core::hint::spin_loop();
    }
}
