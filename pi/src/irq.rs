//! Interrupts: a timer tick 100 times a second and received serial bytes.
//!
//! On the Pi 3 the CPU's own timer reports through per-core registers at
//! 0x4000_0000; everything else (here: the UART) through the BCM2835
//! interrupt controller, which those registers show as one line ("GPU").

use crate::{timer, uart};
use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

pub const TICKS_PER_SECOND: u64 = 100;

const LOCAL: usize = 0x4000_0000;
const CORE0_TIMER_CONTROL: usize = LOCAL + 0x40;
const CORE0_IRQ_SOURCE: usize = LOCAL + 0x60;
const SOURCE_TIMER: u32 = 1 << 1;
const SOURCE_GPU: u32 = 1 << 8;
const PENDING_2: usize = 0xB208;
const ENABLE_2: usize = 0xB214;
const UART_IRQ: u32 = 1 << (57 - 32);

static TICKS: AtomicU64 = AtomicU64::new(0);

/// What boot.s saves when an exception is taken (800 bytes).
#[repr(C)]
pub struct Frame {
    pub x: [u64; 31],
    pub elr: u64,
    pub spsr: u64,
    pub fpcr: u64,
    pub fpsr: u64,
    _pad: u64,
    pub q: [u128; 32],
}

fn local_read(address: usize) -> u32 {
    // SAFETY: a register of the per-core block, mapped as device memory.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

fn interval() -> u64 {
    timer::frequency() / TICKS_PER_SECOND
}

pub fn init() {
    // SAFETY: registers of this core's timer and its interrupt line; the
    // handler is in place (boot.s) before interrupts are let through.
    unsafe {
        core::ptr::write_volatile(CORE0_TIMER_CONTROL as *mut u32, SOURCE_TIMER);
        let next = timer::ticks() + interval();
        asm!("msr cntp_cval_el0, {}", in(reg) next, options(nomem, nostack));
        asm!("msr cntp_ctl_el0, {}", in(reg) 1u64, options(nomem, nostack));
    }
    crate::mmio::write(ENABLE_2, UART_IRQ);
    uart::enable_interrupt();
    // SAFETY: from here on the CPU takes interrupts.
    unsafe { asm!("msr daifclr, #2", options(nomem, nostack)) };
}

/// Ticks since `init` (100 a second).
pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Sleep until the next interrupt (at most a tick away).
pub fn wait() {
    // SAFETY: wfi only waits.
    unsafe { asm!("wfi", options(nomem, nostack)) };
}

#[no_mangle]
extern "C" fn irq_handler(_frame: &mut Frame) {
    let source = local_read(CORE0_IRQ_SOURCE);
    if source & SOURCE_TIMER != 0 {
        TICKS.fetch_add(1, Ordering::Relaxed);
        let now = timer::ticks();
        let mut next: u64;
        // SAFETY: this core's timer registers.
        unsafe { asm!("mrs {}, cntp_cval_el0", out(reg) next, options(nomem, nostack)) };
        next += interval();
        if next <= now {
            next = now + interval(); // we were held up: no burst of ticks
        }
        // SAFETY: as above.
        unsafe { asm!("msr cntp_cval_el0, {}", in(reg) next, options(nomem, nostack)) };
        // A byte or two below the FIFO's interrupt level should raise the
        // receive timeout interrupt; not every UART (or emulator) does
        // that, so every tick looks too.
        uart::on_interrupt();
    }
    if source & SOURCE_GPU != 0 && crate::mmio::read(PENDING_2) & UART_IRQ != 0 {
        uart::on_interrupt();
    }
}
