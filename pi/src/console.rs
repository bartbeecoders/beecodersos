//! What the OS prints goes to the serial console and to the HDMI screen.

extern crate alloc;

use crate::mmio::Global;
use crate::{fb, uart};
use alloc::string::String;
use core::fmt;

/// While a command from afar runs, what it prints is also kept here.
static CAPTURE: Global<Option<String>> = Global::new(None);
/// Most text one command may send back.
const MAX_CAPTURE: usize = 64 * 1024;

pub fn capture() {
    *CAPTURE.get() = Some(String::new());
}

pub fn captured() -> String {
    CAPTURE.get().take().unwrap_or_default()
}

pub struct Console;

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if let Some(kept) = CAPTURE.get().as_mut() {
            if kept.len() + s.len() <= MAX_CAPTURE {
                kept.push_str(s);
            }
        }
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
