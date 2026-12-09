//! Widgets for apps: what the `bee.ui_*` functions of the sandbox (apps.rs)
//! do with an app's form. An app names everything by number: the kind of a
//! widget, a symbol, what to set; `AppUi` turns those into the form of
//! `ui.rs` and its events back into numbers. Nothing an app passes is
//! trusted: sizes, counts and texts all have a limit here.
//!
//!   kinds: 0 label, 1 heading, 2 button, 3 button in the accent color,
//!          4 check box (a: on), 5 switch (a: on), 6 slider (a: value,
//!          b: the most), 7 progress bar (a, b), 8 text field, 9 list,
//!          10 tabs, 11 select (the text of these three: a line for each
//!          choice), 12 symbol (a: its place in `symbols::ALL`), 13 picture
//!          (its pixels come with `ui_picture`), 14 text area (many lines),
//!          25 segments (choices side by side, one chosen: text a line
//!          for each, a the chosen one; event 6),
//!          26 busy sign (a ring of dots with a light going round),
//!          30 trend (a line; text: a whole number in each line),
//!          33 meter (how full: a of b; it warns from three quarters on),
//!          34 keys (its text names keys, each drawn as a cap: "Ctrl+S"),
//!          35 note (its text in a box with a bar of color at its left),
//!          32 avatar (a disc with the first letters of its text, a name),
//!          31 crumbs (the way to where one is; text: a part in each
//!          line; a click on a part before the last is event 6),
//!          29 toggle (a button that stays down: a is on; event 2),
//!          28 rating (stars: a so many lit, of b, 10 at most; event 3),
//!          27 paragraph (words to read, in as many rows as they need),
//!          23 link (words to click: event 1), 24 badge (a number or a
//!          word in a pill; no text: nothing),
//!          22 chart (bars; text: a line for each, its name, a tab, a
//!          whole number),
//!          20 panel (a frame around other widgets, its text in the top
//!          edge; add it before them), 21 line (across, or down if higher than wide),
//!          19 swatches (colors to choose one from; text: a line for each,
//!          six hex digits RRGGBB; a: the chosen one; 16 at most),
//!          18 table (a list with columns; the first line of its text has
//!          the columns, a tab between them, each "Name:width in pixels";
//!          the other lines are its rows, a tab between their cells),
//!          17 stepper (a: value, b: max),
//!          16 radio button (a: on, b: its group: one of a group is on),
//!          15 menu bar (text: a line for each title, and under it a line
//!          that starts with a space for each entry of its menu)
//!          36 sidebar (text: a line for each place, which may begin with
//!          a symbol's number (its place in `symbols::ALL` + 1) and a tab; a: the open one),
//!   set:   0 value, 1 enabled, 2 visible, 3 symbol (its place + 1; 0: none),
//!          7 a field is secret (what is typed shows as stars),
//!          8 where a label's or heading's words stand: 0 left, 1 middle, 2 right,
//!          9 a button warns, in red (for what cannot be taken back),
//!          10 the color of a label's, heading's or paragraph's words:
//!          0 as all text, 1 paler, 2 the accent color, 3 red,
//!          6 a table's sort mark (0 none, else 1 + 2 * column + 1 if from
//!          large to small),
//!          4 the dark theme (for the whole form), 5 what it does in a
//!          larger window: 1 follow the right edge + 2 the bottom edge
//!          + 4 grow wider + 8 grow taller
//!   event: kind << 48 | widget << 32 | value, with kind 1 clicked,
//!          2 toggled, 3 changed, 4 edited, 5 submitted, 6 chosen,
//!          7 answered (value: the button), 8 a key the form has no use for,
//!          11 the name of a table's column was clicked (value: the column),
//!          10 an entry of a menu bar was picked (value: menu << 16 | entry),
//!          9 the button is down on a picture (value: first << 24 | x << 12 | y,
//!          the pixel of the picture; first: it went down just now)

use crate::gfx::Rect;
use crate::symbols;
use crate::ui::{Align, Anchor, Ink, Event, Form, Kind, MAX_AREA};
use alloc::string::String;
use alloc::vec::Vec;

/// The most widgets an app has, the longest text it passes (bytes), the
/// most lines of a list, and the largest place or size (pixels).
pub const MAX_WIDGETS: usize = 256;
pub const MAX_TEXT: usize = 4096;
pub const MAX_ITEMS: usize = 256;
pub const MAX_SIDE: u64 = 4096;
/// The largest picture, each way, and how many an app has.
pub const MAX_PICTURE: usize = 1024;
pub const MAX_PICTURES: usize = 4;
/// The longest line of a list, or text of a widget (characters).
const MAX_LINE: usize = 256;

