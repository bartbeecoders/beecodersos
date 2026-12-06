//! Widgets: the parts a mouse-driven program is built from. A `Form` holds
//! labels, buttons, check boxes, switches, sliders and progress bars, each
//! at a place in the window; it draws them on a `Canvas` and turns what the
//! pointer and the keyboard do into events ("this button was clicked").
//!
//! A form knows nothing of windows or threads: a program gives it the
//! pointer's place in its window (`Key::Pointer`, see `console::pane_pointer`)
//! and its keys, and draws it with `console::pane_draw`. So the self-tests
//! can press its buttons on a picture in memory. `gallery.rs` shows them all.
//!
//! With the mouse: a button is clicked when the left button goes down and
//! up on it (moving off it first calls it off), a slider follows the pointer
//! while the button is held, also beyond its ends. With the keys: Tab goes
//! to the next widget, Space or Enter presses it, the arrows move a slider.

use crate::font::{GLYPH_HEIGHT, GLYPH_WIDTH};
use crate::gfx::{Canvas, Rect};
use crate::input::Key;
use alloc::string::String;
use alloc::vec::Vec;

/// The colors widgets are drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// The window behind the widgets.
    pub surface: u32,
    pub text: u32,
    /// Text that matters less, and widgets that are switched off.
    pub muted: u32,
    /// What is chosen, filled or switched on.
    pub accent: u32,
    pub accent_text: u32,
    /// A button, and one with the pointer on it, and one held down.
    pub control: u32,
    pub control_hover: u32,
    pub control_pressed: u32,
    pub border: u32,
    /// The empty part of a slider, a progress bar, a switch that is off.
    pub track: u32,
}

pub const LIGHT: Theme = Theme {
    surface: 0xF4F6FA,
    text: 0x1B2430,
    muted: 0x7A8698,
    accent: 0x3A6EA5,
    accent_text: 0xFFFFFF,
    control: 0xFFFFFF,
    control_hover: 0xE6EEF8,
    control_pressed: 0xCFDDEE,
    border: 0xB4BFCD,
    track: 0xD3DAE4,
};

pub const DARK: Theme = Theme {
    surface: 0x1B2130,
    text: 0xE8ECF2,
    muted: 0x8490A4,
    accent: 0x5B9BE0,
    accent_text: 0x0E1420,
    control: 0x2A3347,
    control_hover: 0x354059,
    control_pressed: 0x414E6B,
    border: 0x4A5670,
    track: 0x3A445C,
};

/// `part` (0 to 255) of `over` on `under`, for each of red, green and blue.
pub fn mix(under: u32, over: u32, part: u32) -> u32 {
    let part = part.min(255);
    let channel = |shift: u32| {
        let (u, o) = ((under >> shift) & 0xFF, (over >> shift) & 0xFF);
        ((u * (255 - part) + o * part + 127) / 255) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// How much of the pixel (x, y) of a square of `radius` pixels lies inside
/// the quarter circle whose middle is the square's bottom right corner: 0 to
/// 16 (sixteen points in the pixel are tried). This is a rounded corner's
/// top left; the others are its mirror images.
pub fn corner_cover(radius: usize, x: usize, y: usize) -> u32 {
    // In eighths of a pixel, so the points lie at odd numbers.
    let (r, mut inside) = ((radius * 8) as i64, 0);
    for sy in 0..4 {
        for sx in 0..4 {
            let (dx, dy) = (r - (x * 8 + sx * 2 + 1) as i64, r - (y * 8 + sy * 2 + 1) as i64);
            if dx * dx + dy * dy <= r * r {
                inside += 1;
            }
        }
    }
    inside
}

/// A filled rectangle with rounded corners. The pixels on the curve are
/// mixed with `behind`, the color it lies on, so the curve looks smooth.
/// A radius of half the height makes a pill, of half a square a circle.
pub fn round_rect(canvas: &Canvas, rect: Rect, radius: usize, color: u32, behind: u32) {
    let radius = radius.min(rect.width / 2).min(rect.height / 2);
    if radius == 0 {
        canvas.fill_rect(rect, color);
        return;
    }
    canvas.fill_rect(Rect::new(rect.x, rect.y + radius, rect.width, rect.height - 2 * radius), color);
    let mut row = alloc::vec![color; rect.width];
    for y in 0..radius {
        for x in 0..radius {
            let pixel = mix(behind, color, corner_cover(radius, x, y) * 255 / 16);
            row[x] = pixel;
            row[rect.width - 1 - x] = pixel;
        }
        canvas.put_row(rect.x, rect.y + y, &row);
        canvas.put_row(rect.x, rect.y + rect.height - 1 - y, &row);
    }
}

/// A rounded rectangle with a line of one pixel around it.
pub fn round_box(canvas: &Canvas, rect: Rect, radius: usize, fill: u32, border: u32, behind: u32) {
    round_rect(canvas, rect, radius, border, behind);
    if rect.width > 2 && rect.height > 2 {
        round_rect(canvas, Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2), radius.saturating_sub(1), fill, border);
    }
}

/// Where text goes in the room it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
}

