//! The widget gallery (`widgets`): a window with every widget of `ui.rs`,
//! to try with the mouse and the keyboard, and an example of a program made
//! with them. `Gallery` is the form and what its events do, without a
//! window, so the self-tests can use it; `run` is the window's thread.

use crate::gfx::Rect;
use crate::input::{self, Key};
use crate::ui::{Event, Form, Kind, DARK, LIGHT};
use crate::{console, session};
use alloc::format;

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
}

impl Gallery {
    pub fn new() -> Gallery {
        let mut form = Form::new(LIGHT);
        form.add(Rect::new(24, 16, 400, 32), "Widgets", Kind::Heading);
        form.add(Rect::new(24, 54, 592, 20), "Click and drag, or use Tab, Space and the arrow keys.", Kind::Label);
        let click = form.add(Rect::new(24, 92, 120, 32), "Click me", Kind::Button { primary: true });
        let reset = form.add(Rect::new(156, 92, 96, 32), "Reset", Kind::Button { primary: false });
        let count = form.add(Rect::new(272, 92, 320, 32), "Clicked 0 times", Kind::Label);
        let enable = form.add(Rect::new(24, 146, 200, 24), "Slider enabled", Kind::Checkbox { on: true });
        let dark = form.add(Rect::new(272, 146, 200, 24), "Dark theme", Kind::Switch { on: false });
        form.add(Rect::new(24, 194, 64, 24), "Level", Kind::Label);
        let slider = form.add(Rect::new(96, 194, 360, 24), "", Kind::Slider { value: 50, max: 100 });
        let percent = form.add(Rect::new(472, 194, 80, 24), "50%", Kind::Label);
        form.add(Rect::new(24, 234, 64, 24), "Shown", Kind::Label);
        let progress = form.add(Rect::new(104, 234, 344, 24), "", Kind::Progress { value: 50, max: 100 });
        let off = form.add(Rect::new(24, 284, 120, 32), "Disabled", Kind::Button { primary: false });
        form.set_enabled(off, false);
        form.add(Rect::new(24, 340, 592, 20), "q or Esc leaves", Kind::Label);
        Gallery { form, clicks: 0, count, click, reset, enable, dark, slider, percent, progress }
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
            }
            Event::Toggled(id, on) if id == self.enable => self.form.set_enabled(self.slider, on),
            Event::Toggled(id, on) if id == self.dark => self.form.set_theme(if on { DARK } else { LIGHT }),
            Event::Changed(id, level) if id == self.slider => self.show_level(level),
            _ => {}
        }
    }
}

/// The thread of the gallery's window: until `q`, Esc or its close box.
pub fn run(window: usize) {
    console::pane_pointer(window);
    let mut gallery = Gallery::new();
    loop {
        if gallery.form.take_dirty() && !console::pane_draw(window, |canvas| gallery.form.draw(canvas)) {
            return;
        }
        let event = match input::read_key() {
            Key::Char('q') | Key::Ctrl('q') | Key::Escape => return,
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
