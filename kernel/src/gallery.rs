//! The widget gallery (`widgets`): a window with every widget of `ui.rs`,
//! to try with the mouse and the keyboard, and an example of a program made
//! with them. `Gallery` is the form and what its events do, without a
//! window, so the self-tests can use it; `run` is the window's thread.

use crate::gfx::Rect;
use crate::input::{self, Key};
use crate::ui::{Anchor, Event, Form, Kind, Theme, DARK, LIGHT};
use crate::{console, session};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use crate::symbols::{self, Symbol};

pub struct Gallery {
    pub form: Form,
    pub clicks: u32,
    pub count: usize,
    pub click: usize,
    pub reset: usize,
    pub enable: usize,
    pub dark: usize,
    pub slider: usize,
    pub percent: usize,
    pub progress: usize,
    pub field: usize,
    pub area: usize,
    pub list: usize,
    pub chosen: usize,
    pub tabs: usize,
    pub accent: usize,
    /// The widgets of each tab's page.
    pages: [Vec<usize>; 3],
}

/// What the list shows at first: the widgets there are.
pub const PARTS: [&str; 8] = ["Buttons", "Check boxes", "Switches", "Sliders", "Progress bars", "Text fields", "Lists", "Tabs"];
/// The colors to choose from for what is chosen or switched on: its name,
/// and the color in the light and in the dark theme.
pub const ACCENTS: [(&str, u32, u32); 4] = [("Blue accent", LIGHT.accent, DARK.accent), ("Green accent", 0x2E8B57, 0x5CC98A), ("Honey accent", 0xB87A00, 0xF2C14E), ("Rose accent", 0xC2456B, 0xF08BA8)];
/// What the text area holds at first.
pub const AREA_TEXT: &str = "A text area holds many lines.\nA long line goes on in the next row, and Enter starts a new one.";
/// The list takes no more lines than this.
const MAX_LINES: usize = 50;

