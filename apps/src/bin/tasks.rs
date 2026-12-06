//! tasks: a list of things to do in a window made of widgets, kept in the
//! app's own file. Type a task and press Enter (or "Add"); choose one and
//! press "Done" when it is; "Clear all" asks first. Esc leaves.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use bee::ui::{self, Event, Id, Symbol};

const FILE: &str = "tasks.txt";
const MAX_TASKS: usize = 200;

struct Window {
    field: Id,
    add: Id,
    list: Id,
    done: Id,
    clear: Id,
    count: Id,
    badge: Id,
}

impl Window {
    /// Show the tasks; `chosen` is the one to choose.
    fn show(&self, tasks: &[String], chosen: usize) {
        ui::set_lines(self.list, tasks);
        ui::set_value(self.list, chosen as u32);
        ui::set_enabled(self.done, !tasks.is_empty());
        ui::set_enabled(self.clear, !tasks.is_empty());
        // Beside the heading: how many (nothing when there are none).
        ui::set_text(self.badge, &if tasks.is_empty() { String::new() } else { format!("{}", tasks.len()) });
        ui::set_text(self.count, &match tasks.len() {
            0 => String::from("Nothing to do"),
            1 => String::from("1 task"),
            n => format!("{n} tasks"),
        });
    }
}

fn save(tasks: &[String]) {
    let mut text = tasks.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    bee::write_file(FILE, text.as_bytes());
}

#[no_mangle]
pub extern "C" fn main() {
    let text = bee::read_file(FILE).unwrap_or_default();
    let mut tasks: Vec<String> = String::from_utf8_lossy(&text).lines().filter(|line| !line.trim().is_empty()).map(String::from).collect();

    ui::heading(24, 12, 300, 32, "Tasks");
    let window = Window {
        field: ui::field(24, 56, 464, 32, ""),
        add: ui::primary_button(500, 56, 116, 32, "Add"),
        list: ui::list(24, 100, 592, 222, &[]),
        done: ui::button(24, 336, 116, 32, "Done"),
        clear: ui::button(152, 336, 132, 32, "Clear all"),
        count: ui::label(304, 336, 312, 32, ""),
        badge: ui::badge(116, 18, 64, 20, ""),
    };
    ui::set_icon(window.add, Some(Symbol::Plus));
    ui::set_icon(window.done, Some(Symbol::Check));
    ui::set_icon(window.clear, Some(Symbol::Trash));
    ui::danger(window.clear, true);
    ui::hint(window.field, "What is there to do?");
    ui::tip(window.add, "Put it on the list (or press Enter)");
    ui::tip(window.done, "Take the chosen task off the list");
    ui::tip(window.clear, "Take every task off the list");
    // In a larger window the list takes the room, the rest keeps to its edge.
    ui::anchor(window.field, ui::WIDE);
    ui::anchor(window.add, ui::RIGHT);
    ui::anchor(window.list, ui::WIDE + ui::TALL);
    for below in [window.done, window.clear] {
        ui::anchor(below, ui::BOTTOM);
    }
    // How many, at the right under the list's right edge.
    ui::align(window.count, ui::AT_RIGHT);
    ui::anchor(window.count, ui::BOTTOM + ui::RIGHT);
    window.show(&tasks, 0);

    loop {
        match ui::event(10_000) {
            Event::Closed | Event::Key(bee::Key::Escape) => return,
            Event::Submitted(id) | Event::Clicked(id) if id == window.field || id == window.add => {
                let task = ui::text(window.field);
                let task = task.trim();
                if !task.is_empty() && tasks.len() < MAX_TASKS {
                    tasks.push(String::from(task));
                    save(&tasks);
                    ui::set_text(window.field, "");
                    window.show(&tasks, tasks.len() - 1);
                }
            }
            Event::Clicked(id) if id == window.done => {
                let chosen = ui::value(window.list) as usize;
                if chosen < tasks.len() {
                    tasks.remove(chosen);
                    save(&tasks);
                    window.show(&tasks, chosen.min(tasks.len().saturating_sub(1)));
                }
            }
            Event::Clicked(id) if id == window.clear => {
                ui::ask("Clear all tasks?", "Every task goes off the list, done or not.", &["Cancel", "Clear all"]);
            }
            Event::Answered(1) => {
                tasks.clear();
                save(&tasks);
                window.show(&tasks, 0);
            }
            _ => {}
        }
    }
}
