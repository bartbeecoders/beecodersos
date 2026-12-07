//! What an app may ask BeeCodersOs for.
//!
//! An app is a `no_std` Rust program compiled to WebAssembly
//! (`tools/build-apps.sh`). It runs in the kernel's sandbox
//! (`beenet/src/wasm.rs`, `kernel/src/apps.rs`): it has its own memory and
//! these functions, nothing else. A file `NAME.wasm` in `/apps` on the OS is
//! the command `NAME`.
//!
//! ```ignore
//! #![no_std]
//! #![no_main]
//! use bee::println;
//!
//! #[no_mangle]
//! pub extern "C" fn main() {
//!     println!("Hello, {}!", bee::args());
//! }
//! ```

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::fmt;

mod sys {
    #[link(wasm_import_module = "bee")]
    extern "C" {
        pub fn print(text: *const u8, len: usize);
        pub fn read_line(buffer: *mut u8, size: usize) -> i32;
        pub fn args(buffer: *mut u8, size: usize) -> i32;
        pub fn time_ms() -> i64;
        pub fn exit(code: i32) -> !;
        pub fn file_read(name: *const u8, name_len: usize, buffer: *mut u8, size: usize) -> i32;
        pub fn file_write(name: *const u8, name_len: usize, data: *const u8, size: usize) -> i32;
        pub fn file_remove(name: *const u8, name_len: usize) -> i32;
        pub fn show(pixels: *const u32, width: usize, height: usize) -> i32;
        pub fn key(wait_ms: u32) -> i32;
        pub fn ui_add(kind: u32, x: u32, y: u32, w: u32, h: u32, text: *const u8, len: usize, a: u32, b: u32) -> i32;
        pub fn ui_set(widget: u32, what: u32, value: u32) -> i32;
        pub fn ui_get(widget: u32) -> i32;
        pub fn ui_text(widget: u32, text: *const u8, len: usize) -> i32;
        pub fn ui_read(widget: u32, buffer: *mut u8, size: usize) -> i32;
        pub fn ui_notice(text: *const u8, len: usize) -> i32;
        pub fn ui_tip(widget: u32, text: *const u8, len: usize) -> i32;
        pub fn ui_hint(widget: u32, text: *const u8, len: usize) -> i32;
        pub fn ui_picture(widget: u32, pixels: *const u32, width: usize, height: usize) -> i32;
        pub fn ui_ask(title: *const u8, title_len: usize, text: *const u8, text_len: usize, buttons: *const u8, buttons_len: usize) -> i32;
        pub fn ui_event(wait_ms: u32) -> i64;
    }
}

/// Prints text where the command's output goes (the screen, a pipe, a file).
pub fn print(text: &str) {
    unsafe { sys::print(text.as_ptr(), text.len()) }
}

/// A line typed by the user (or the next line piped in), without its end.
/// `None`: there is no more (Ctrl+D, or the end of the pipe).
pub fn read_line() -> Option<String> {
    let mut buffer = [0u8; 1024];
    let n = unsafe { sys::read_line(buffer.as_mut_ptr(), buffer.len()) };
    let n = usize::try_from(n).ok()?;
    Some(String::from_utf8_lossy(&buffer[..n.min(buffer.len())]).into_owned())
}

/// What was typed after the command's name.
pub fn args() -> String {
    let mut buffer = [0u8; 1024];
    let n = unsafe { sys::args(buffer.as_mut_ptr(), buffer.len()) };
    let n = usize::try_from(n).unwrap_or(0).min(buffer.len());
    String::from_utf8_lossy(&buffer[..n]).into_owned()
}

/// The words typed after the command's name.
pub fn words() -> Vec<String> {
    args().split_whitespace().map(String::from).collect()
}

/// Milliseconds since the machine started.
pub fn time_ms() -> u64 {
    unsafe { sys::time_ms() as u64 }
}

/// Ends the app; a code other than 0 means it failed.
pub fn exit(code: i32) -> ! {
    unsafe { sys::exit(code) }
}