/// One line of text in `rect`, in the middle of its height; what does not
/// fit is left out. `scale` 2 draws it twice as large.
pub fn text_in(canvas: &Canvas, rect: Rect, text: &str, fg: u32, bg: u32, align: Align, scale: usize) {
    let (w, h) = (GLYPH_WIDTH * scale, GLYPH_HEIGHT * scale);
    let fits = rect.width / w;
    let count = text.chars().count().min(fits);
    if count == 0 || rect.height < h {
        return;
    }
    let x = match align {
        Align::Left => rect.x,
        Align::Center => rect.x + (rect.width - count * w) / 2,
    };
    let y = rect.y + (rect.height - h) / 2;
    for (i, c) in text.chars().take(count).enumerate() {
        canvas.glyph(x + i * w, y, crate::vga::cp437(c), fg, bg, scale);
    }
}

/// The tick in a check box that is on: 'o' is a pixel of it.
const TICK: [&[u8; 10]; 8] = [
    b"........oo",
    b".......ooo",
    b"......ooo.",
    b"oo...ooo..",
    b"ooo.ooo...",
    b".ooooo....",
    b"..ooo.....",
    b"...o......",
];

/// The side of a check box, and the size of a switch.
const BOX: usize = 18;
const SWITCH: (usize, usize) = (36, 20);
/// The round handle of a slider.
const KNOB: usize = 16;

/// What a widget is. Numbers (`value`, `max`) are whole: a slider from 0
/// to 100 has `max` 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A line of text.
    Label,
    /// A line of text twice as large.
    Heading,
    /// `primary`: the one that matters most, in the accent color.
    Button { primary: bool },
    /// A box with a tick, and its text to the right.
    Checkbox { on: bool },
    /// The same choice as a check box, shown as a switch.
    Switch { on: bool },
    Slider { value: u32, max: u32 },
    /// How far something is: filled up to `value` of `max`.
    Progress { value: u32, max: u32 },
}

pub struct Widget {
    pub rect: Rect,
    pub text: String,
    pub kind: Kind,
    /// Switched off: drawn pale, and the pointer and keys pass it by.
    pub enabled: bool,
}

impl Widget {
    /// Can it be clicked, and get the keys?
    fn active(&self) -> bool {
        self.enabled && !matches!(self.kind, Kind::Label | Kind::Heading | Kind::Progress { .. })
    }
}

/// What the user did. The number is the widget's (what `Form::add` gave).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A button was pressed.
    Clicked(usize),
    /// A check box or switch is now on (true) or off.
    Toggled(usize, bool),
    /// A slider is now at this value.
    Changed(usize, u32),
}

/// The widgets of one window.
pub struct Form {
    pub theme: Theme,
    widgets: Vec<Widget>,
    /// The widget under the pointer, the one the button went down on, and
    /// the one the keys go to.
    hover: Option<usize>,
    pressed: Option<usize>,
    focus: Option<usize>,
    /// Was the button down at the last `pointer`?
    down: bool,
    /// Something looks different since the last `take_dirty`.
    dirty: bool,
}

impl Form {
    pub fn new(theme: Theme) -> Form {
        Form { theme, widgets: Vec::new(), hover: None, pressed: None, focus: None, down: false, dirty: true }
    }

    /// One more widget; returns its number.
    pub fn add(&mut self, rect: Rect, text: &str, kind: Kind) -> usize {
        self.widgets.push(Widget { rect, text: String::from(text), kind, enabled: true });
        self.dirty = true;
        self.widgets.len() - 1
    }

    pub fn widget(&self, id: usize) -> Option<&Widget> {
        self.widgets.get(id)
    }

    /// A slider's or progress bar's value; 1 for a box or switch that is on.
    pub fn value(&self, id: usize) -> u32 {
        match self.widgets.get(id).map(|w| w.kind) {
            Some(Kind::Slider { value, .. } | Kind::Progress { value, .. }) => value,
            Some(Kind::Checkbox { on } | Kind::Switch { on }) => on as u32,
            _ => 0,
        }
    }

    /// Set it (no event follows: the program knows). More than a slider's
    /// `max` becomes `max`; a box or switch is on for anything but 0.
    pub fn set_value(&mut self, id: usize, new: u32) {
        let Some(widget) = self.widgets.get_mut(id) else { return };
        let before = widget.kind;
        match &mut widget.kind {
            Kind::Slider { value, max } | Kind::Progress { value, max } => *value = new.min(*max),
            Kind::Checkbox { on } | Kind::Switch { on } => *on = new != 0,
            _ => {}
        }
        self.dirty |= widget.kind != before;
    }

