//! life [glider|block]: cells that live and die (Conway's rules), in a
//! window. Space pauses, r starts anew, q leaves.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use bee::Key;

const COLS: usize = 128;
const ROWS: usize = 80;
/// Pixels per cell.
const CELL: usize = 4;
const WIDTH: usize = COLS * CELL;
const HEIGHT: usize = ROWS * CELL;
const BACKGROUND: u32 = 0x181408;
/// Honey for a cell just born, darker as it grows old.
const YOUNG: u32 = 0xf5b301;
const OLD: u32 = 0x9a6a00;

struct World {
    /// 0: dead; otherwise how many steps the cell has lived (up to 255).
    cells: Vec<u8>,
    next: Vec<u8>,
    seed: u32,
}

impl World {
    fn random(&mut self) {
        for cell in self.cells.iter_mut() {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 17;
            self.seed ^= self.seed << 5;
            *cell = (self.seed % 4 == 0) as u8;
        }
    }

    fn pattern(&mut self, cells: &[(usize, usize)]) {
        self.cells.fill(0);
        for &(x, y) in cells {
            self.cells[y * COLS + x] = 1;
        }
    }

    /// One step; the edges join (what leaves on the right comes in on the left).
    fn step(&mut self) {
        for y in 0..ROWS {
            let (up, down) = ((y + ROWS - 1) % ROWS * COLS, (y + 1) % ROWS * COLS);
            for x in 0..COLS {
                let (left, right) = ((x + COLS - 1) % COLS, (x + 1) % COLS);
                let alive = |at: usize| (self.cells[at] != 0) as u8;
                let around = alive(up + left) + alive(up + x) + alive(up + right) + alive(y * COLS + left) + alive(y * COLS + right)
                    + alive(down + left) + alive(down + x) + alive(down + right);
                let age = self.cells[y * COLS + x];
                self.next[y * COLS + x] = match (age, around) {
                    (0, 3) => 1,
                    (0, _) => 0,
                    (_, 2 | 3) => age.saturating_add(1),
                    _ => 0,
                };
            }
        }
        core::mem::swap(&mut self.cells, &mut self.next);
    }

    fn draw(&self, pixels: &mut [u32]) {
        for y in 0..ROWS {
            for x in 0..COLS {
                let color = match self.cells[y * COLS + x] {
                    0 => BACKGROUND,
                    1..=3 => YOUNG,
                    _ => OLD,
                };
                // A cell is a square with a dark line right and below.
                for line in 0..CELL - 1 {
                    let at = (y * CELL + line) * WIDTH + x * CELL;
                    pixels[at..at + CELL - 1].fill(color);
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn main() {
    let args = bee::args();
    let mut world = World { cells: vec![0; COLS * ROWS], next: vec![0; COLS * ROWS], seed: bee::time_ms() as u32 | 1 };
    match args.trim() {
        "glider" => world.pattern(&[(11, 10), (12, 11), (10, 12), (11, 12), (12, 12)]),
        "block" => world.pattern(&[(10, 10), (11, 10), (10, 11), (11, 11)]),
        _ => world.random(),
    }
    let mut pixels = vec![BACKGROUND; WIDTH * HEIGHT];
    let mut paused = false;
    loop {
        world.draw(&mut pixels);
        if !bee::show(&pixels, WIDTH, HEIGHT) {
            return;
        }
        match bee::key(if paused { 1000 } else { 60 }) {
            Key::Closed | Key::Char('q') | Key::Escape => return,
            Key::Char(' ') => paused = !paused,
            Key::Char('r') => world.random(),
            Key::Char('n') if paused => world.step(),
            _ => {}
        }
        if !paused {
            world.step();
        }
    }
}
