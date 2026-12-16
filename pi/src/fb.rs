//! Text on the HDMI screen: a 1280x720 picture from the firmware (which
//! scales it to the monitor), 80 columns of the kernel's 8x16 font drawn
//! twice as large: 21 rows of text that scroll, and a status row below.
//!
//! The screen keeps what every cell shows, so scrolling redraws only the
//! cells that change and never reads the picture back.

use crate::font::{FONT, GLYPH_HEIGHT, GLYPH_WIDTH};
use crate::mailbox::{self, Message};
use crate::mmio::Global;
use crate::mmu;

pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
const SCALE: usize = 2;
const CELL_W: usize = GLYPH_WIDTH * SCALE;
const CELL_H: usize = GLYPH_HEIGHT * SCALE;
pub const COLUMNS: usize = WIDTH / CELL_W;
/// Rows of text; the row after them is the status row.
pub const ROWS: usize = HEIGHT / CELL_H - 1;
const STATUS_ROW: usize = ROWS;
/// The rows do not fill the height exactly: the rest is above the text.
const TOP: usize = (HEIGHT - (ROWS + 1) * CELL_H) / 2;

pub const BACKGROUND: (u8, u8, u8) = (0x15, 0x14, 0x0F);
pub const TEXT: (u8, u8, u8) = (0xEC, 0xE8, 0xDE);
pub const HONEY: (u8, u8, u8) = (0xE9, 0xB0, 0x4F);

/// What a cell shows: a character and whether it is honey coloured.
#[derive(Clone, Copy, PartialEq)]
struct Cell {
    byte: u8,
    honey: bool,
}

const BLANK: Cell = Cell { byte: b' ', honey: false };

struct Screen {
    pixels: *mut u32,
    /// Pixels (not bytes) from one line to the next.
    stride: usize,
    red_first: bool,
    column: usize,
    row: usize,
    honey: bool,
    cells: [[Cell; COLUMNS]; ROWS + 1],
}

static SCREEN: Global<Option<Screen>> = Global::new(None);

/// The text on the screen, row by row, without the spaces at each row's
/// end and the empty rows at the bottom. Empty: no screen.
pub fn text() -> alloc::string::String {
    let mut text = alloc::string::String::new();
    if let Some(screen) = SCREEN.get().as_ref() {
        for row in screen.cells.iter() {
            let line: alloc::string::String = row.iter().map(|cell| if cell.byte.is_ascii_graphic() { cell.byte as char } else { ' ' }).collect();
            text.push_str(line.trim_end());
            text.push('\n');
        }
    }
    let end = text.trim_end().len();
    text.truncate(end);
    text
}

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
    // What we draw must reach the picture at once, not wait in the cache.
    mmu::uncache(address, bytes);
    let mut screen = Screen {
        pixels: address as *mut u32,
        stride,
        red_first: m.get(order) == 1,
        column: 0,
        row: 0,
        honey: false,
        cells: [[BLANK; COLUMNS]; ROWS + 1],
    };
    screen.fill(0, 0, WIDTH, HEIGHT, screen.pack(BACKGROUND));
    *SCREEN.get() = Some(screen);
    true
}

/// Honey coloured text from here on (true), or the normal colour.
pub fn set_honey(on: bool) {
    if let Some(screen) = SCREEN.get() {
        screen.honey = on;
    }
}

pub fn write_byte(byte: u8) {
    if let Some(screen) = SCREEN.get() {
        screen.write_byte(byte);
    }
}

/// Show `text` on the status row (cut to the width of the screen).
pub fn status(text: &str) {
    if let Some(screen) = SCREEN.get() {
        let mut bytes = text.bytes();
        for column in 0..COLUMNS {
            let byte = bytes.next().unwrap_or(b' ');
            screen.set(column, STATUS_ROW, Cell { byte: printable(byte), honey: true });
        }
    }
}

/// Draw every cell again; returns how many were drawn (for timing).
pub fn redraw() -> usize {
    let Some(screen) = SCREEN.get() else { return 0 };
    for row in 0..=ROWS {
        for column in 0..COLUMNS {
            screen.draw(column, row);
        }
    }
    (ROWS + 1) * COLUMNS
}

/// The font is code page 437: bytes outside ASCII show as '?'.
fn printable(byte: u8) -> u8 {
    if (0x20..0x7F).contains(&byte) { byte } else { b'?' }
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

    /// Draw the cell at (column, row) as `cells` has it.
    fn draw(&mut self, column: usize, row: usize) {
        let cell = self.cells[row][column];
        let ink = self.pack(if cell.honey { HONEY } else { TEXT });
        let paper = self.pack(BACKGROUND);
        let (x, y) = (column * CELL_W, TOP + row * CELL_H);
        for (line, bits) in FONT[cell.byte as usize].iter().enumerate() {
            for dot in 0..GLYPH_WIDTH {
                let color = if bits & (0x80 >> dot) != 0 { ink } else { paper };
                self.fill(x + dot * SCALE, y + line * SCALE, SCALE, SCALE, color);
            }
        }
    }

    fn set(&mut self, column: usize, row: usize, cell: Cell) {
        if self.cells[row][column] != cell {
            self.cells[row][column] = cell;
            self.draw(column, row);
        }
    }

    fn new_line(&mut self) {
        self.column = 0;
        if self.row + 1 < ROWS {
            self.row += 1;
            return;
        }
        // The last text row: every row takes the content of the one below.
        for row in 0..ROWS {
            for column in 0..COLUMNS {
                let below = if row + 1 < ROWS { self.cells[row + 1][column] } else { BLANK };
                self.set(column, row, below);
            }
        }
    }

    fn write_byte(&mut self, byte: u8) {
        match byte {
            b'\n' => self.new_line(),
            b'\r' => self.column = 0,
            8 => {
                if self.column > 0 {
                    self.column -= 1;
                    self.set(self.column, self.row, BLANK);
                }
            }
            _ => {
                if self.column >= COLUMNS {
                    self.new_line();
                }
                let cell = Cell { byte: printable(byte), honey: self.honey };
                self.set(self.column, self.row, cell);
                self.column += 1;
            }
        }
    }
}
