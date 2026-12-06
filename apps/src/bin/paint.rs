//! paint: draw with the mouse. Hold the button and move; choose a color
//! and how thick the brush is; "Clear" starts anew. Esc leaves.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use bee::ui::{self, Event};

/// The picture: shown twice as large in a window of 640 x 400.
const WIDTH: usize = 288;
const HEIGHT: usize = 160;
const PAPER: u32 = 0xFFFFFF;
const COLORS: [(&str, u32); 6] = [("Black", 0x000000), ("Red", 0xD63B3B), ("Honey", 0xF5B301), ("Green", 0x2E8B57), ("Blue", 0x3A6EA5), ("Eraser", PAPER)];

/// A dot of the brush: every pixel within `brush` of (x, y).
fn dot(pixels: &mut [u32], x: i32, y: i32, brush: i32, color: u32) {
    for py in (y - brush).max(0)..=(y + brush).min(HEIGHT as i32 - 1) {
        for px in (x - brush).max(0)..=(x + brush).min(WIDTH as i32 - 1) {
            if (px - x) * (px - x) + (py - y) * (py - y) <= brush * brush {
                pixels[py as usize * WIDTH + px as usize] = color;
            }
        }
    }
}

/// Dots all the way from one place to another: a stroke without gaps,
/// however fast the mouse went.
fn stroke(pixels: &mut [u32], from: (i32, i32), to: (i32, i32), brush: i32, color: u32) {
    let steps = (to.0 - from.0).abs().max((to.1 - from.1).abs()).max(1);
    for i in 0..=steps {
        dot(pixels, from.0 + (to.0 - from.0) * i / steps, from.1 + (to.1 - from.1) * i / steps, brush, color);
    }
}

#[no_mangle]
pub extern "C" fn main() {
    let colors: Vec<u32> = COLORS.iter().map(|(_, color)| *color).collect();
    let color = ui::swatches(24, 12, 222, 32, &colors, 0);
    ui::label(270, 12, 48, 32, "Brush");
    let brush = ui::slider(320, 12, 160, 32, 2, 12);
    let clear = ui::button(516, 12, 100, 32, "Clear");
    ui::set_icon(clear, Some(ui::Symbol::Trash));
    ui::anchor(clear, ui::RIGHT);
    ui::tip(color, "The color to draw with");
    ui::tip(brush, "How thick the brush is");
    ui::tip(clear, "White paper again");
    let paper = ui::picture(32, 56, 576, 320);
    ui::anchor(paper, ui::WIDE + ui::TALL);

    let mut pixels = vec![PAPER; WIDTH * HEIGHT];
    ui::set_picture(paper, &pixels, WIDTH, HEIGHT);
    let mut last = (0, 0);
    loop {
        match ui::event(10_000) {
            Event::Closed | Event::Key(bee::Key::Escape) => return,
            Event::Pointed(id, x, y, first) if id == paper => {
                let to = (x as i32, y as i32);
                let from = if first { to } else { last };
                stroke(&mut pixels, from, to, ui::value(brush) as i32, COLORS[ui::value(color) as usize % COLORS.len()].1);
                last = to;
                ui::set_picture(paper, &pixels, WIDTH, HEIGHT);
            }
            Event::Clicked(id) if id == clear => {
                pixels.fill(PAPER);
                ui::set_picture(paper, &pixels, WIDTH, HEIGHT);
            }
            _ => {}
        }
    }
}
