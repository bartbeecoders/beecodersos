//! What the OS prints goes to the serial console and to the HDMI screen.

use crate::{fb, uart};
use core::fmt;

pub struct Console;

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            if byte == b'\n' {
                uart::write_byte(b'\r');
            }
            uart::write_byte(byte);
            fb::write_byte(byte);
        }
        Ok(())
    }
}

/// Backspace over one typed character, on both.
pub fn erase() {
    for byte in [8, b' ', 8] {
        uart::write_byte(byte);
    }
    fb::write_byte(8);
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        let _ = write!($crate::console::Console, $($arg)*);
    }};
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => {{
        $crate::print!($($arg)*);
        $crate::print!("\n");
    }};
}