pub struct AppUi {
    pub form: Form,
    count: usize,
    pictures: usize,
    /// The window gives its pointer to the form (asked at the first event).
    pub started: bool,
}

/// The lines of a text, each and all within the limits.
fn lines(text: &str) -> Vec<String> {
    text.lines().take(MAX_ITEMS).map(short).collect()
}

/// The rows of a table: lines that keep the tabs between their cells.
fn rows(text: &str) -> Vec<String> {
    text.lines().take(MAX_ITEMS).map(|line| line.chars().filter(|c| *c == '\t' || !c.is_control()).take(MAX_LINE).collect()).collect()
}

/// The titles of a menu bar and the entries of each (see the list at the
/// top): 8 menus of 16 entries at most.
fn menus(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let name: String = short(line.trim()).chars().take(40).collect();
        if !line.starts_with([' ', '\t']) {
            if out.len() < 8 {
                out.push((name, Vec::new()));
            }
        } else if let Some((_, entries)) = out.last_mut().filter(|(_, entries)| entries.len() < 16) {
            entries.push(name);
        }
    }
    out
}

/// Text for a text area: lines, without other control characters.
fn long(text: &str) -> String {
    text.chars().filter(|c| *c == '\n' || !c.is_control()).take(MAX_AREA).collect()
}

fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX_LINE).collect()
}

impl AppUi {
    pub fn new() -> AppUi {
        AppUi { form: Form::new(crate::ui::system_theme()), count: 0, pictures: 0, started: false }
    }

    /// One more widget; its number, or `None`: too many, no such kind, or
    /// a place beyond any window.
    pub fn add(&mut self, kind: u32, place: [u64; 4], text: &str, a: u32, b: u32) -> Option<usize> {
        if self.count >= MAX_WIDGETS || place.iter().any(|side| *side > MAX_SIDE) {
            return None;
        }
        let rect = Rect::new(place[0] as usize, place[1] as usize, place[2] as usize, place[3] as usize);
        let name = short(text);
        let choices = lines(text);
        let choices: Vec<&str> = choices.iter().map(|choice| choice.as_str()).collect();
        let id = match kind {
            0 => self.form.add(rect, &name, Kind::Label),
            1 => self.form.add(rect, &name, Kind::Heading),
            20 => self.form.add(rect, &name, Kind::Panel),
            37 => self.form.add(rect, "", Kind::Card),
            23 => self.form.add(rect, &name, Kind::Link),
            26 => self.form.add(rect, "", Kind::Busy),
            24 => self.form.add(rect, &name, Kind::Badge),
            32 => self.form.add(rect, &name, Kind::Avatar),
            34 => self.form.add(rect, &name, Kind::Keys),
            22 => {
                let id = self.form.add(rect, "", Kind::Chart);
                self.form.set_items(id, rows(text));
                id
            }
            21 => self.form.add(rect, "", Kind::Line),
            31 => {
                let id = self.form.add(rect, "", Kind::Crumbs);
                self.form.set_items(id, lines(text));
                id
            }
            30 => {
                let id = self.form.add(rect, "", Kind::Trend);
                self.form.set_items(id, lines(text));
                id
            }
            2 | 3 => self.form.add(rect, &name, Kind::Button { primary: kind == 3 }),
            4 => self.form.add(rect, &name, Kind::Checkbox { on: a != 0 }),
            5 => self.form.add(rect, &name, Kind::Switch { on: a != 0 }),
            29 => self.form.add(rect, &name, Kind::Toggle { on: a != 0 }),
            6 => self.form.add(rect, "", Kind::Slider { value: a.min(b), max: b }),
            7 => self.form.add(rect, "", Kind::Progress { value: a.min(b), max: b }),
            33 => self.form.add(rect, "", Kind::Meter { value: a.min(b), max: b }),
            8 => self.form.add(rect, &name, Kind::Field { cursor: name.chars().count() }),
            9 => self.form.add_list(rect, &choices),
            10 => self.form.add_tabs(rect, &choices),
            25 => {
                let id = self.form.add(rect, "", Kind::Segments { chosen: 0 });
                self.form.set_items(id, choices.iter().map(|choice| String::from(*choice)).collect());
                self.form.set_value(id, a);
                id
            }
            36 => {
                let id = self.form.add(rect, "", Kind::Sidebar { chosen: 0 });
                // A place may have a symbol: its number (its place in
                // `symbols::ALL` + 1) and a tab before the name.
                let places = rows(text);
                let symbol = |place: &str| place.split_once('\t').and_then(|(number, _)| symbols::ALL.get(number.parse::<usize>().ok()?.checked_sub(1)?)).map(|(symbol, _)| *symbol);
                self.form.set_marks(id, places.iter().map(|place| symbol(place)).collect());
                self.form.set_items(id, places.iter().map(|place| short(place.split_once('\t').map_or(place.as_str(), |(_, name)| name))).collect());
                self.form.set_value(id, a);
                id
            }
            11 => self.form.add_select(rect, &choices),
            12 => self.form.add_icon(rect, symbols::ALL.get(a as usize)?.0),
            13 if self.pictures < MAX_PICTURES => {
                self.pictures += 1;
                self.form.add_picture(rect)
            }
            14 => self.form.add(rect, &long(text), Kind::Area { cursor: 0, top: 0 }),
            27 => self.form.add(rect, &long(text), Kind::Paragraph),
            35 => self.form.add(rect, &long(text), Kind::Note),
            18 => {
                // The first line: the columns (8 at most), each "Name:width".
                let (head, body) = text.split_once('\n').unwrap_or((text, ""));
                let columns: Vec<(String, usize)> = head.split('\t').take(8).map(|column| {
                    let (name, width) = column.rsplit_once(':').unwrap_or((column, ""));
                    (short(name).chars().take(40).collect(), width.trim().parse::<usize>().unwrap_or(96).clamp(16, MAX_SIDE as usize))
                }).collect();
                let columns: Vec<(&str, usize)> = columns.iter().map(|(name, width)| (name.as_str(), *width)).collect();
                let id = self.form.add_list(rect, &[]);
                self.form.set_columns(id, &columns);
                self.form.set_items(id, rows(body));
                id
            }
            19 => {
                let colors: Vec<u32> = text.lines().take(16).filter_map(|line| u32::from_str_radix(line.trim(), 16).ok().filter(|color| *color <= 0xFFFFFF)).collect();
                let id = self.form.add_swatches(rect, &colors);
                self.form.set_value(id, a);
                id
            }
            17 => self.form.add(rect, "", Kind::Stepper { value: a.min(b), max: b }),
            28 => self.form.add(rect, "", Kind::Rating { value: a.min(b).min(crate::ui::MAX_STARS), max: b.min(crate::ui::MAX_STARS) }),
            16 => {
                let id = self.form.add(rect, &name, Kind::Radio { on: false, group: b as u8 });
                if a != 0 {
                    self.form.set_value(id, 1);
                }
                id
            }
            15 => {
                let id = self.form.add(rect, "", Kind::Menus { shown: 0 });
                self.form.set_menus(id, menus(text));
                id
            }
            _ => return None,
        };
        self.count += 1;
        Some(id)
    }

