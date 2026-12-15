//! Messages to the firmware on the graphics processor ("property tags",
//! mailbox channel 8): clocks, the screen, board facts, the activity LED.

use crate::{mmio, mmu};

const READ: usize = 0xB880;
const STATUS: usize = 0xB898;
const WRITE: usize = 0xB8A0;
const FULL: u32 = 1 << 31;
const EMPTY: u32 = 1 << 30;
const CHANNEL: u32 = 8;
const WORDS: usize = 48; // 192 bytes: three cache lines
/// How often a register is asked before the firmware counts as silent.
const PATIENCE: u32 = 2_000_000;

pub const GET_BOARD_REVISION: u32 = 0x0001_0002;
pub const GET_MAC_ADDRESS: u32 = 0x0001_0003;
pub const GET_ARM_MEMORY: u32 = 0x0001_0005;
pub const SET_POWER_STATE: u32 = 0x0002_8001;
pub const GET_CLOCK_RATE: u32 = 0x0003_0002;
pub const SET_GPIO_STATE: u32 = 0x0003_8041;
pub const ALLOCATE_BUFFER: u32 = 0x0004_0001;
pub const GET_PITCH: u32 = 0x0004_0008;
pub const SET_PHYSICAL_SIZE: u32 = 0x0004_8003;
pub const SET_VIRTUAL_SIZE: u32 = 0x0004_8004;
pub const SET_DEPTH: u32 = 0x0004_8005;
pub const SET_PIXEL_ORDER: u32 = 0x0004_8006;
pub const SET_VIRTUAL_OFFSET: u32 = 0x0004_8009;

pub const CLOCK_UART: u32 = 2;

/// One message: a list of tags, each with room for the answer. The firmware
/// writes the answers into the same memory, so every access is volatile.
///
/// With the data cache on, the message is written out of the cache before
/// the firmware reads it and dropped from the cache before we read the
/// answer: so it fills whole cache lines (64 bytes) of its own.
#[repr(C, align(64))]
pub struct Message {
    words: [u32; WORDS],
    len: usize,
}

impl Message {
    pub fn new() -> Self {
        Self { words: [0; WORDS], len: 2 }
    }

    fn put(&mut self, index: usize, value: u32) {
        // SAFETY: callers stay below WORDS (`tag` checks).
        unsafe { core::ptr::write_volatile(self.words.as_mut_ptr().add(index), value) }
    }

    /// Read word `index` (as `tag` returned it, plus an offset in the answer).
    pub fn get(&self, index: usize) -> u32 {
        if index >= WORDS {
            return 0;
        }
        // SAFETY: inside the array.
        unsafe { core::ptr::read_volatile(self.words.as_ptr().add(index)) }
    }

    /// Add a tag with `values` as its request and `room` words for request
    /// or answer, whichever is longer. Returns the index of the first value
    /// word, or None when the message is full.
    pub fn tag(&mut self, id: u32, values: &[u32], room: usize) -> Option<usize> {
        let room = room.max(values.len());
        let at = self.len;
        if at + 3 + room + 1 > WORDS {
            return None;
        }
        self.put(at, id);
        self.put(at + 1, (room * 4) as u32);
        self.put(at + 2, 0);
        for i in 0..room {
            self.put(at + 3 + i, values.get(i).copied().unwrap_or(0));
        }
        self.len = at + 3 + room;
        Some(at + 3)
    }

    /// Send the message and wait for the answer. False: the firmware did not
    /// answer, or said the message was wrong.
    pub fn send(&mut self) -> bool {
        self.put(self.len, 0); // end tag
        self.put(0, ((self.len + 1) * 4) as u32);
        self.put(1, 0); // a request
        let address = self.words.as_ptr() as usize;
        if address > 0x3FFF_FFF0 {
            return false;
        }
        let mail = address as u32 | CHANNEL;
        let bytes = WORDS * 4;
        if !wait_while(FULL) {
            return false;
        }
        mmu::flush(address, bytes);
        mmio::write(WRITE, mail);
        loop {
            if !wait_while(EMPTY) {
                return false;
            }
            if mmio::read(READ) == mail {
                mmu::forget(address, bytes);
                return self.get(1) == 0x8000_0000;
            }
        }
    }
}

fn wait_while(flag: u32) -> bool {
    for _ in 0..PATIENCE {
        if mmio::read(STATUS) & flag == 0 {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

/// One tag, one answer: the words the firmware gave back (`N` of them).
pub fn ask<const N: usize>(id: u32, values: &[u32]) -> Option<[u32; N]> {
    let mut message = Message::new();
    let at = message.tag(id, values, N)?;
    if !message.send() {
        return None;
    }
    let mut out = [0; N];
    for (i, word) in out.iter_mut().enumerate() {
        *word = message.get(at + i);
    }
    Some(out)
}
