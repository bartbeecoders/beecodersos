//! memo: a page of notes in a window, kept in the app's own file. Type;
//! "Save" keeps it, and leaving with something unsaved asks first.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use bee::ui::{self, Event, Symbol};

const FILE: &str = "memo.txt";

#[no_mangle]
pub extern "C" fn main() {
    let kept = bee::read_file(FILE).unwrap_or_default();
    ui::heading(24, 12, 300, 32, "Memo");
    let page = ui::area(24, 56, 592, 280, &String::from_utf8_lossy(&kept));
    let save = ui::primary_button(24, 352, 116, 32, "Save");
    let state = ui::label(160, 352, 456, 32, "");
    ui::set_icon(save, Some(Symbol::Check));
    ui::tip(save, "Keep the page in memo.txt");
    // In a larger window the page takes the room.
    ui::anchor(page, ui::WIDE + ui::TALL);
    ui::anchor(save, ui::BOTTOM);
    ui::anchor(state, ui::BOTTOM);

    let mut changed = false;
    let show = |changed: bool| {
        ui::set_enabled(save, changed);
        ui::set_text(state, &if changed { String::from("Not saved yet") } else { format!("Saved: {} characters", ui::text(page).chars().count()) });
    };
    show(changed);
    loop {
        match ui::event(10_000) {
            Event::Closed => return,
            Event::Key(bee::Key::Escape) if !changed => return,
            Event::Key(bee::Key::Escape) => ui::ask("Leave without saving?", "What you typed since the last save is lost.", &["Stay", "Leave", "Save and leave"]),
            Event::Answered(1) => return,
            Event::Answered(2) => {
                bee::write_file(FILE, ui::text(page).as_bytes());
                return;
            }
            Event::Edited(id) if id == page && !changed => {
                changed = true;
                show(changed);
            }
            Event::Clicked(id) if id == save => {
                bee::write_file(FILE, ui::text(page).as_bytes());
                changed = false;
                show(changed);
            }
            _ => {}
        }
    }
}