    /// Change a widget (see the list at the top); false: nothing like that.
    pub fn set(&mut self, id: usize, what: u32, value: u32) -> bool {
        if what == 4 {
            // Dark or light as the app asks, in the system's accent color.
            self.form.set_theme(crate::settings::theme_of((value != 0, crate::settings::look().1)));
            return true;
        }
        if id >= self.count {
            return false;
        }
        match what {
            0 => self.form.set_value(id, value),
            1 => self.form.set_enabled(id, value != 0),
            2 => self.form.set_visible(id, value != 0),
            3 => match value.checked_sub(1) {
                None => self.form.set_icon(id, None),
                Some(place) => match symbols::ALL.get(place as usize) {
                    Some((symbol, _)) => self.form.set_icon(id, Some(*symbol)),
                    None => return false,
                },
            },
            // A table's sort mark: 0 none, else 1 + 2 * column + (1: from large to small).
            6 => self.form.set_sorted(id, value.checked_sub(1).map(|mark| ((mark / 2) as usize, mark % 2 == 1))),
            8 if matches!(self.form.widget(id).map(|w| w.kind), Some(Kind::Label | Kind::Heading)) => self.form.set_align(id, match value {
                0 => Align::Left,
                1 => Align::Center,
                2 => Align::Right,
                _ => return false,
            }),
            9 if matches!(self.form.widget(id).map(|w| w.kind), Some(Kind::Button { .. })) => self.form.set_danger(id, value != 0),
            10 if matches!(self.form.widget(id).map(|w| w.kind), Some(Kind::Label | Kind::Heading | Kind::Paragraph | Kind::Note)) => self.form.set_ink(id, match value {
                0 => Ink::Text,
                1 => Ink::Muted,
                2 => Ink::Accent,
                3 => Ink::Danger,
                _ => return false,
            }),
            // A field for a password: what is typed shows as stars.
            7 if matches!(self.form.widget(id).map(|w| w.kind), Some(Kind::Field { .. })) => self.form.set_secret(id, value != 0),
            5 => self.form.set_anchor(id, Anchor { right: value & 1 != 0, bottom: value & 2 != 0, wide: value & 4 != 0, tall: value & 8 != 0 }),
            _ => return false,
        }
        true
    }

