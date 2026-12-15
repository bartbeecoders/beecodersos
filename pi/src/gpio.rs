//! The GPIO pins: which function a pin has, and its pull resistor.

use crate::{mmio, timer};

const GPFSEL0: usize = 0x20_0000;
const GPPUD: usize = 0x20_0094;
const GPPUDCLK0: usize = 0x20_0098;

pub const INPUT: u32 = 0;
pub const ALT0: u32 = 4;

/// Give `pin` (0-53) a function: INPUT, ALT0, ...
pub fn set_function(pin: usize, function: u32) {
    let reg = GPFSEL0 + (pin / 10) * 4;
    let shift = (pin % 10) * 3;
    let value = mmio::read(reg) & !(7 << shift) | (function & 7) << shift;
    mmio::write(reg, value);
}

/// No pull-up and no pull-down on `pin` (the sequence of the BCM2835 manual).
pub fn pull_none(pin: usize) {
    let clock = GPPUDCLK0 + (pin / 32) * 4;
    mmio::write(GPPUD, 0);
    timer::delay_us(5);
    mmio::write(clock, 1 << (pin % 32));
    timer::delay_us(5);
    mmio::write(GPPUD, 0);
    mmio::write(clock, 0);
}
