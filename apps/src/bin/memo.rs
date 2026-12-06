//! memo: a page of notes in a window, kept in the app's own file. Type;
//! "Save" keeps it, and leaving with something unsaved asks first. The
//! same is in the menus along the top.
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
    let bar = ui::menus(0, 0, 640, 30, &[("File", &["Save", "-", "Leave"]), ("Page", &["Clear the page"]), ("Help", &["About memo"])]);
    ui::anchor(bar, ui::WIDE);
    let page = ui::area(24, 44, 592, 292, &String::from_utf8_lossy(&kept));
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
        // Red while there is something to lose, pale when all is kept.
        ui::ink(state, if changed { ui::RED } else { ui::PALE });
        ui::set_text(state, &if changed { String::from("Not saved yet") } else { format!("Saved: {} characters", ui::text(page).chars().count()) });
    };
    show(changed);
    loop {
        // What the menus say is done as if its button or key were pressed.
        let event = match ui::event(10_000) {
            Event::Picked(id, 0, 0) if id == bar => Event::Clicked(save),
            Event::Picked(id, 0, 2) if id == bar => Event::Key(bee::Key::Escape),
            other => other,
        };
        match event {
            Event::Closed => return,
            Event::Picked(id, 1, 0) if id == bar => {
                ui::set_text(page, "");
                changed = true;
                show(changed);
            }
            Event::Picked(id, 2, 0) if id == bar => ui::ask("memo", "A page of notes, kept in memo.txt.\nAn app in the sandbox, made of widgets.", &["Fine"]),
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
            Event::Clicked(id) if id == save && changed => {
                let kept = bee::write_file(FILE, ui::text(page).as_bytes());
                ui::notice(if kept { "Saved in memo.txt" } else { "Could not save: is there a disk?" });
                changed = false;
                show(changed);
            }
            _ => {}
        }
    }
}