    /// The pixels of a picture, as the app has them: 4 bytes each (blue,
    /// green, red, unused). False: not a picture, too large, too few bytes.
    pub fn set_picture(&mut self, id: usize, width: usize, height: usize, raw: &[u8]) -> bool {
        if !(1..=MAX_PICTURE).contains(&width) || !(1..=MAX_PICTURE).contains(&height) || raw.len() < width * height * 4 {
            return false;
        }
        let mut pixels: Vec<u32> = Vec::new();
        if pixels.try_reserve_exact(width * height).is_err() {
            return false;
        }
        pixels.extend(raw[..width * height * 4].chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])));
        self.form.set_picture(id, width, height, pixels)
    }

    /// A few words about a widget, for when the pointer rests on it.
    pub fn set_tip(&mut self, id: usize, tip: &str) -> bool {
        self.form.widget(id).is_some() && {
            self.form.set_tip(id, tip);
            true
        }
    }

    /// The hint of a field; false: not a field.
    pub fn set_hint(&mut self, id: usize, hint: &str) -> bool {
        matches!(self.form.widget(id).map(|w| w.kind), Some(Kind::Field { .. })) && {
            self.form.set_hint(id, hint);
            true
        }
    }

    /// Other text for a widget; for a list, tabs or a select: other lines.
    pub fn set_text(&mut self, id: usize, text: &str) -> bool {
        match self.form.widget(id).map(|w| w.kind) {
            Some(Kind::List { .. }) if self.form.widget(id).is_some_and(|w| !w.columns.is_empty()) => self.form.set_items(id, rows(text)),
            Some(Kind::Chart) => self.form.set_items(id, rows(text)),
            Some(Kind::List { .. } | Kind::Tabs { .. } | Kind::Select { .. } | Kind::Segments { .. } | Kind::Sidebar { .. } | Kind::Trend | Kind::Crumbs) => self.form.set_items(id, lines(text)),
            Some(Kind::Area { .. } | Kind::Paragraph) => self.form.set_text(id, &long(text)),
            Some(Kind::Menus { .. }) => self.form.set_menus(id, menus(text)),
            Some(_) => self.form.set_text(id, &short(text)),
            None => return false,
        }
        true
    }

    /// A widget's text; of a list, tabs or a select: the chosen line.
    pub fn text(&self, id: usize) -> String {
        let Some(widget) = self.form.widget(id) else { return String::new() };
        match widget.kind {
            Kind::List { chosen, .. } | Kind::Tabs { chosen } | Kind::Select { chosen } | Kind::Segments { chosen } | Kind::Sidebar { chosen } => widget.items.get(chosen).cloned().unwrap_or_default(),
            _ => widget.text.clone(),
        }
    }

    /// Ask a question (`Form::ask`): `buttons` has a line for each, four at most.
    pub fn ask(&mut self, title: &str, text: &str, buttons: &str) {
        let buttons: Vec<String> = buttons.lines().take(4).map(|button| button.chars().take(24).collect()).collect();
        let buttons: Vec<&str> = buttons.iter().map(|button| button.as_str()).collect();
        let text: Vec<String> = text.lines().take(8).map(short).collect();
        self.form.ask(&short(title), &text.join("\n"), &buttons);
    }

    /// An event as the number an app gets.
    pub fn code(event: Event) -> u64 {
        let pack = |kind: u64, id: usize, value: u64| kind << 48 | (id as u64 & 0xFFFF) << 32 | (value & 0xFFFF_FFFF);
        match event {
            Event::Clicked(id) => pack(1, id, 0),
            Event::Toggled(id, on) => pack(2, id, on as u64),
            Event::Changed(id, value) => pack(3, id, value as u64),
            Event::Edited(id) => pack(4, id, 0),
            Event::Submitted(id) => pack(5, id, 0),
            Event::Chosen(id, line) => pack(6, id, line as u64),
            Event::Answered(button) => pack(7, 0, button as u64),
            Event::Header(id, column) => pack(11, id, column as u64),
            Event::Picked(id, menu, entry) => pack(10, id, (menu as u64 & 0xFF) << 16 | (entry as u64 & 0xFFFF)),
            Event::Pointed(id, x, y, first) => pack(9, id, (first as u64) << 24 | (x as u64 & 0xFFF) << 12 | (y as u64 & 0xFFF)),
        }
    }

    /// The number for a key the form has no use for (Esc).
    pub fn key_code(code: u32) -> u64 {
        8 << 48 | code as u64
    }
}
