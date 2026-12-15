//! The serial console: the PL011 UART on header pins 8 (GPIO14, TX) and
//! 10 (GPIO15, RX), 115200 baud, 8N1.
//!
//! The firmware connects this UART to the Bluetooth chip (GPIO32/33); we
//! take it back, because it is the UART with an exact clock.

use crate::{gpio, mailbox, mmio};

const DR: usize = 0x20_1000;
const FR: usize = 0x20_1018;
const IBRD: usize = 0x20_1024;
const FBRD: usize = 0x20_1028;
const LCRH: usize = 0x20_102C;
const CR: usize = 0x20_1030;
const IMSC: usize = 0x20_1038;
const ICR: usize = 0x20_1044;
const FR_RX_EMPTY: u32 = 1 << 4;
const FR_TX_FULL: u32 = 1 << 5;
const BAUD: u32 = 115_200;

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

/// A received byte, if there is one.
pub fn read_byte() -> Option<u8> {
    if mmio::read(FR) & FR_RX_EMPTY != 0 {
        None
    } else {
        Some(mmio::read(DR) as u8)
    }
}