    pub fn set_text(&mut self, id: usize, text: &str) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| w.text != text) {
            widget.text = String::from(text);
            self.dirty = true;
        }
    }

    pub fn set_enabled(&mut self, id: usize, enabled: bool) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| w.enabled != enabled) {
            widget.enabled = enabled;
            self.dirty = true;
            for state in [&mut self.hover, &mut self.pressed, &mut self.focus] {
                if *state == Some(id) && !enabled {
                    *state = None;
                }
            }
        }
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.dirty |= self.theme != theme;
        self.theme = theme;
    }

    /// The widget the keys go to.
    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// Does the form look different since the last call? Then draw it again.
    pub fn take_dirty(&mut self) -> bool {
        core::mem::take(&mut self.dirty)
    }

    /// The widget that can be clicked at this place.
    fn at(&self, x: usize, y: usize) -> Option<usize> {
        let inside = |r: &Rect| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        self.widgets.iter().rposition(|w| w.active() && inside(&w.rect))
    }

    /// The slider's value with the pointer at `x`: its ends lie half a knob
    /// inside its rectangle; beyond them it is 0 or `max`.
    fn slider_value(rect: &Rect, max: u32, x: usize) -> u32 {
        let room = rect.width.saturating_sub(KNOB).max(1) as u64;
        let along = (x.saturating_sub(rect.x + KNOB / 2) as u64).min(room);
        ((along * max as u64 + room / 2) / room) as u32
    }

    fn slide(&mut self, id: usize, to: u32) -> Option<Event> {
        let Kind::Slider { value, max } = &mut self.widgets[id].kind else { return None };
        let to = to.min(*max);
        if *value == to {
            return None;
        }
        *value = to;
        Some(Event::Changed(id, to))
    }

    /// What pressing a widget does (a click, or Space on the keyboard).
    fn press(&mut self, id: usize) -> Option<Event> {
        match &mut self.widgets[id].kind {
            Kind::Button { .. } => Some(Event::Clicked(id)),
            Kind::Checkbox { on } | Kind::Switch { on } => {
                *on = !*on;
                Some(Event::Toggled(id, *on))
            }
            _ => None,
        }
    }

    /// The pointer is at (x, y) of the window's content, with the left
    /// button down or not. Call it for every `Key::Pointer`.
    pub fn pointer(&mut self, x: usize, y: usize, down: bool) -> Option<Event> {
        let before = (self.hover, self.pressed, self.focus);
        let at = self.at(x, y);
        let mut event = None;
        if down && !self.down {
            self.pressed = at;
            if at.is_some() {
                self.focus = at;
            }
        }
        if down {
            if let Some(id) = self.pressed {
                if let Kind::Slider { max, .. } = self.widgets[id].kind {
                    event = self.slide(id, Self::slider_value(&self.widgets[id].rect, max, x));
                }
            }
        } else if self.down {
            // Let go on the widget it went down on: that is a click.
            if let Some(id) = self.pressed.take().filter(|id| at == Some(*id)) {
                event = self.press(id);
            }
        }
        self.down = down;
        // While a widget is held, no other lights up under the pointer.
        self.hover = at.filter(|id| self.pressed.is_none_or(|p| p == *id));
        self.dirty |= event.is_some() || before != (self.hover, self.pressed, self.focus);
        event
    }

    /// A key: Tab goes to the next widget (after the last, the first),
    /// Space or Enter presses it, the arrows, Home and End move a slider.
    pub fn key(&mut self, key: Key) -> Option<Event> {
        if key == Key::Tab {
            let count = self.widgets.len();
            let from = self.focus.map_or(0, |f| f + 1);
            let next = (0..count).map(|i| (from + i) % count).find(|&i| self.widgets[i].active());
            self.dirty |= next != self.focus;
            self.focus = next;
            return None;
        }
        let id = self.focus.filter(|id| self.widgets[*id].active())?;
        let event = match (key, self.widgets[id].kind) {
            (Key::Enter | Key::Char(' '), _) => self.press(id),
            (Key::Left | Key::Down, Kind::Slider { value, max }) => self.slide(id, value.saturating_sub((max / 20).max(1))),
            (Key::Right | Key::Up, Kind::Slider { value, max }) => self.slide(id, value.saturating_add((max / 20).max(1))),
            (Key::Home, Kind::Slider { .. }) => self.slide(id, 0),
            (Key::End, Kind::Slider { max, .. }) => self.slide(id, max),
            _ => None,
        };
        self.dirty |= event.is_some();
        event
    }

    /// Draw the whole form: the window's background, then every widget.
    pub fn draw(&self, canvas: &Canvas) {
        canvas.fill_rect(canvas.bounds(), self.theme.surface);
        for (id, widget) in self.widgets.iter().enumerate() {
            self.draw_widget(canvas, id, widget);
        }
    }

    fn draw_widget(&self, canvas: &Canvas, id: usize, w: &Widget) {
        let t = &self.theme;
        // Switched off: every color halfway to the background.
        let tone = |color: u32| if w.enabled { color } else { mix(t.surface, color, 110) };
        let (hover, pressed) = (self.hover == Some(id), self.pressed == Some(id) && self.hover == Some(id));
        let r = w.rect;
        let middle = |height: usize| r.y + r.height.saturating_sub(height) / 2;
        if self.focus == Some(id) && w.active() {
            // The keys go here: a line around it.
            round_box(canvas, Rect::new(r.x.saturating_sub(3), r.y.saturating_sub(3), r.width + 6, r.height + 6), 8, t.surface, t.accent, t.surface);
        }
        match w.kind {
            Kind::Label => text_in(canvas, r, &w.text, tone(t.text), t.surface, Align::Left, 1),
            Kind::Heading => text_in(canvas, r, &w.text, tone(t.text), t.surface, Align::Left, 2),
            Kind::Button { primary } => {
                let (rest, text) = if primary { (t.accent, t.accent_text) } else { (t.control, t.text) };
                let lit = |by: u32| if primary { mix(rest, t.accent_text, by) } else if by > 40 { t.control_pressed } else { t.control_hover };
                let fill = tone(if pressed { lit(70) } else if hover { lit(30) } else { rest });
                round_box(canvas, r, 6, fill, tone(if primary { t.accent } else { t.border }), t.surface);
                text_in(canvas, r, &w.text, tone(text), fill, Align::Center, 1);
            }
            Kind::Checkbox { on } => {
                let square = Rect::new(r.x, middle(BOX), BOX, BOX);
                let fill = tone(if on { t.accent } else if hover { t.control_hover } else { t.control });
                round_box(canvas, square, 4, fill, tone(if on { t.accent } else { t.border }), t.surface);
                if on {
                    for (dy, line) in TICK.iter().enumerate() {
                        for (dx, _) in line.iter().enumerate().filter(|(_, pixel)| **pixel == b'o') {
                            canvas.fill_rect(Rect::new(square.x + 4 + dx, square.y + 5 + dy, 1, 1), tone(t.accent_text));
                        }
                    }
                }
                let label = Rect::new(r.x + BOX + 8, r.y, r.width.saturating_sub(BOX + 8), r.height);
                text_in(canvas, label, &w.text, tone(t.text), t.surface, Align::Left, 1);
            }
            Kind::Switch { on } => {
                let pill = Rect::new(r.x, middle(SWITCH.1), SWITCH.0, SWITCH.1);
                let fill = tone(if on { t.accent } else if hover { t.border } else { t.track });
                round_rect(canvas, pill, SWITCH.1 / 2, fill, t.surface);
                let knob = SWITCH.1 - 4;
                let x = if on { pill.x + SWITCH.0 - knob - 2 } else { pill.x + 2 };
                round_rect(canvas, Rect::new(x, pill.y + 2, knob, knob), knob / 2, tone(0xFFFFFF), fill);
                let label = Rect::new(r.x + SWITCH.0 + 8, r.y, r.width.saturating_sub(SWITCH.0 + 8), r.height);
                text_in(canvas, label, &w.text, tone(t.text), t.surface, Align::Left, 1);
            }
            Kind::Slider { value, max } => {
                let room = r.width.saturating_sub(KNOB);
                let along = (room as u64 * value.min(max) as u64 / max.max(1) as u64) as usize;
                let track = Rect::new(r.x + KNOB / 2, middle(4), room, 4);
                round_rect(canvas, track, 2, tone(t.track), t.surface);
                round_rect(canvas, Rect::new(track.x, track.y, along, 4), 2, tone(t.accent), t.surface);
                let knob = Rect::new(r.x + along, middle(KNOB), KNOB, KNOB);
                round_rect(canvas, knob, KNOB / 2, tone(t.accent), t.surface);
                if !pressed {
                    // A dot in the middle, larger with the pointer on it.
                    let dot = if hover { 8 } else { 6 };
                    let inset = (KNOB - dot) / 2;
                    round_rect(canvas, Rect::new(knob.x + inset, knob.y + inset, dot, dot), dot / 2, tone(t.control), tone(t.accent));
                }
            }
            Kind::Progress { value, max } => {
                let bar = Rect::new(r.x, middle(8), r.width, 8);
                round_rect(canvas, bar, 4, tone(t.track), t.surface);
                let filled = (r.width as u64 * value.min(max) as u64 / max.max(1) as u64) as usize;
                if filled > 0 {
                    round_rect(canvas, Rect::new(bar.x, bar.y, filled.max(8).min(r.width), 8), 4, tone(t.accent), tone(t.track));
                }
            }
        }
    }
}
