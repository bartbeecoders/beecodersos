//! planets: the eight planets in a table. A click on a column's name puts
//! them in that order; once more turns the order around. Esc leaves.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use bee::ui::{self, Event};

/// Name, diameter in km, moons, hours in a day, days in a year.
const PLANETS: [(&str, u32, u32, u32, u32); 8] = [
    ("Mercury", 4_879, 0, 4_223, 88),
    ("Venus", 12_104, 0, 2_802, 225),
    ("Earth", 12_756, 1, 24, 365),
    ("Mars", 6_792, 2, 25, 687),
    ("Jupiter", 142_984, 95, 10, 4_331),
    ("Saturn", 120_536, 146, 11, 10_747),
    ("Uranus", 51_118, 28, 17, 30_589),
    ("Neptune", 49_528, 16, 16, 59_800),
];
const COLUMNS: [(&str, u32); 5] = [("Planet", 120), ("Diameter (km)", 136), ("Moons", 72), ("Day (hours)", 120), ("Year (days)", 120)];

/// The rows in the order of a column, from small to large or the other way.
fn rows(column: usize, down: bool) -> Vec<String> {
    let mut planets = PLANETS;
    match column {
        0 => planets.sort_by_key(|p| p.0),
        1 => planets.sort_by_key(|p| p.1),
        2 => planets.sort_by_key(|p| p.2),
        3 => planets.sort_by_key(|p| p.3),
        _ => planets.sort_by_key(|p| p.4),
    }
    if down {
        planets.reverse();
    }
    planets.iter().map(|(name, km, moons, day, year)| format!("{name}\t{km}\t{moons}\t{day}\t{year}")).collect()
}

#[no_mangle]
pub extern "C" fn main() {
    ui::heading(24, 12, 400, 32, "Planets");
    // As they lie from the sun: by the length of their year.
    let (mut column, mut down) = (4, false);
    let table = ui::table(24, 56, 592, 258, &COLUMNS, &rows(column, down));
    let about = ui::label(24, 328, 592, 20, "");
    let help = ui::label(24, 360, 592, 20, "Click the name of a column to sort by it; once more turns it around.");
    ui::anchor(table, ui::WIDE + ui::TALL);
    ui::anchor(about, ui::BOTTOM);
    ui::anchor(help, ui::BOTTOM);
    let show = |column: usize, down: bool| {
        ui::sorted(table, Some((column, down)));
        ui::set_text(about, &format!("By {}, {}", COLUMNS[column].0.to_lowercase(), match (column, down) {
            (0, false) => "from A to Z",
            (0, true) => "from Z to A",
            (_, false) => "the smallest first",
            (_, true) => "the largest first",
        }));
    };
    show(column, down);
    loop {
        match ui::event(10_000) {
            Event::Closed | Event::Key(bee::Key::Escape) => return,
            Event::Header(id, clicked) if id == table && clicked < COLUMNS.len() => {
                down = clicked == column && !down;
                column = clicked;
                ui::set_lines(table, &rows(column, down));
                show(column, down);
            }
            _ => {}
        }
    }
}
