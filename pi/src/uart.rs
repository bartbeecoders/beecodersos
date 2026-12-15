//! The serial console: the PL011 UART on header pins 8 (GPIO14, TX) and
//! 10 (GPIO15, RX), 115200 baud, 8N1.
//!
//! The firmware connects this UART to the Bluetooth chip (GPIO32/33); we
//! take it back, because it is the UART with an exact clock.

use crate::mmio::Global;
use crate::{gpio, mailbox, mmio};
use core::sync::atomic::{AtomicUsize, Ordering};

const DR: usize = 0x20_1000;
const FR: usize = 0x20_1018;
const IBRD: usize = 0x20_1024;
const FBRD: usize = 0x20_1028;
const LCRH: usize = 0x20_102C;
const CR: usize = 0x20_1030;
const IFLS: usize = 0x20_1034;
const IMSC: usize = 0x20_1038;
const ICR: usize = 0x20_1044;
const FR_RX_EMPTY: u32 = 1 << 4;
const FR_TX_FULL: u32 = 1 << 5;
const BAUD: u32 = 115_200;
/// Interrupts: receive (the FIFO is filling) and receive timeout (bytes wait in it).
const RX_INTERRUPTS: u32 = 1 << 4 | 1 << 6;

/// Received bytes, from the interrupt handler to whoever reads. One writer
/// (the handler) and one reader, so two counters are enough.
const RING: usize = 256;
static BUFFER: Global<[u8; RING]> = Global::new([0; RING]);
static HEAD: AtomicUsize = AtomicUsize::new(0); // next to write
static TAIL: AtomicUsize = AtomicUsize::new(0); // next to read

/// The two divisor registers for `clock` Hz and `baud`: (integer, 1/64ths).
pub fn divisor(clock: u32, baud: u32) -> (u32, u32) {
    let times_64 = ((8 * clock as u64 / baud as u64) + 1) / 2;
    ((times_64 >> 6) as u32, (times_64 & 63) as u32)
}

pub fn init() {
    mmio::write(CR, 0);
    let clock = match mailbox::ask::<2>(mailbox::GET_CLOCK_RATE, &[mailbox::CLOCK_UART]) {
        Some([_, rate]) if rate != 0 => rate,
        _ => 48_000_000, // what the firmware sets when it is not asked otherwise
    };
    // Bluetooth off the UART, the header pins on it.
    gpio::set_function(32, gpio::INPUT);
    gpio::set_function(33, gpio::INPUT);
    gpio::set_function(14, gpio::ALT0);
    gpio::set_function(15, gpio::ALT0);
    gpio::pull_none(14);
    gpio::pull_none(15);

    mmio::write(ICR, 0x7FF);
    let (integer, fraction) = divisor(clock, BAUD);
    mmio::write(IBRD, integer);
    mmio::write(FBRD, fraction);
    mmio::write(LCRH, 0x70); // 8 bits, FIFOs on
    mmio::write(IMSC, 0);
    mmio::write(CR, 0x301); // UART, TX and RX on
}

pub fn write_byte(byte: u8) {
    // A stuck UART must not stop the OS: give up on the byte after a while.
    for _ in 0..1_000_000 {
        if mmio::read(FR) & FR_TX_FULL == 0 {
            mmio::write(DR, byte as u32);
            return;
        }
        core::hint::spin_loop();
    }
}

pub fn enable_interrupt() {
    mmio::write(IFLS, 0); // interrupt when the receive FIFO is 1/8 full
    mmio::write(IMSC, RX_INTERRUPTS);
}

/// Called by the interrupt handler: move what arrived into the ring. When
/// the ring is full, new bytes are dropped.
pub fn on_interrupt() {
    while mmio::read(FR) & FR_RX_EMPTY == 0 {
        let byte = mmio::read(DR) as u8;
        let head = HEAD.load(Ordering::Relaxed);
        if head.wrapping_sub(TAIL.load(Ordering::Acquire)) < RING {
            BUFFER.get()[head % RING] = byte;
            HEAD.store(head.wrapping_add(1), Ordering::Release);
        }
    }
    mmio::write(ICR, RX_INTERRUPTS);
}

/// A received byte, if there is one.
pub fn read_byte() -> Option<u8> {
    let tail = TAIL.load(Ordering::Relaxed);
    if tail == HEAD.load(Ordering::Acquire) {
        return None;
    }
    let byte = BUFFER.get()[tail % RING];
    TAIL.store(tail.wrapping_add(1), Ordering::Release);
    Some(byte)
}
