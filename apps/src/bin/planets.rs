//! planets: the eight planets in a table. A click on a column's name puts
//! them in that order; once more turns the order around. Under it the
//! numbers of that column as bars. Esc leaves.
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

/// The planets in the order of a column, from small to large or the other way.
fn sorted(column: usize, down: bool) -> Vec<(&'static str, u32, u32, u32, u32)> {
    let mut planets = PLANETS.to_vec();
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
    planets
}

fn rows(column: usize, down: bool) -> Vec<String> {
    sorted(column, down).iter().map(|(name, km, moons, day, year)| format!("{name}\t{km}\t{moons}\t{day}\t{year}")).collect()
}

/// The numbers of a column in the same order (for the names: the diameters).
fn bars(column: usize, down: bool) -> Vec<(&'static str, u32)> {
    let mut planets = sorted(column, down);
    planets.drain(..).map(|p| (p.0, [p.1, p.1, p.2, p.3, p.4][column.min(4)])).collect()
}

#[no_mangle]
pub extern "C" fn main() {
    ui::heading(24, 12, 400, 32, "Planets");
    // As they lie from the sun: by the length of their year.
    let (mut column, mut down) = (4, false);
    let table = ui::table(24, 56, 592, 222, &COLUMNS, &rows(column, down));
    let about = ui::label(24, 284, 592, 20, "");
    ui::ink(about, ui::PALE);
    let chart = ui::chart(24, 308, 592, 84, &[]);
    ui::tip(table, "Click a column's name to sort; double-click a planet");
    ui::anchor(table, ui::WIDE + ui::TALL);
    ui::anchor(about, ui::BOTTOM);
    ui::anchor(chart, ui::WIDE + ui::BOTTOM);
    let show = |column: usize, down: bool| {
        ui::sorted(table, Some((column, down)));
        ui::set_bars(chart, &bars(column, down));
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
            // A double click on a planet, or Enter: a word about it.
            Event::Clicked(id) if id == table => {
                if let Some((name, km, moons, day, year)) = sorted(column, down).get(ui::value(table) as usize) {
                    ui::notice(&format!("{name}: {km} km, {moons} moons, {day} h, {year} d"));
                }
            }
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
