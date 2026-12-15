//! Text on the HDMI screen: a 1280x720 picture from the firmware (which
//! scales it to the monitor), 80x22 characters of the kernel's 8x16 font,
//! drawn twice as large.

use crate::font::{FONT, GLYPH_HEIGHT, GLYPH_WIDTH};
use crate::mailbox::{self, Message};
use crate::mmio::Global;

pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
const SCALE: usize = 2;
const CELL_W: usize = GLYPH_WIDTH * SCALE;
const CELL_H: usize = GLYPH_HEIGHT * SCALE;
pub const COLUMNS: usize = WIDTH / CELL_W;
pub const ROWS: usize = HEIGHT / CELL_H;
/// The rows do not fill the height exactly: the rest is above the text.
const TOP: usize = (HEIGHT - ROWS * CELL_H) / 2;

pub const BACKGROUND: (u8, u8, u8) = (0x15, 0x14, 0x0F);
pub const TEXT: (u8, u8, u8) = (0xEC, 0xE8, 0xDE);
pub const HONEY: (u8, u8, u8) = (0xE9, 0xB0, 0x4F);

struct Screen {
    pixels: *mut u32,
    /// Pixels (not bytes) from one line to the next.
    stride: usize,
    red_first: bool,
    column: usize,
    row: usize,
    color: u32,
    background: u32,
}

static SCREEN: Global<Option<Screen>> = Global::new(None);

/// Ask the firmware for the picture. False: no screen (the OS goes on with
/// the serial console only).
pub fn init() -> bool {
    let mut m = Message::new();
    let size = [WIDTH as u32, HEIGHT as u32];
    let tags = (|| {
        m.tag(mailbox::SET_PHYSICAL_SIZE, &size, 2)?;
        m.tag(mailbox::SET_VIRTUAL_SIZE, &size, 2)?;
        m.tag(mailbox::SET_VIRTUAL_OFFSET, &[0, 0], 2)?;
        let depth = m.tag(mailbox::SET_DEPTH, &[32], 1)?;
        let order = m.tag(mailbox::SET_PIXEL_ORDER, &[1], 1)?;
        let buffer = m.tag(mailbox::ALLOCATE_BUFFER, &[16, 0], 2)?;
        let pitch = m.tag(mailbox::GET_PITCH, &[], 1)?;
        Some((depth, order, buffer, pitch))
    })();
    let Some((depth, order, buffer, pitch)) = tags else { return false };
    if !m.send() {
        return false;
    }
    // The address is given as the graphics processor sees it: the top two
    // bits are its cache alias, not part of our address.
    let address = (m.get(buffer) & 0x3FFF_FFFF) as usize;
    let bytes = m.get(buffer + 1) as usize;
    let stride = m.get(pitch) as usize / 4;
    if address == 0 || m.get(depth) != 32 || stride < WIDTH || bytes < stride * 4 * HEIGHT {
        return false;
    }
    let mut screen = Screen {
        pixels: address as *mut u32,
        stride,
        red_first: m.get(order) == 1,
        column: 0,
        row: 0,
        color: 0,
        background: 0,
    };
    screen.color = screen.pack(TEXT);
    screen.background = screen.pack(BACKGROUND);
    screen.clear();
    *SCREEN.get() = Some(screen);
    true
}

pub fn set_color(rgb: (u8, u8, u8)) {
    if let Some(screen) = SCREEN.get() {
        screen.color = screen.pack(rgb);
    }
}

pub fn write_byte(byte: u8) {
    if let Some(screen) = SCREEN.get() {
        screen.write_byte(byte);
    }
}

impl Screen {
    fn pack(&self, (r, g, b): (u8, u8, u8)) -> u32 {
        let (first, third) = if self.red_first { (r, b) } else { (b, r) };
        0xFF00_0000 | (third as u32) << 16 | (g as u32) << 8 | first as u32
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32) {
        for line in y..(y + h).min(HEIGHT) {
            for dot in x..(x + w).min(WIDTH) {
                // SAFETY: inside the buffer: line < HEIGHT, dot < WIDTH <= stride,
                // and init checked the buffer's size.
                unsafe { self.pixels.add(line * self.stride + dot).write_volatile(color) };
            }
        }
    }

    fn clear(&mut self) {
        self.fill(0, 0, WIDTH, HEIGHT, self.background);
        self.column = 0;
        self.row = 0;
    }

    fn glyph(&mut self, column: usize, row: usize, byte: u8) {
        let (x, y) = (column * CELL_W, TOP + row * CELL_H);
        for (line, bits) in FONT[byte as usize].iter().enumerate() {
            for dot in 0..GLYPH_WIDTH {
                let on = bits & (0x80 >> dot) != 0;
                let color = if on { self.color } else { self.background };
                self.fill(x + dot * SCALE, y + line * SCALE, SCALE, SCALE, color);
            }
        }
    }

    fn new_line(&mut self) {
        self.column = 0;
        if self.row + 1 < ROWS {
            self.row += 1;
            return;
        }
        // The last row: everything moves up one row.
        let from = (TOP + CELL_H) * self.stride;
        let to = TOP * self.stride;
        let count = (ROWS - 1) * CELL_H * self.stride;
        // SAFETY: both ranges are inside the buffer (rows 1.. to rows 0..).
        unsafe { core::ptr::copy(self.pixels.add(from), self.pixels.add(to), count) };
        self.fill(0, TOP + (ROWS - 1) * CELL_H, WIDTH, CELL_H, self.background);
    }

    fn write_byte(&mut self, byte: u8) {
        match byte {
            b'\n' => self.new_line(),
            b'\r' => self.column = 0,
            8 => {
                if self.column > 0 {
                    self.column -= 1;
                    self.glyph(self.column, self.row, b' ');
                }
            }
            _ => {
                if self.column >= COLUMNS {
                    self.new_line();
                }
                // The font is code page 437: other bytes show as '?'.
                let shown = if (0x20..0x7F).contains(&byte) { byte } else { b'?' };
                self.glyph(self.column, self.row, shown);
                self.column += 1;
            }
        }
    }
}