/// One of the app's own files (in `/apps/data/APP` on the OS): a plain
/// name like "list.txt", no folders. `None`: there is no such file.
pub fn read_file(name: &str) -> Option<Vec<u8>> {
    let size = unsafe { sys::file_read(name.as_ptr(), name.len(), core::ptr::null_mut(), 0) };
    let mut data = alloc::vec![0u8; usize::try_from(size).ok()?];
    let again = unsafe { sys::file_read(name.as_ptr(), name.len(), data.as_mut_ptr(), data.len()) };
    (again == size).then_some(data)
}

/// Writes one of the app's own files (1 MiB at most, 32 files); `false`:
/// the OS refused (no room, no folder for this app, not a plain name).
pub fn write_file(name: &str, data: &[u8]) -> bool {
    unsafe { sys::file_write(name.as_ptr(), name.len(), data.as_ptr(), data.len()) == 0 }
}

pub fn remove_file(name: &str) -> bool {
    unsafe { sys::file_remove(name.as_ptr(), name.len()) == 0 }
}

/// Shows a picture in the app's window: `width` x `height` pixels of
/// 0xRRGGBB, line by line, scaled to the window. An app that uses this
/// runs in a window of its own (and cannot print). `false`: the window was
/// closed, so the app should end.
pub fn show(pixels: &[u32], width: usize, height: usize) -> bool {
    pixels.len() >= width * height && unsafe { sys::show(pixels.as_ptr(), width, height) == 0 }
}

/// A key typed in the app's window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    /// Another key, by its code.
    Other(u32),
    /// Nothing was typed in that time.
    None,
    /// The window was closed: the app should end.
    Closed,
}

/// Waits `wait_ms` at most for a key in the app's window. Between two
/// pictures of something that moves, this is also the pause.
pub fn key(wait_ms: u32) -> Key {
    decode(unsafe { sys::key(wait_ms) })
}

fn decode(code: i32) -> Key {
    match code {
        0 => Key::None,
        10 => Key::Enter,
        8 => Key::Backspace,
        9 => Key::Tab,
        27 => Key::Escape,
        0x11_0001 => Key::Left,
        0x11_0002 => Key::Right,
        0x11_0003 => Key::Up,
        0x11_0004 => Key::Down,
        code if code < 0 => Key::Closed,
        code => match char::from_u32(code as u32).filter(|c| !c.is_control()) {
            Some(c) => Key::Char(c),
            None => Key::Other(code as u32),
        },
    }
}

/// Widgets: a window made of buttons, sliders, lists and the like, for
/// the mouse and the keyboard. An app that uses these runs in a window of
/// its own (and cannot print). Places and sizes are pixels in that window,
/// which is 640 x 400 unless the user made it larger.
///
/// ```ignore
/// let hello = ui::primary_button(24, 24, 120, 32, "Hello");
/// loop {
///     match ui::event(10_000) {
///         ui::Event::Clicked(id) if id == hello => ui::set_text(hello, "Hello!"),
///         ui::Event::Closed | ui::Event::Key(bee::Key::Escape) => return,
///         _ => {}
///     }
/// }
/// ```
pub mod ui {
    use super::sys;
    use alloc::string::String;

    /// A widget of this app.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Id(pub u32);

