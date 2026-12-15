//! Memory management: every address stays where it is (identity mapping),
//! but with the MMU on, memory gets its kinds: the OS's memory is cached
//! (the Pi runs many times faster), the graphics processor's memory is
//! not (what we write there is seen at once), device registers are device
//! memory, and the first page is not there at all, so that a null pointer
//! is a fault and not a quiet read.
//!
//! Three tables: level 1 (1 GiB each: the first GiB through level 2, the
//! second as one block of device memory for the per-core interrupt
//! registers at 0x4000_0000), level 2 (2 MiB blocks), level 3 (4 KiB pages
//! of the first 2 MiB).

use crate::mmio::{self, Global};
use core::arch::asm;

const BLOCK: usize = 2 << 20;
const PAGE: usize = 4096;
const VALID_BLOCK: u64 = 0b01;
const VALID_TABLE_OR_PAGE: u64 = 0b11;
const ACCESSED: u64 = 1 << 10;
const INNER_SHAREABLE: u64 = 3 << 8;
const NO_EXECUTE: u64 = 3 << 53; // PXN and UXN
const NO_USER_EXECUTE: u64 = 1 << 54;
/// Index into MAIR_EL1 (see `init`), in bits 2-4.
const NORMAL: u64 = 0 << 2 | INNER_SHAREABLE | ACCESSED | NO_USER_EXECUTE;
const DEVICE: u64 = 1 << 2 | ACCESSED | NO_EXECUTE;
const UNCACHED: u64 = 2 << 2 | INNER_SHAREABLE | ACCESSED | NO_EXECUTE;

#[repr(C, align(4096))]
struct Table([u64; 512]);

static LEVEL1: Global<Table> = Global::new(Table([0; 512]));
static LEVEL2: Global<Table> = Global::new(Table([0; 512]));
static LEVEL3: Global<Table> = Global::new(Table([0; 512]));

/// What a 2 MiB block at `address` is, when the OS's memory ends at `ram_end`.
fn block_kind(address: usize, ram_end: usize) -> u64 {
    if address + BLOCK <= ram_end {
        NORMAL
    } else if address < mmio::BASE {
        UNCACHED
    } else {
        DEVICE
    }
}

/// Build the tables and switch the MMU and the data cache on. `ram_end`:
/// where the memory the firmware leaves to the OS ends.
pub fn init(ram_end: usize) {
    let (l1, l2, l3) = (LEVEL1.get(), LEVEL2.get(), LEVEL3.get());
    for (i, entry) in l3.0.iter_mut().enumerate().skip(1) {
        *entry = (i * PAGE) as u64 | NORMAL | VALID_TABLE_OR_PAGE;
    }
    l2.0[0] = l3.0.as_ptr() as u64 | VALID_TABLE_OR_PAGE;
    for (i, entry) in l2.0.iter_mut().enumerate().skip(1) {
        let address = i * BLOCK;
        *entry = address as u64 | block_kind(address, ram_end) | VALID_BLOCK;
    }
    l1.0[0] = l2.0.as_ptr() as u64 | VALID_TABLE_OR_PAGE;
    l1.0[1] = 0x4000_0000 | DEVICE | VALID_BLOCK;

    // MAIR: 0 = normal, cached; 1 = device; 2 = normal, not cached.
    let mair: u64 = 0xFF | 0x04 << 8 | 0x44 << 16;
    // TCR: 39-bit addresses through TTBR0, 4 KiB pages, cached table walks,
    // no TTBR1.
    let tcr: u64 = 25 | 1 << 8 | 1 << 10 | 3 << 12 | 1 << 23;
    // SAFETY: the tables map the running code, its stack and all devices at
    // their own addresses, so nothing moves when the MMU goes on. The
    // caches are empty after reset (the firmware ran with them off).
    unsafe {
        asm!(
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {table}",
            "isb",
            "tlbi vmalle1",
            "dsb nsh",
            "isb",
            "mrs {t}, sctlr_el1",
            "orr {t}, {t}, #1", // M: the MMU
            "orr {t}, {t}, #4", // C: the data cache
            "msr sctlr_el1, {t}",
            "isb",
            mair = in(reg) mair,
            tcr = in(reg) tcr,
            table = in(reg) l1.0.as_ptr() as u64,
            t = out(reg) _,
            options(nostack),
        );
    }
}

/// Is the MMU on, with the data cache?
pub fn enabled() -> bool {
    let sctlr: u64;
    // SAFETY: reading a system register.
    unsafe { asm!("mrs {}, sctlr_el1", out(reg) sctlr, options(nomem, nostack)) };
    sctlr & 5 == 5
}

/// Make `[start, start + len)` uncached memory (for a buffer the graphics
/// processor shows): whole 2 MiB blocks, never the first one.
pub fn uncache(start: usize, len: usize) {
    let l2 = LEVEL2.get();
    let first = start / BLOCK;
    let last = (start + len.max(1) - 1) / BLOCK;
    for i in first.max(1)..=last.min(511) {
        let address = i * BLOCK;
        if address < mmio::BASE {
            l2.0[i] = address as u64 | UNCACHED | VALID_BLOCK;
        }
    }
    // SAFETY: forgetting cached translations is always allowed.
    unsafe { asm!("dsb ishst", "tlbi vmalle1", "dsb ish", "isb", options(nostack)) };
}

/// The level 2 entry for `address` (for the self-tests).
pub fn block_entry(address: usize) -> u64 {
    LEVEL2.get().0[(address / BLOCK).min(511)]
}

pub fn is_cached(entry: u64) -> bool {
    entry & (7 << 2) == 0
}

/// Write the cache lines of `[start, start + len)` to memory and forget
/// them: before another processor reads that memory.
pub fn flush(start: usize, len: usize) {
    for line in (start & !63..start + len).step_by(64) {
        // SAFETY: cache maintenance on mapped memory.
        unsafe { asm!("dc civac, {}", in(reg) line, options(nostack)) };
    }
    // SAFETY: a barrier.
    unsafe { asm!("dsb sy", options(nostack)) };
}

/// Forget the cache lines of `[start, start + len)` without writing them:
/// after another processor wrote that memory. The range must be whole
/// cache lines that hold nothing else.
pub fn forget(start: usize, len: usize) {
    for line in (start & !63..start + len).step_by(64) {
        // SAFETY: cache maintenance on mapped memory.
        unsafe { asm!("dc ivac, {}", in(reg) line, options(nostack)) };
    }
    // SAFETY: a barrier.
    unsafe { asm!("dsb sy", options(nostack)) };
}