impl Gallery {
    pub fn new() -> Gallery {
        let mut form = Form::new(LIGHT);
        form.add(Rect::new(24, 12, 400, 32), "Widgets", Kind::Heading);
        let tabs = form.add_tabs(Rect::new(24, 52, 592, 30), &["Controls", "Text and lists", "Icons"]);
        let help = form.add(Rect::new(24, 368, 592, 20), "Click and drag, or use Tab, Space and the arrow keys. Esc leaves.", Kind::Label);
        let mut pages = [Vec::new(), Vec::new(), Vec::new()];

        // The first page: what is clicked, switched and dragged.
        let click = form.add(Rect::new(24, 92, 120, 32), "Click me", Kind::Button { primary: true });
        let reset = form.add(Rect::new(156, 92, 96, 32), "Reset", Kind::Button { primary: false });
        let count = form.add(Rect::new(272, 92, 136, 32), "Clicked 0 times", Kind::Label);
        let enable = form.add(Rect::new(24, 146, 200, 24), "Slider enabled", Kind::Checkbox { on: true });
        let dark = form.add(Rect::new(272, 146, 136, 24), "Dark theme", Kind::Switch { on: false });
        let level = form.add(Rect::new(24, 194, 64, 24), "Level", Kind::Label);
        let slider = form.add(Rect::new(96, 194, 288, 24), "", Kind::Slider { value: 50, max: 100 });
        let percent = form.add(Rect::new(392, 194, 32, 24), "50%", Kind::Label);
        let shown = form.add(Rect::new(24, 234, 64, 24), "Shown", Kind::Label);
        let progress = form.add(Rect::new(104, 234, 272, 24), "", Kind::Progress { value: 50, max: 100 });
        let off = form.add(Rect::new(24, 284, 120, 32), "Disabled", Kind::Button { primary: false });
        form.set_enabled(off, false);
        let accent = form.add_select(Rect::new(448, 92, 168, 32), &ACCENTS.map(|(name, ..)| name));
        pages[0].extend([click, reset, count, enable, dark, level, slider, percent, shown, progress, off, accent]);

        // The second: a line typed in the field goes into the list.
        let hint = form.add(Rect::new(24, 100, 280, 20), "Type a line and press Enter:", Kind::Label);
        let field = form.add(Rect::new(24, 128, 280, 32), "", Kind::Field { cursor: 0 });
        let list = form.add_list(Rect::new(336, 100, 280, 150), &PARTS);
        let chosen = form.add(Rect::new(336, 260, 280, 20), "Chosen: Buttons", Kind::Label);
        let area = form.add(Rect::new(24, 176, 280, 176), AREA_TEXT, Kind::Area { cursor: 0, top: 0 });
        pages[1].extend([hint, field, area, list, chosen]);

        // The third: every symbol with its name, seven in a row, and buttons with one.
        for (i, (symbol, name)) in symbols::ALL.iter().enumerate() {
            let (x, y) = (24 + i % 7 * 84, 100 + i / 7 * 76);
            pages[2].push(form.add_icon(Rect::new(x, y, 84, 40), *symbol));
            let width = name.len() * 8;
            pages[2].push(form.add(Rect::new(x + (84 - width) / 2, y + 44, width, 20), name, Kind::Label));
        }
        for (x, width, name, symbol, primary) in [(24, 96, "Add", Symbol::Plus, true), (132, 112, "Delete", Symbol::Trash, false), (256, 112, "Search", Symbol::Search, false), (380, 40, "", Symbol::Star, false)] {
            let button = form.add(Rect::new(x, 268, width, 32), name, Kind::Button { primary });
            form.set_icon(button, Some(symbol));
            pages[2].push(button);
        }

        for (id, tip) in [(click, "Counts how often you click"), (reset, "Everything as it was at the start"), (dark, "Light on dark, or dark on light"), (accent, "The color of what is chosen"), (slider, "Drag, or use the arrow keys")] {
            form.set_tip(id, tip);
        }
        if let Some(star) = pages[2].last() {
            form.set_tip(*star, "A button with only a symbol");
        }
        // In a larger window: the tabs' line and the list reach to the right
        // edge, the help stays at the bottom.
        let (wide, tall) = (Anchor { wide: true, ..Anchor::default() }, Anchor { wide: true, tall: true, ..Anchor::default() });
        form.set_anchor(tabs, wide);
        form.set_anchor(accent, Anchor { right: true, ..Anchor::default() });
        form.set_anchor(list, tall);
        form.set_anchor(area, Anchor { tall: true, ..Anchor::default() });
        form.set_anchor(chosen, Anchor { bottom: true, ..Anchor::default() });
        form.set_anchor(help, Anchor { bottom: true, ..Anchor::default() });
        let mut gallery = Gallery { form, clicks: 0, count, click, reset, enable, dark, slider, percent, progress, field, area, list, chosen, tabs, accent, pages };
        gallery.show_page(0);
        gallery
    }

    /// Show the widgets of one page and hide the others'.
    fn show_page(&mut self, page: usize) {
        for (i, widgets) in self.pages.iter().enumerate() {
            for id in widgets {
                self.form.set_visible(*id, i == page);
            }
        }
    }

    /// The light or the dark theme, with the accent color chosen.
    fn show_theme(&mut self) {
        let (dark, (_, light_accent, dark_accent)) = (self.form.value(self.dark) != 0, ACCENTS[self.form.value(self.accent) as usize % ACCENTS.len()]);
        let theme = if dark { Theme { accent: dark_accent, ..DARK } } else { Theme { accent: light_accent, ..LIGHT } };
        self.form.set_theme(theme);
    }

    fn show_level(&mut self, level: u32) {
        self.form.set_value(self.slider, level);
        self.form.set_value(self.progress, level);
        self.form.set_text(self.percent, &format!("{level}%"));
    }