    /// The small pictures a button can carry (`set_icon`) or `icon` shows.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Symbol {
        Check,
        Cross,
        Plus,
        Minus,
        Folder,
        File,
        Search,
        Home,
        Star,
        Heart,
        Info,
        Warning,
        Play,
        Trash,
        Chip,
        Memory,
        Contrast,
        Gear,
    }

    /// What the user did.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Event {
        /// Nothing in that time.
        None,
        /// The window was closed: the app should end.
        Closed,
        /// A button was pressed (or Enter on a list).
        Clicked(Id),
        /// A check box or switch is now on or off.
        Toggled(Id, bool),
        /// A slider is now at this value.
        Changed(Id, u32),
        /// The text of a field was changed by typing.
        Edited(Id),
        /// Enter in a text field.
        Submitted(Id),
        /// Another line of a list, tab or choice of a select was chosen.
        Chosen(Id, usize),
        /// The mouse button is down on a picture, on this pixel of it (x,
        /// y); true: it went down just now, false: it was dragged there.
        Pointed(Id, usize, usize, bool),
        /// The name of a table's column was clicked (its place among the columns).
        Header(Id, usize),
        /// An entry of a menu bar was picked: the bar, the menu (its place
        /// among the titles) and the entry (its place in the menu).
        Picked(Id, usize, usize),
        /// The question of `ask` was answered with this button (Esc: 0).
        Answered(usize),
        /// A key the widgets have no use for (Esc).
        Key(super::Key),
    }

    fn add(kind: u32, place: (u32, u32, u32, u32), text: &str, a: u32, b: u32) -> Id {
        let (x, y, w, h) = place;
        Id(unsafe { sys::ui_add(kind, x, y, w, h, text.as_ptr(), text.len(), a, b) } as u32)
    }

    pub fn label(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(0, (x, y, w, h), text, 0, 0)
    }

    /// Text twice as large.
    /// Numbers as bars side by side, each with its name under it and its
    /// number over it; the largest is as high as the chart. `set_bars`
    /// gives it other ones.
    pub fn chart(x: u32, y: u32, w: u32, h: u32, bars: &[(&str, u32)]) -> Id {
        add(22, (x, y, w, h), &bar_text(bars), 0, 0)
    }

    /// Numbers as one line from left to right, from the least at the
    /// bottom to the most at the top: how something went. `set_trend`
    /// gives it other numbers (256 at most).
    pub fn trend(x: u32, y: u32, w: u32, h: u32, numbers: &[u32]) -> Id {
        add(30, (x, y, w, h), &trend_text(numbers), 0, 0)
    }

    /// Other numbers for a trend.
    pub fn set_trend(trend: Id, numbers: &[u32]) {
        set_text(trend, &trend_text(numbers));
    }

    fn trend_text(numbers: &[u32]) -> String {
        numbers.iter().map(|number| alloc::format!("{number}\n")).collect()
    }

    /// Other bars for a chart.
    pub fn set_bars(chart: Id, bars: &[(&str, u32)]) {
        set_text(chart, &bar_text(bars));
    }

    fn bar_text(bars: &[(&str, u32)]) -> String {
        bars.iter().map(|(name, number)| alloc::format!("{name}\t{number}\n")).collect()
    }

    /// A surface of its own for widgets that belong together: lighter than
    /// the window, round at its corners. Add it before the widgets on it.
    pub fn card(x: u32, y: u32, w: u32, h: u32) -> Id {
        add(37, (x, y, w, h), "", 0, 0)
    }

    /// A frame around widgets that belong together, with a name in its top
    /// edge ("": none). Add it before the widgets inside it.
    pub fn panel(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(20, (x, y, w, h), text, 0, 0)
    }

    /// A thin line through the middle of this place: across, or down when
    /// the place is higher than it is wide.
    pub fn line(x: u32, y: u32, w: u32, h: u32) -> Id {
        add(21, (x, y, w, h), "", 0, 0)
    }

    pub fn heading(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(1, (x, y, w, h), text, 0, 0)
    }

    pub fn button(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(2, (x, y, w, h), text, 0, 0)
    }

    /// Somebody: a disc with the first letters of their name ("Maya Bee":
    /// MB), in a color that goes with the name. `set_text` gives it
    /// another name.
    pub fn avatar(x: u32, y: u32, w: u32, h: u32, name: &str) -> Id {
        add(32, (x, y, w, h), name, 0, 0)
    }

    /// A number or a word in a small pill in the accent color, as wide as
    /// it needs: how many there are, "New". `set_text` changes it; with ""
    /// it does not show.
    pub fn badge(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(24, (x, y, w, h), text, 0, 0)
    }

    /// Words in a box of their own with a bar of color at its left:
    /// something to know before going on. They go on in the next row like
    /// a paragraph's. `ink(note, RED)` for what went wrong, `PALE` for
    /// what matters less.
    pub fn note(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(35, (x, y, w, h), text, 0, 0)
    }

    /// Words to read that go on in the next row by themselves, in whatever
    /// width the place has (a label is one line); "\n" starts a new row.
    pub fn paragraph(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(27, (x, y, w, h), text, 0, 0)
    }

    /// A ring of dots with a light going round: something is going on,
    /// wait. It turns by itself while the app waits in `event`; show it
    /// with `set_visible` only for as long as there is something to wait for.
    pub fn busy(x: u32, y: u32, w: u32, h: u32) -> Id {
        add(26, (x, y, w, h), "", 0, 0)
    }

    /// Words to click, in the accent color: `Event::Clicked`, like a button.
    pub fn link(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(23, (x, y, w, h), text, 0, 0)
    }

    /// The button that matters most, in the accent color.
    pub fn primary_button(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(3, (x, y, w, h), text, 0, 0)
    }

    pub fn checkbox(x: u32, y: u32, w: u32, h: u32, text: &str, on: bool) -> Id {
        add(4, (x, y, w, h), text, on as u32, 0)
    }

    /// One of a few choices: of the radio buttons with the same `group`
    /// (0 to 255) one is on. A click gives `Event::Toggled(it, true)`;
    /// `value` says whether it is on.
    pub fn radio(x: u32, y: u32, w: u32, h: u32, text: &str, on: bool, group: u32) -> Id {
        add(16, (x, y, w, h), text, on as u32, group)
    }

    /// A button that stays down: a click turns it on (it is in the accent
    /// color then), another click off (`Event::Toggled`). It can have a
    /// symbol (`set_icon`), alone or before its name.
    pub fn toggle(x: u32, y: u32, w: u32, h: u32, text: &str, on: bool) -> Id {
        add(29, (x, y, w, h), text, on as u32, 0)
    }

    pub fn switch(x: u32, y: u32, w: u32, h: u32, text: &str, on: bool) -> Id {
        add(5, (x, y, w, h), text, on as u32, 0)
    }

    /// `max` stars in a row (10 at most), `value` of them lit. A click on
    /// a star lights it and those before it, a click on the last lit one
    /// puts it out (`Event::Changed`); each star takes 22 pixels.
    pub fn rating(x: u32, y: u32, w: u32, h: u32, value: u32, max: u32) -> Id {
        add(28, (x, y, w, h), "", value, max)
    }

    /// From 0 to `max`, at `value`.
    /// A whole number from 0 to `max` between a minus and a plus: a click
    /// makes it one less or one more (`Event::Changed`).
    pub fn stepper(x: u32, y: u32, w: u32, h: u32, value: u32, max: u32) -> Id {
        add(17, (x, y, w, h), "", value, max)
    }

    pub fn slider(x: u32, y: u32, w: u32, h: u32, value: u32, max: u32) -> Id {
        add(6, (x, y, w, h), "", value, max)
    }

    /// Which keys to press, each as a small cap: "Ctrl+S" is two caps
    /// with a plus between them, "Tab Esc" two caps side by side.
    pub fn keys(x: u32, y: u32, w: u32, h: u32, keys: &str) -> Id {
        add(34, (x, y, w, h), keys, 0, 0)
    }

    /// How full something is, a disk or a battery: a bar that warns when
    /// three quarters are full and is red from nine tenths on.
    /// `set_value` changes it.
    pub fn meter(x: u32, y: u32, w: u32, h: u32, value: u32, max: u32) -> Id {
        add(33, (x, y, w, h), "", value, max)
    }

    pub fn progress(x: u32, y: u32, w: u32, h: u32, value: u32, max: u32) -> Id {
        add(7, (x, y, w, h), "", value, max)
    }

    /// One line of text to type in.
    pub fn field(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(8, (x, y, w, h), text, 0, 0)
    }

    /// Many lines of text to type in: Enter starts a new line, a long line
    /// goes on in the next row. `text` gives what is in it (4000
    /// characters at most), `Event::Edited` says it changed.
    pub fn area(x: u32, y: u32, w: u32, h: u32, text: &str) -> Id {
        add(14, (x, y, w, h), text, 0, 0)
    }

    /// A table: a list with columns. `columns` has each one's name and its
    /// width in pixels (the last takes the room that is left); a row is a
    /// line with a tab between its cells. `set_lines` gives it other
    /// rows, `value` is the chosen row; a click on a column's name gives
    /// `Event::Header` (to put the rows in that order, say).
    pub fn table<T: AsRef<str>>(x: u32, y: u32, w: u32, h: u32, columns: &[(&str, u32)], rows: &[T]) -> Id {
        let mut text = String::new();
        for (i, (name, width)) in columns.iter().enumerate() {
            if i > 0 {
                text.push('\t');
            }
            text.push_str(&alloc::format!("{name}:{width}"));
        }
        for row in rows {
            text.push('\n');
            text.push_str(row.as_ref());
        }
        add(18, (x, y, w, h), &text, 0, 0)
    }

    /// A menu bar: titles, each with the entries of its menu ("-" is a
    /// line between entries). Picking one gives `Event::Picked`. Usually
    /// along the top of the window: `menus(0, 0, 640, 30, ...)`, anchored `WIDE`.
    pub fn menus(x: u32, y: u32, w: u32, h: u32, menus: &[(&str, &[&str])]) -> Id {
        let mut text = String::new();
        for (title, entries) in menus {
            text.push_str(title);
            text.push('\n');
            for entry in *entries {
                text.push(' ');
                text.push_str(entry);
                text.push('\n');
            }
        }
        add(15, (x, y, w, h), &text, 0, 0)
    }

    /// Lines to choose one from, in rows of 24 pixels.
    pub fn list(x: u32, y: u32, w: u32, h: u32, lines: &[&str]) -> Id {
        add(9, (x, y, w, h), &lines.join("\n"), 0, 0)
    }

    pub fn tabs(x: u32, y: u32, w: u32, h: u32, names: &[&str]) -> Id {
        add(10, (x, y, w, h), &names.join("\n"), 0, 0)
    }

    /// The way to where one is, part after part (Hive > Comb > Cell). A
    /// click on a part before the last: `Event::Chosen` with its place;
    /// `set_crumbs` then shows the parts that are left.
    pub fn crumbs(x: u32, y: u32, w: u32, h: u32, parts: &[&str]) -> Id {
        add(31, (x, y, w, h), &parts.join("\n"), 0, 0)
    }

    /// Other parts for crumbs.
    pub fn set_crumbs(crumbs: Id, parts: &[&str]) {
        set_text(crumbs, &parts.join("\n"));
    }

    /// A few choices side by side in one frame, all in sight, one of them
    /// chosen: `Event::Chosen`, `value` tells which.
    pub fn segments(x: u32, y: u32, w: u32, h: u32, choices: &[&str], chosen: usize) -> Id {
        add(25, (x, y, w, h), &choices.join("\n"), chosen as u32, 0)
    }

    /// The places of a program one under the other, for the window's left
    /// side: a row each (38 pixels with the room between two), the open
    /// one marked: `Event::Chosen`, `value` tells which.
    pub fn sidebar(x: u32, y: u32, w: u32, h: u32, places: &[&str], chosen: usize) -> Id {
        add(36, (x, y, w, h), &places.join("\n"), chosen as u32, 0)
    }

    /// A sidebar with a symbol before each place's name; the open place's
    /// symbol has the accent color.
    pub fn sidebar_with_symbols(x: u32, y: u32, w: u32, h: u32, places: &[(Symbol, &str)], chosen: usize) -> Id {
        // A line for each place: its symbol's number, a tab, its name.
        let lines: alloc::vec::Vec<String> = places.iter().map(|(symbol, name)| alloc::format!("{}\t{name}", *symbol as u32 + 1)).collect();
        add(36, (x, y, w, h), &lines.join("\n"), chosen as u32, 0)
    }

    /// A handful of choices in a menu that opens under it.
    pub fn select(x: u32, y: u32, w: u32, h: u32, choices: &[&str]) -> Id {
        add(11, (x, y, w, h), &choices.join("\n"), 0, 0)
    }

    /// Colors (0xRRGGBB, 16 at most) to choose one from: squares in a row,
    /// each as large as `h`, 6 pixels apart. `value` is the chosen one's
    /// place; a click gives `Event::Chosen`.
    pub fn swatches(x: u32, y: u32, w: u32, h: u32, colors: &[u32], chosen: u32) -> Id {
        let mut text = String::new();
        for color in colors {
            text.push_str(&alloc::format!("{color:06X}\n"));
        }
        add(19, (x, y, w, h), &text, chosen, 0)
    }

    pub fn icon(x: u32, y: u32, w: u32, h: u32, symbol: Symbol) -> Id {
        add(12, (x, y, w, h), "", symbol as u32, 0)
    }

    /// A place for a picture of the app's own pixels, which `set_picture`
    /// gives it: shown as large as fits, its shape kept. The mouse on it
    /// gives `Event::Pointed`.
    pub fn picture(x: u32, y: u32, w: u32, h: u32) -> Id {
        add(13, (x, y, w, h), "", 0, 0)
    }

    /// The pixels a picture shows: `width` x `height` of 0xRRGGBB, line by
    /// line (1024 each way at most). `false`: refused.
    pub fn set_picture(widget: Id, pixels: &[u32], width: usize, height: usize) -> bool {
        pixels.len() >= width * height && unsafe { sys::ui_picture(widget.0, pixels.as_ptr(), width, height) == 0 }
    }

    /// A slider's or progress bar's value; 1 for a box or switch that is
    /// on; the chosen line of a list, tab or choice of a select.
    pub fn value(widget: Id) -> u32 {
        unsafe { sys::ui_get(widget.0) as u32 }
    }

    pub fn set_value(widget: Id, value: u32) {
        unsafe { sys::ui_set(widget.0, 0, value) };
    }

    /// Switched off, a widget is pale and takes no clicks or keys.
    pub fn set_enabled(widget: Id, enabled: bool) {
        unsafe { sys::ui_set(widget.0, 1, enabled as u32) };
    }

    /// Hidden widgets are not there (the pages of other tabs).
    pub fn set_visible(widget: Id, visible: bool) {
        unsafe { sys::ui_set(widget.0, 2, visible as u32) };
    }

    /// The symbol before a button's text.
    pub fn set_icon(widget: Id, symbol: Option<Symbol>) {
        unsafe { sys::ui_set(widget.0, 3, symbol.map_or(0, |symbol| symbol as u32 + 1)) };
    }

    /// For `anchor`: what a widget does when the window is larger than
    /// 640 x 400. Add them up: `RIGHT + BOTTOM` stays in the bottom right
    /// corner, `WIDE + TALL` fills the room there is.
    pub const RIGHT: u32 = 1;
    pub const BOTTOM: u32 = 2;
    pub const WIDE: u32 = 4;
    pub const TALL: u32 = 8;

    /// Shows which column a table's rows are in the order of: an arrow
    /// after that column's name, up for small to large, down (`down`) for
    /// the other way. `None`: no arrow. (The app sorts the rows itself.)
    pub fn sorted(table: Id, by: Option<(usize, bool)>) {
        let mark = by.map_or(0, |(column, down)| 1 + 2 * column as u32 + down as u32);
        unsafe { sys::ui_set(table.0, 6, mark) };
    }

    /// The color of words: as all text, paler, the accent color, red.
    pub const PLAIN: u32 = 0;
    pub const PALE: u32 = 1;
    pub const ACCENT: u32 = 2;
    pub const RED: u32 = 3;

    /// The color of the words of a label, a heading or a paragraph:
    /// `PALE` for what matters less, `ACCENT`, `RED` for what went wrong
    /// (`PLAIN`: as all text, as without this).
    pub fn ink(label: Id, how: u32) {
        unsafe { sys::ui_set(label.0, 10, how) };
    }

    /// A button that warns, in red: for what cannot be taken back
    /// ("Delete", "Clear all"). It works like any other button.
    pub fn danger(button: Id, danger: bool) {
        unsafe { sys::ui_set(button.0, 9, danger as u32) };
    }

    /// Where the words of a label or a heading stand in its place.
    pub const LEFT: u32 = 0;
    pub const MIDDLE: u32 = 1;
    pub const AT_RIGHT: u32 = 2;

    /// The words of a label or a heading at the left of its place (`LEFT`,
    /// as without this), in the middle (`MIDDLE`) or at the right (`AT_RIGHT`).
    pub fn align(label: Id, how: u32) {
        unsafe { sys::ui_set(label.0, 8, how) };
    }

    /// A field for a password: what is typed shows as stars (`text` gives
    /// it as it was typed).
    pub fn secret(field: Id, secret: bool) {
        unsafe { sys::ui_set(field.0, 7, secret as u32) };
    }

    /// In a larger window the widget follows the window's right or bottom
    /// edge, or grows wider or taller with it (see `RIGHT`). Without this
    /// it stays where it is.
    pub fn anchor(widget: Id, how: u32) {
        unsafe { sys::ui_set(widget.0, 5, how) };
    }

    /// The dark theme for the whole window, or the light one.
    pub fn set_dark(dark: bool) {
        unsafe { sys::ui_set(0, 4, dark as u32) };
    }

    /// A few words about a button, slider, field or other widget one can
    /// click (60 characters at most), shown when the pointer rests on it.
    pub fn tip(widget: Id, text: &str) {
        unsafe { sys::ui_tip(widget.0, text.as_ptr(), text.len()) };
    }

    /// Pale words in a field for as long as it is empty, that say what to
    /// type there (60 characters at most).
    pub fn hint(field: Id, text: &str) {
        unsafe { sys::ui_hint(field.0, text.as_ptr(), text.len()) };
    }

    pub fn set_text(widget: Id, text: &str) {
        unsafe { sys::ui_text(widget.0, text.as_ptr(), text.len()) };
    }

    /// Other lines for a list, names for tabs, choices for a select; the
    /// first is chosen.
    pub fn set_lines<T: AsRef<str>>(widget: Id, lines: &[T]) {
        let mut text = String::new();
        for line in lines {
            text.push_str(line.as_ref());
            text.push('\n');
        }
        set_text(widget, &text);
    }

    /// A widget's text: what was typed in a field or a text area, the
    /// chosen line of a list.
    pub fn text(widget: Id) -> String {
        let mut buffer = alloc::vec![0u8; 16 * 1024];
        let n = unsafe { sys::ui_read(widget.0, buffer.as_mut_ptr(), buffer.len()) };
        let n = usize::try_from(n).unwrap_or(0).min(buffer.len());
        String::from_utf8_lossy(&buffer[..n]).into_owned()
    }

    /// A few words in the bottom right corner of the window (60 characters
    /// at most) that go by themselves after a few seconds: "Saved". Nothing to
    /// click, and the app goes on meanwhile.
    pub fn notice(text: &str) {
        unsafe { sys::ui_notice(text.as_ptr(), text.len()) };
    }

    /// Ask a question over the window: a title, a few lines of text and
    /// up to four buttons, the last one being what Enter presses.
    /// `Event::Answered` tells which; until then nothing else is clicked.
    pub fn ask(title: &str, text: &str, buttons: &[&str]) {
        let buttons = buttons.join("\n");
        unsafe { sys::ui_ask(title.as_ptr(), title.len(), text.as_ptr(), text.len(), buttons.as_ptr(), buttons.len()) };
    }

    /// Shows the window as it is now, and waits `wait_ms` at most (10 s at
    /// most) for the user to do something.
    pub fn event(wait_ms: u32) -> Event {
        let code = unsafe { sys::ui_event(wait_ms) };
        if code < 0 {
            return Event::Closed;
        }
        let (kind, id, value) = (code >> 48, Id((code >> 32) as u32 & 0xFFFF), code as u32);
        match kind {
            1 => Event::Clicked(id),
            2 => Event::Toggled(id, value != 0),
            3 => Event::Changed(id, value),
            4 => Event::Edited(id),
            5 => Event::Submitted(id),
            6 => Event::Chosen(id, value as usize),
            7 => Event::Answered(value as usize),
            11 => Event::Header(id, value as usize),
            10 => Event::Picked(id, (value >> 16 & 0xFF) as usize, (value & 0xFFFF) as usize),
            8 => Event::Key(super::decode(value as i32)),
            9 => Event::Pointed(id, (value >> 12 & 0xFFF) as usize, (value & 0xFFF) as usize, value >> 24 != 0),
            _ => Event::None,
        }
    }
}

