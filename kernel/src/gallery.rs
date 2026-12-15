//! The widget gallery (`widgets`): a window with every widget of `ui.rs`,
//! to try with the mouse and the keyboard, and an example of a program made
//! with them. `Gallery` is the form and what its events do, without a
//! window, so the self-tests can use it; `run` is the window's thread.

use crate::gfx::Rect;
use crate::input::{self, Key};
use crate::ui::{Anchor, Event, Form, Ink, Kind, Theme, DARK, LIGHT};
use crate::{console, session};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use crate::symbols::{self, Symbol};

/// The parts of the crumbs on the first page.
const WAY: [&str; 4] = ["Hive", "Comb", "Cell", "Honey"];

pub struct Gallery {
    pub form: Form,
    pub clicks: u32,
    pub count: usize,
    pub click: usize,
    pub about: usize,
    pub levels: usize,
    pub busy: usize,
    pub trend: usize,
    pub crumbs: usize,
    pub stars: usize,
    pub favorite: usize,
    pub secret: usize,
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
    pages: [Vec<usize>; 4],
    pub menus: usize,
    pub picked: usize,
    pub sizes: [usize; 3],
    pub picture: usize,
    pub jars: usize,
    pub jars_text: usize,
    pub shelf: usize,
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
        let tabs = form.add_tabs(Rect::new(24, 52, 592, 30), &["Controls", "Text and lists", "Icons", "More"]);
        let help = form.add(Rect::new(24, 368, 592, 20), "Click and drag, or use Tab, Space and the arrow keys. Esc leaves.", Kind::Label);
        // What matters less is paler.
        form.set_ink(help, Ink::Muted);
        let mut pages = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];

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
        let about = form.add(Rect::new(164, 284, 136, 32), "About the gallery", Kind::Link);
        form.set_tip(about, "A link: words to click");
        let levels = form.add(Rect::new(344, 284, 272, 32), "", Kind::Segments { chosen: 0 });
        form.set_items(levels, ["Low", "Half", "Full"].iter().map(|name| String::from(*name)).collect());
        form.set_value(levels, 1);
        form.set_tip(levels, "Segments: the level, in three steps");
        let busy = form.add(Rect::new(448, 194, 24, 24), "", Kind::Busy);
        let waiting = form.add(Rect::new(484, 194, 132, 24), "Busy as a bee", Kind::Label);
        // The way to where one is: a click on a part goes back to it.
        let crumbs = form.add(Rect::new(24, 332, 400, 20), "", Kind::Crumbs);
        form.set_items(crumbs, WAY.iter().map(|part| String::from(*part)).collect());
        form.set_tip(crumbs, "Crumbs: a click goes back");
        // Three of the hive, each a disc with their letters.
        let bees = ["Maya Bee", "Willy", "Flip Hopper"].iter().enumerate().map(|(place, name)| {
            let bee = form.add(Rect::new(448 + place * 40, 326, 32, 32), name, Kind::Avatar);
            form.set_tip(bee, name);
            bee
        }).collect::<Vec<_>>();
        // The keys of the gallery, as caps.
        let caps = form.add(Rect::new(264, 328, 168, 28), "Tab Space Esc", Kind::Keys);
        form.set_tip(caps, "Keys: the next widget, press it, leave");
        // How the level went: a line that grows with every change of the slider.
        let trend = form.add(Rect::new(448, 230, 168, 40), "", Kind::Trend);
        form.set_items(trend, alloc::vec![String::from("50")]);
        let accent = form.add_select(Rect::new(448, 92, 168, 32), &ACCENTS.map(|(name, ..)| name));
        pages[0].extend([click, reset, count, enable, dark, level, slider, percent, shown, progress, off, about, levels, busy, waiting, trend, crumbs, accent]);
        pages[0].extend(bees);
        pages[0].push(caps);

        // The second: a line typed in the field goes into the list.
        let hint = form.add(Rect::new(24, 100, 280, 20), "Type a line and press Enter:", Kind::Label);
        let field = form.add(Rect::new(24, 128, 280, 32), "", Kind::Field { cursor: 0 });
        form.set_hint(field, "A line for the list");
        let list = form.add_list(Rect::new(336, 100, 280, 150), &PARTS);
        let chosen = form.add(Rect::new(336, 260, 280, 20), "Chosen: Buttons", Kind::Label);
        let area = form.add(Rect::new(24, 176, 280, 112), AREA_TEXT, Kind::Area { cursor: 0, top: 0 });
        // Under it a note: something to know.
        let note = form.add(Rect::new(24, 300, 280, 52), "A note: what is typed here stays in the gallery.", Kind::Note);
        pages[1].push(note);
        let hidden = form.add(Rect::new(336, 292, 280, 20), "A password shows as stars:", Kind::Label);
        let secret = form.add(Rect::new(336, 318, 280, 32), "", Kind::Field { cursor: 0 });
        form.set_secret(secret, true);
        pages[1].extend([hint, field, area, list, chosen, hidden, secret]);

        let mut favorite = 0;
        // The third: every symbol with its name, eight in a row (three rows), and buttons with one.
        for (i, (symbol, name)) in symbols::ALL.iter().enumerate() {
            let (x, y) = (24 + i % 8 * 74, 94 + i / 8 * 55);
            pages[2].push(form.add_icon(Rect::new(x, y, 72, 40), *symbol));
            let width = name.len() * 8;
            pages[2].push(form.add(Rect::new(x + (72 - width) / 2, y + 38, width, 18), name, Kind::Label));
        }
        for (x, width, name, symbol, primary) in [(24, 96, "Add", Symbol::Plus, true), (132, 112, "Delete", Symbol::Trash, false), (256, 112, "Search", Symbol::Search, false), (380, 40, "", Symbol::Star, false)] {
            // The star alone is a toggle: a click and it stays down, a favorite.
            let button = form.add(Rect::new(x, 268, width, 32), name, if name.is_empty() { Kind::Toggle { on: false } } else { Kind::Button { primary } });
            if name.is_empty() {
                form.set_tip(button, "A toggle: it stays down");
                favorite = button;
            }
            form.set_icon(button, Some(symbol));
            // What takes something away warns: red.
            form.set_danger(button, name == "Delete");
            pages[2].push(button);
        }
        // Stars to light: a rating.
        let stars = form.add(Rect::new(448, 268, 110, 32), "", Kind::Rating { value: 3, max: 5 });
        form.set_tip(stars, "A rating: click a star");
        pages[2].push(stars);
        // Under them a paragraph: words that go on in the next row by themselves.
        pages[2].push(form.add(Rect::new(24, 316, 592, 36), "A button can have a symbol before its name, or be a symbol alone. This paragraph goes on in the next row by itself.", Kind::Paragraph));

        // The fourth: a menu bar, radio buttons, and a picture they change.
        let menus = form.add_menus(Rect::new(24, 92, 592, 30), &[("Hive", &["Open", "Close", "-", "Count the bees"]), ("Honey", &["Taste", "Sell"]), ("Help", &["About"])]);
        let picked = form.add(Rect::new(24, 132, 280, 20), "Pick something from a menu", Kind::Label);
        // A panel around what belongs to the comb (before its widgets: it is drawn first).
        let panel = form.add(Rect::new(12, 160, 304, 168), "The comb", Kind::Panel);
        pages[3].push(panel);
        let cells = form.add(Rect::new(24, 178, 280, 20), "Its cells:", Kind::Label);
        let sizes = [("Small", 24), ("Medium", 124), ("Large", 224)].map(|(name, x)| form.add(Rect::new(x, 200, 96, 24), name, Kind::Radio { on: name == "Medium", group: 0 }));
        let picture = form.add_picture(Rect::new(336, 132, 280, 210));
        pages[3].extend([menus, picked, cells, picture]);
        pages[3].extend(sizes);
        let jars_name = form.add(Rect::new(24, 252, 120, 32), "Jars to fill:", Kind::Label);
        let jars = form.add(Rect::new(144, 252, 112, 32), "", Kind::Stepper { value: 3, max: 12 });
        let jars_text = form.add(Rect::new(24, 296, 280, 20), "", Kind::Label);
        form.set_tip(jars, "Click - or +, or use the arrow keys");
        // How full the shelf is: it holds twelve jars.
        let shelf = form.add(Rect::new(24, 338, 232, 16), "", Kind::Meter { value: 3, max: 12 });
        form.set_tip(shelf, "A meter: the shelf holds twelve jars");
        pages[3].extend([jars_name, jars, jars_text, shelf]);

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
        let mut gallery = Gallery { form, clicks: 0, count, click, about, levels, busy, trend, crumbs, stars, favorite, secret, reset, enable, dark, slider, percent, progress, field, area, list, chosen, tabs, accent, pages, menus, picked, sizes, picture, jars, jars_text, shelf };
        gallery.show_comb();
        gallery.show_jars();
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

    /// The picture: a honeycomb with cells as large as the radio buttons say.
    fn show_comb(&mut self) {
        let size = self.sizes.iter().position(|id| self.form.value(*id) != 0).unwrap_or(1);
        let (width, height) = (140, 105);
        self.form.set_picture(self.picture, width, height, comb(width, height, [6, 10, 16][size]));
    }

    /// What the jars of the stepper take: 450 g of honey each.
    fn show_jars(&mut self) {
        let jars = self.form.value(self.jars);
        let text = match jars {
            0 => String::from("No honey needed"),
            _ => format!("That takes {}.{:02} kg of honey", jars * 45 / 100, jars * 45 % 100),
        };
        self.form.set_text(self.jars_text, &text);
        self.form.set_value(self.shelf, jars);
    }

    /// The light or the dark theme, with the accent color chosen.
    fn show_theme(&mut self) {
        let (dark, (_, light_accent, dark_accent)) = (self.form.value(self.dark) != 0, ACCENTS[self.form.value(self.accent) as usize % ACCENTS.len()]);
        let theme = if dark { Theme { accent: dark_accent, ..DARK } } else { Theme { accent: light_accent, ..LIGHT } };
        self.form.set_theme(theme);
    }

    fn show_level(&mut self, level: u32) {
        // The trend remembers the last 24 levels.
        let mut levels = self.form.widget(self.trend).map(|w| w.items.clone()).unwrap_or_default();
        levels.push(format!("{level}"));
        let from = levels.len().saturating_sub(24);
        self.form.set_items(self.trend, levels.split_off(from));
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
            Event::Chosen(id, step) if id == self.levels => self.show_level([10, 50, 100][step.min(2)]),
            Event::Chosen(id, part) if id == self.crumbs => {
                self.form.set_items(self.crumbs, WAY.iter().take(part + 1).map(|part| String::from(*part)).collect());
                self.form.notice(&format!("Back to: {}", WAY.get(part).copied().unwrap_or("")));
            }
            Event::Clicked(id) if id == self.about => self.form.notice("Every pixel here is drawn by the kernel"),
            // Reset asks first; the last button of the question is "Reset".
            Event::Clicked(id) if id == self.reset => {
                self.form.ask("Reset the gallery?", "The counter, the slider, the colors and\nthe list go back to how they were.", &["Cancel", "Reset"]);
            }
            Event::Answered(1) => {
                self.clicks = 0;
                self.show_clicks();
                self.show_level(50);
                self.form.set_items(self.trend, alloc::vec![String::from("50")]);
                self.form.set_value(self.levels, 1);
                self.form.set_items(self.crumbs, WAY.iter().map(|part| String::from(*part)).collect());
                self.form.set_items(self.list, PARTS.iter().map(|part| String::from(*part)).collect());
                self.form.set_text(self.field, "");
                self.form.set_text(self.secret, "");
                self.form.set_value(self.stars, 3);
                self.form.set_value(self.favorite, 0);
                self.form.set_text(self.area, AREA_TEXT);
                self.form.set_text(self.picked, "Pick something from a menu");
                self.form.set_value(self.sizes[1], 1);
                self.show_comb();
                self.form.set_value(self.jars, 3);
                self.show_jars();
                self.form.notice("The gallery is as it was");
                self.show_chosen();
                self.form.set_value(self.accent, 0);
                self.form.set_value(self.dark, 0);
                self.show_theme();
            }
            Event::Toggled(id, true) if self.sizes.contains(&id) => self.show_comb(),
            Event::Changed(id, _) if id == self.jars => self.show_jars(),
            Event::Picked(id, menu, entry) if id == self.menus => {
                let name = self.form.widget(id).and_then(|w| Some(format!("{} > {}", w.items.get(menu)?, w.menus.get(menu)?.get(entry)?))).unwrap_or_default();
                self.form.set_text(self.picked, &format!("Picked: {name}"));
            }
            Event::Chosen(id, _) if id == self.accent => self.show_theme(),
            Event::Chosen(id, _) if id == self.list => self.show_chosen(),
            // A double click on a line, or Enter: the line is wanted.
            Event::Clicked(id) if id == self.list => {
                let line = self.form.value(self.list) as usize;
                if let Some(name) = self.form.widget(self.list).and_then(|w| w.items.get(line)).cloned() {
                    self.form.notice(&format!("Opened: {name}"));
                }
            }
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

/// A honeycomb of `width` x `height` pixels: six-sided cells `cell` pixels
/// from their middle to a side, honey with darker walls between them.
pub fn comb(width: usize, height: usize, cell: usize) -> Vec<u32> {
    let cell = cell.max(2) as i64;
    // The middles lie in rows 3/2 of a cell apart (twice 7/8 of it along a
    // row), every other row half a step along.
    let (step_x, step_y) = (cell * 7 / 4, cell * 3 / 2);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height as i64 {
        for x in 0..width as i64 {
            // The nearest middle, and the next nearest: on a wall both are as far.
            let row = y / step_y;
            let mut near = [i64::MAX; 2];
            for r in row - 1..=row + 1 {
                let shift = if r.rem_euclid(2) == 1 { step_x / 2 } else { 0 };
                let column = (x - shift) / step_x;
                for c in column - 1..=column + 1 {
                    let (dx, dy) = (x - (c * step_x + shift), y - r * step_y);
                    let far = dx * dx + dy * dy;
                    if far < near[0] {
                        near = [far, near[0]];
                    } else if far < near[1] {
                        near[1] = far;
                    }
                }
            }
            // The roots differ by less than a pixel or two: a wall.
            let wall = near[1] - near[0] < 3 * cell;
            pixels.push(if wall { 0xB87A00 } else { 0xF5B301 });
        }
    }
    pixels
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