    fn show_clicks(&mut self) {
        let times = if self.clicks == 1 { "time" } else { "times" };
        self.form.set_text(self.count, &format!("Clicked {} {times}", self.clicks));
    }

    fn show_chosen(&mut self) {
        let line = self.form.value(self.list) as usize;
        let name = self.form.widget(self.list).and_then(|w| w.items.get(line)).cloned().unwrap_or_default();
        self.form.set_text(self.chosen, &format!("Chosen: {name}"));
    }

    /// What an event of the form changes.
    pub fn event(&mut self, event: Event) {
        match event {
            Event::Clicked(id) if id == self.click => {
                self.clicks += 1;
                self.show_clicks();
            }
            // Reset asks first; the last button of the question is "Reset".
            Event::Clicked(id) if id == self.reset => {
                self.form.ask("Reset the gallery?", "The counter, the slider, the colors and\nthe list go back to how they were.", &["Cancel", "Reset"]);
            }
            Event::Answered(1) => {
                self.clicks = 0;
                self.show_clicks();
                self.show_level(50);
                self.form.set_items(self.list, PARTS.iter().map(|part| String::from(*part)).collect());
                self.form.set_text(self.field, "");
                self.form.set_text(self.area, AREA_TEXT);
                self.show_chosen();
                self.form.set_value(self.accent, 0);
                self.form.set_value(self.dark, 0);
                self.show_theme();
            }
            Event::Chosen(id, _) if id == self.accent => self.show_theme(),
            Event::Chosen(id, _) if id == self.list => self.show_chosen(),
            Event::Chosen(id, page) if id == self.tabs => self.show_page(page),
            Event::Submitted(id) if id == self.field => {
                // The line typed becomes the list's last line, and the chosen one.
                let mut lines = self.form.widget(self.list).map(|w| w.items.clone()).unwrap_or_default();
                let line = self.form.widget(self.field).map(|w| String::from(w.text.trim())).unwrap_or_default();
                if !line.is_empty() && lines.len() < MAX_LINES {
                    lines.push(line);
                    let last = lines.len() - 1;
                    self.form.set_items(self.list, lines);
                    self.form.set_value(self.list, last as u32);
                    self.form.set_text(self.field, "");
                    self.show_chosen();
                }
            }
            Event::Toggled(id, on) if id == self.enable => self.form.set_enabled(self.slider, on),
            Event::Toggled(id, _) if id == self.dark => self.show_theme(),
            Event::Changed(id, level) if id == self.slider => self.show_level(level),
            _ => {}
        }
    }
}

/// The thread of the gallery's window: until Esc (or `q` outside the text field) or its close box.
pub fn run(window: usize) {
    console::pane_pointer(window);
    let mut gallery = Gallery::new();
    loop {
        // A tip shows when the pointer has rested: the form says when to look again.
        let tip_due = gallery.form.tick(crate::time::uptime_ms());
        if gallery.form.take_dirty() && !console::pane_draw(window, |canvas| gallery.form.draw(canvas)) {
            return;
        }
        if let Some(due) = tip_due.filter(|_| !input::pending()) {
            crate::thread::pause(|| input::pending() || crate::time::uptime_ms() >= due);
            if !input::pending() {
                continue;
            }
        }
        let event = match input::read_key() {
            Key::Ctrl('q') => return,
            // Esc closes a menu or a question first.
            Key::Escape if !gallery.form.popup() => return,
            Key::Char('q') if !gallery.form.typing() && !gallery.form.popup() => return,
            Key::Ctrl('d') if session::current().is_none_or(session::is_closed) => return,
            Key::Pointer(x, y, down) => gallery.form.pointer(x as usize, y as usize, down),
            Key::Resized => {
                // The window's picture is new: draw it all again.
                if !console::pane_draw(window, |canvas| gallery.form.draw(canvas)) {
                    return;
                }
                None
            }
            key => gallery.form.key(key),
        };
        if let Some(event) = event {
            gallery.event(event);
        }
    }
}