pub struct Out;

impl fmt::Write for Out {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        print(text);
        Ok(())
    }
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{
        let _ = core::fmt::Write::write_fmt(&mut $crate::Out, format_args!($($arg)*));
    }};
}

#[macro_export]
macro_rules! println {
    () => { $crate::print("\n") };
    ($($arg:tt)*) => {{
        $crate::print!($($arg)*);
        $crate::print("\n");
    }};
}

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("app panic: {}", info.message());
    exit(101)
}

/// Memory for `alloc`: handed out from the end of the app's memory, which
/// grows as needed. Freed blocks up to 32 KiB are kept in lists by size
/// (powers of two) and used again; a larger one is given back only when it
/// is the last one handed out.
struct Heap {
    next: UnsafeCell<usize>,
    end: UnsafeCell<usize>,
    free: UnsafeCell<[usize; 16]>,
}

// An app has one thread.
unsafe impl Sync for Heap {}

#[cfg_attr(target_arch = "wasm32", global_allocator)]
#[allow(dead_code)]
static HEAP: Heap = Heap { next: UnsafeCell::new(0), end: UnsafeCell::new(0), free: UnsafeCell::new([0; 16]) };

const PAGE: usize = 65536;

/// How large a block for this is, and which list it belongs to: 16, 32, ...
/// 32768 bytes (lists 4 to 15), or whole pages (no list).
fn block(layout: Layout) -> (usize, Option<usize>) {
    let size = layout.size().max(layout.align()).max(16);
    if size <= PAGE / 2 {
        let size = size.next_power_of_two();
        (size, Some(size.trailing_zeros() as usize))
    } else {
        (size.saturating_add(PAGE - 1) & !(PAGE - 1), None)
    }
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let (size, list) = block(layout);
        let free = &mut *self.free.get();
        if let Some(list) = list {
            if free[list] != 0 {
                let block = free[list] as *mut usize;
                free[list] = *block;
                return block as *mut u8;
            }
        }
        let next = &mut *self.next.get();
        let end = &mut *self.end.get();
        if *end == 0 {
            // The first time: the heap starts where the memory ends now.
            *next = memory_bytes();
            *end = *next;
        }
        // A block of 2^n bytes starts at a multiple of 2^n (a page at most).
        let align = size.min(PAGE);
        let start = (*next + align - 1) & !(align - 1);
        let Some(after) = start.checked_add(size).filter(|&after| after < 1 << 31) else { return core::ptr::null_mut() };
        if after > *end {
            if grow((after - *end).div_ceil(PAGE)) == usize::MAX {
                return core::ptr::null_mut();
            }
            *end = memory_bytes();
        }
        *next = after;
        start as *mut u8
    }

    unsafe fn dealloc(&self, block_start: *mut u8, layout: Layout) {
        let (size, list) = block(layout);
        match list {
            Some(list) => {
                let free = &mut *self.free.get();
                *(block_start as *mut usize) = free[list];
                free[list] = block_start as usize;
            }
            None => {
                let next = &mut *self.next.get();
                if block_start as usize + size == *next {
                    *next = block_start as usize;
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn grow(pages: usize) -> usize {
    core::arch::wasm32::memory_grow(0, pages)
}
#[cfg(target_arch = "wasm32")]
fn memory_bytes() -> usize {
    core::arch::wasm32::memory_size(0) * 65536
}
#[cfg(not(target_arch = "wasm32"))]
fn grow(_pages: usize) -> usize {
    usize::MAX
}
#[cfg(not(target_arch = "wasm32"))]
fn memory_bytes() -> usize {
    0
}
