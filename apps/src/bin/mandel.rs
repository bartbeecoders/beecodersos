//! mandel [WIDTH]: the Mandelbrot set in characters (floating point at work).
#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use bee::println;

#[no_mangle]
pub extern "C" fn main() {
    let width = bee::words().first().and_then(|w| w.parse::<usize>().ok()).filter(|w| (20..=200).contains(w)).unwrap_or(72);
    let height = width * 10 / 32;
    let shades = b" .:-=+*#%@";
    for row in 0..height {
        let mut line = String::with_capacity(width);
        let ci = (row as f64 / (height - 1) as f64) * 2.4 - 1.2;
        for column in 0..width {
            let cr = (column as f64 / (width - 1) as f64) * 3.2 - 2.2;
            let (mut zr, mut zi) = (0.0f64, 0.0f64);
            let mut steps = 0;
            while steps < 90 && zr * zr + zi * zi <= 4.0 {
                (zr, zi) = (zr * zr - zi * zi + cr, 2.0 * zr * zi + ci);
                steps += 1;
            }
            line.push(if steps == 90 { '@' } else { shades[steps % 9] as char });
        }
        println!("{}", line.trim_end());
    }
}
