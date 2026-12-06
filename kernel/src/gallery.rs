//! The widget gallery (`widgets`): a window with every widget of `ui.rs`,
//! to try with the mouse and the keyboard, and an example of a program made
//! with them. `Gallery` is the form and what its events do, without a
//! window, so the self-tests can use it; `run` is the window's thread.

use crate::gfx::Rect;
use crate::input::{self, Key};
use crate::ui::{Event, Form, Kind, DARK, LIGHT};
use crate::{console, session};
use alloc::format;
use alloc::string::String;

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
    pub list: usize,
    pub chosen: usize,
}

/// What the list shows at first: the widgets there are.
pub const PARTS: [&str; 8] = ["Buttons", "Check boxes", "Switches", "Sliders", "Progress bars", "Text fields", "Lists", "Labels"];
/// The list takes no more lines than this.
const MAX_LINES: usize = 50;

impl Gallery {
    pub fn new() -> Gallery {
        let mut form = Form::new(LIGHT);
        form.add(Rect::new(24, 16, 400, 32), "Widgets", Kind::Heading);
        form.add(Rect::new(24, 54, 592, 20), "Click and drag, or use Tab, Space and the arrow keys.", Kind::Label);
        let click = form.add(Rect::new(24, 92, 120, 32), "Click me", Kind::Button { primary: true });
        let reset = form.add(Rect::new(156, 92, 96, 32), "Reset", Kind::Button { primary: false });
        let count = form.add(Rect::new(272, 92, 136, 32), "Clicked 0 times", Kind::Label);
        let enable = form.add(Rect::new(24, 146, 200, 24), "Slider enabled", Kind::Checkbox { on: true });
        let dark = form.add(Rect::new(272, 146, 136, 24), "Dark theme", Kind::Switch { on: false });
        form.add(Rect::new(24, 194, 64, 24), "Level", Kind::Label);
        let slider = form.add(Rect::new(96, 194, 288, 24), "", Kind::Slider { value: 50, max: 100 });
        let percent = form.add(Rect::new(392, 194, 32, 24), "50%", Kind::Label);
        form.add(Rect::new(24, 234, 64, 24), "Shown", Kind::Label);
        let progress = form.add(Rect::new(104, 234, 272, 24), "", Kind::Progress { value: 50, max: 100 });
        let off = form.add(Rect::new(24, 284, 120, 32), "Disabled", Kind::Button { primary: false });
        form.set_enabled(off, false);
        form.add(Rect::new(24, 340, 380, 20), "Esc leaves. Type a line and press Enter:", Kind::Label);
        // The right side: a line typed in the field goes into the list.
        let field = form.add(Rect::new(432, 334, 184, 32), "", Kind::Field { cursor: 0 });
        let list = form.add_list(Rect::new(432, 92, 184, 150), &PARTS);
        let chosen = form.add(Rect::new(432, 252, 184, 20), "Chosen: Buttons", Kind::Label);
        Gallery { form, clicks: 0, count, click, reset, enable, dark, slider, percent, progress, field, list, chosen }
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
            Event::Clicked(id) if id == self.reset => {
                self.clicks = 0;
                self.show_clicks();
                self.show_level(50);
                self.form.set_items(self.list, PARTS.iter().map(|part| String::from(*part)).collect());
                self.form.set_text(self.field, "");
                self.show_chosen();
            }
            Event::Chosen(id, _) if id == self.list => self.show_chosen(),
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
            Event::Toggled(id, on) if id == self.dark => self.form.set_theme(if on { DARK } else { LIGHT }),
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
        if gallery.form.take_dirty() && !console::pane_draw(window, |canvas| gallery.form.draw(canvas)) {
            return;
        }
        let event = match input::read_key() {
            Key::Ctrl('q') | Key::Escape => return,
            Key::Char('q') if !gallery.form.typing() => return,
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
