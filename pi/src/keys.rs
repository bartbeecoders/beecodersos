//! The USB keyboard: its reports are fetched (one question per timer tick),
//! turned into the scancodes a PC keyboard would send (code shared with
//! the PC kernel), and those into characters by the PC kernel's layouts.
//! What is typed waits in a queue for whoever reads the console.
//!
//! One keyboard. ASCII only for now (the screen font and the command line
//! know nothing else): other characters of a layout are dropped.

extern crate alloc;

use crate::dwc2::{self, Error, Target};
use crate::layouts::{Layout, Mapped};
use crate::mmio::Global;
use crate::{timer, usb};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;

const QUEUE: usize = 256;

struct Keyboard {
    target: Target,
    endpoint: u8,
    toggle: u32,
    report: [u8; 8],
    /// For key repeat: when the held key types again (microseconds).
    repeat_at: u64,
    reports: u32,
    errors: u32,
    last_error: Option<Error>,
}

static KEYBOARD: Global<Option<Keyboard>> = Global::new(None);
static TYPED: Global<VecDeque<u8>> = Global::new(VecDeque::new());
static DECODER: Global<Decoder> = Global::new(Decoder::new(Layout::BelgianPeriod));

/// Scancodes to characters: which modifier keys are down, Caps Lock.
pub struct Decoder {
    pub layout: Layout,
    shift: bool,
    altgr: bool,
    control: bool,
    caps: bool,
    extended: bool,
}

impl Decoder {
    pub const fn new(layout: Layout) -> Self {
        Self { layout, shift: false, altgr: false, control: false, caps: false, extended: false }
    }

    /// Take one scancode byte; a character if that key press types one.
    pub fn feed(&mut self, code: u8) -> Option<u8> {
        if code == 0xE0 {
            self.extended = true;
            return None;
        }
        let extended = core::mem::take(&mut self.extended);
        let (key, pressed) = (code & 0x7F, code & 0x80 == 0);
        match (extended, key) {
            (false, 0x2A) | (false, 0x36) => self.shift = pressed,
            (true, 0x38) => self.altgr = pressed,
            (_, 0x1D) => self.control = pressed,
            (false, 0x3A) if pressed => self.caps = !self.caps,
            (_, 0x1C) if pressed => return Some(b'\r'),
            (false, 0x0E) if pressed => return Some(8),
            (false, _) if pressed => {
                let Some(Mapped::Char(mut c)) = self.layout.map(key, self.shift, self.altgr) else { return None };
                if self.caps && c.is_ascii_alphabetic() {
                    c = if self.shift { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() };
                }
                if self.control && c.is_ascii_alphabetic() {
                    return Some(c.to_ascii_uppercase() as u8 - b'@'); // Ctrl+C is 3
                }
                if c.is_ascii() && !c.is_ascii_control() {
                    return Some(c as u8);
                }
            }
            _ => {}
        }
        None
    }
}

/// A keyboard was found: `target` is its report endpoint. False: there is
/// one already.
pub fn attach(target: Target, endpoint: u8) -> bool {
    if KEYBOARD.get().is_some() {
        return false;
    }
    *KEYBOARD.get() = Some(Keyboard {
        target,
        endpoint,
        toggle: 0,
        report: [0; 8],
        repeat_at: u64::MAX,
        reports: 0,
        errors: 0,
        last_error: None,
    });
    true
}

fn typed(byte: u8) {
    let queue = TYPED.get();
    if queue.len() < QUEUE {
        queue.push_back(byte);
    }
}

/// Take a report: type what was pressed since the last one.
fn take_report(old: &[u8; 8], new: &[u8; 8]) {
    for code in usb::keyboard_changes(old, new) {
        if let Some(byte) = DECODER.get().feed(code) {
            typed(byte);
        }
    }
}

/// Ask the keyboard for news. Call it about every 10 ms.
pub fn poll() {
    let Some(keyboard) = KEYBOARD.get() else { return };
    let mut report = [0u8; 8];
    match dwc2::interrupt_in(keyboard.target, keyboard.endpoint, &mut keyboard.toggle, &mut report) {
        Ok(8) => {
            keyboard.reports += 1;
            let old = core::mem::replace(&mut keyboard.report, report);
            take_report(&old, &report);
            let held = usb::repeat_key(&report).is_some();
            keyboard.repeat_at = if held { timer::micros() + usb::REPEAT_DELAY_MS * 1000 } else { u64::MAX };
        }
        Ok(_) | Err(Error::Nothing) => {}
        Err(error) => {
            keyboard.errors += 1;
            keyboard.last_error = Some(error);
        }
    }
    // A key held down types again and again.
    let Some(keyboard) = KEYBOARD.get() else { return };
    if timer::micros() >= keyboard.repeat_at {
        keyboard.repeat_at = timer::micros() + usb::REPEAT_EVERY_MS * 1000;
        if let Some((false, code)) = usb::repeat_key(&keyboard.report).and_then(usb::usage_to_scancode) {
            if let Some(byte) = DECODER.get().feed(code) {
                typed(byte);
            }
        }
    }
}

/// The next typed character, if there is one.
pub fn read_byte() -> Option<u8> {
    TYPED.get().pop_front()
}

pub fn layout() -> Layout {
    DECODER.get().layout
}

pub fn set_layout(layout: Layout) {
    DECODER.get().layout = layout;
}

/// One line for `usb`: how the keyboard is doing.
pub fn describe() -> Option<String> {
    let keyboard = KEYBOARD.get().as_ref()?;
    let c = dwc2::COUNTERS.get();
    let mut text = format!("keyboard: {} reports, {} errors", keyboard.reports, keyboard.errors);
    if let Some(error) = keyboard.last_error {
        text += &format!(" (last: {})", error.name());
    }
    if c.start_splits > 0 {
        text += &format!(
            "; splits {} started, {} completed, {} not yet, {} given up",
            c.start_splits, c.complete_splits, c.not_yet, c.gave_up
        );
    }
    Some(text)
}
