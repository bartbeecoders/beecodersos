//! The control panel (`settings`): a window about this machine and how it
//! looks, made of the widgets of `ui.rs`, and the place where new widgets
//! are tried in a real program: a sidebar with its places at the left, the
//! open place's page at the right. `Settings` is the form and what its
//! events do, without a window, so the self-tests can use it; `run` is
//! the window's thread.

use crate::gfx::Rect;
use crate::symbols::Symbol;
use crate::input::{self, Key};
use crate::ui::{Align, Anchor, Event, Form, Ink, Kind, Theme, DARK, LIGHT};
use crate::{allocator, console, session, time};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// The symbols of the places in the sidebar.
pub const SYMBOLS: [Symbol; 4] = [Symbol::Chip, Symbol::Memory, Symbol::Contrast, Symbol::Info];

/// The places in the sidebar, in order.
pub const PLACES: [&str; 4] = ["System", "Memory", "Appearance", "About"];
/// The accent colors to choose from: in the light and in the dark theme.
pub const ACCENTS: [(u32, u32); 5] = [(LIGHT.accent, DARK.accent), (0x2E8B57, 0x5CC98A), (0xB87A00, 0xF2C14E), (0xC2456B, 0xF08BA8), (0x6B56C9, 0xA796F0)];

/// What the pages show about the machine, read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub version: String,
    pub processor: String,
    pub processors: (usize, usize),
    pub uptime_ms: u64,
    /// Bytes of kernel memory: in use, and all.
    pub heap: (u64, u64),
    /// The swap area, if one is on: bytes in use, all, and what it is on.
    pub swap: Option<(u64, u64, String)>,
}

impl Facts {
    pub fn now() -> Facts {
        Facts {
            version: format!("{} b{}", crate::OS_VERSION, crate::OS_BUILD),
            processor: crate::cpu::name(),
            processors: (crate::smp::running(), crate::cpu::processors().len().max(1)),
            uptime_ms: time::uptime_ms(),
            heap: (allocator::used() as u64, allocator::heap_size() as u64),
            swap: crate::swap::status().map(|s| (s.taken, s.size, s.name)),
        }
    }
}

/// Where the cards are, how wide, and how high a row on one is.
const CARD_X: usize = 200;
const CARD_WIDTH: usize = 416;
const ROW: usize = 44;

/// A processor's name without what every name has: "Intel(R) Core(TM)
/// i5-4590S CPU @ 3.00GHz" is "Intel Core i5-4590S".
pub fn short_processor(name: &str) -> String {
    let name = name.split(" @ ").next().unwrap_or("").replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let words: Vec<&str> = name.split_whitespace().filter(|word| !matches!(*word, "CPU" | "Processor")).collect();
    words.join(" ")
}

/// "23 MiB of 1024 MiB".
pub fn share_text(used: u64, all: u64) -> String {
    format!("{} MiB of {} MiB", used.div_ceil(1 << 20), all >> 20)
}

pub struct Settings {
    pub form: Form,
    pub sidebar: usize,
    pub title: usize,
    pub about: usize,
    pub refresh: usize,
    pub dark: usize,
    pub accent: usize,
    pub site: usize,
    pub processor: usize,
    pub in_use: usize,
    pub up: usize,
    pub heap_meter: usize,
    pub heap_text: usize,
    pub swap_meter: usize,
    pub swap_text: usize,
    pub swap_hint: usize,
    swap_on: bool,
    /// The widgets of each place's page.
    pages: [Vec<usize>; 4],
}

/// What each place says under its name.
const ABOUT_PLACE: [&str; 4] = ["This machine, right now", "What is in use, and what is free", "How this window looks, for now", "The system on this machine"];

impl Settings {
    pub fn new(facts: &Facts) -> Settings {
        let mut form = Form::new(LIGHT);
        // The left side: the places, from top to bottom (the window's
        // title says what this is).
        let sidebar = form.add(Rect::new(0, 0, 176, 400), "", Kind::Sidebar { chosen: 0 });
        form.set_items(sidebar, PLACES.iter().map(|place| String::from(*place)).collect());
        form.set_marks(sidebar, SYMBOLS.iter().map(|symbol| Some(*symbol)).collect());
        // The right side: the open place's name, a few words, its page.
        let title = form.add(Rect::new(CARD_X, 16, 280, 32), PLACES[0], Kind::Heading);
        let about = form.add(Rect::new(CARD_X, 52, CARD_WIDTH, 20), ABOUT_PLACE[0], Kind::Label);
        form.set_ink(about, Ink::Muted);
        let mut pages = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        // Cards hold what belongs together: 400 wide, 16 from their edges
        // to what is on them. A row on a card is 44 high: its name at the
        // left, what it is (or the widget that sets it) at the right.
        let card = |form: &mut Form, page: &mut Vec<usize>, y: usize, height: usize| page.push(form.add(Rect::new(CARD_X, y, CARD_WIDTH, height), "", Kind::Card));
        let name = |form: &mut Form, page: &mut Vec<usize>, y: usize, text: &str| page.push(form.add(Rect::new(CARD_X + 16, y + 10, 176, 24), text, Kind::Label));
        let rule = |form: &mut Form, page: &mut Vec<usize>, y: usize| page.push(form.add(Rect::new(CARD_X + 16, y, CARD_WIDTH - 32, 1), "", Kind::Line));
        let value = |form: &mut Form, page: &mut Vec<usize>, y: usize| {
            let value = form.add(Rect::new(CARD_X + 136, y + 10, CARD_WIDTH - 152, 24), "", Kind::Label);
            form.set_align(value, Align::Right);
            form.set_ink(value, Ink::Muted);
            page.push(value);
            value
        };

        // System: one card, a row for each number.
        card(&mut form, &mut pages[0], 88, 4 * ROW + 2);
        let mut values = [0; 4];
        for (i, text) in ["Processor", "In use", "Running for", "System"].into_iter().enumerate() {
            name(&mut form, &mut pages[0], 88 + i * ROW, text);
            values[i] = value(&mut form, &mut pages[0], 88 + i * ROW);
            if i > 0 {
                rule(&mut form, &mut pages[0], 88 + i * ROW);
            }
        }
        let [processor, in_use, up, version] = values;
        form.set_text(version, &format!("BeeCodersOs {}", facts.version));
        // Beside the place's name, out of the way.
        let refresh = form.add(Rect::new(CARD_X + CARD_WIDTH - 104, 16, 104, 32), "Refresh", Kind::Button { primary: false });
        form.set_tip(refresh, "Read the numbers again");
        form.set_anchor(refresh, Anchor { right: true, ..Anchor::default() });
        pages[0].push(refresh);

        // Memory: a card with a meter for the kernel's memory, one for the swap disk.
        let mut meter = |form: &mut Form, y: usize, text: &str| {
            card(form, &mut pages[1], y, 74);
            name(form, &mut pages[1], y, text);
            let amount = value(form, &mut pages[1], y);
            let meter = form.add(Rect::new(CARD_X + 16, y + 46, CARD_WIDTH - 32, 8), "", Kind::Meter { value: 0, max: 100 });
            pages[1].push(meter);
            (amount, meter)
        };
        let (heap_text, heap_meter) = meter(&mut form, 88, "Kernel memory");
        let (swap_text, swap_meter) = meter(&mut form, 177, "Disk as memory");
        // Without a swap disk: how to get one, where its meter would be.
        let swap_hint = form.add(Rect::new(CARD_X + 16, 177 + 40, CARD_WIDTH - 32, 20), "The command swap switches it on", Kind::Label);
        form.set_ink(swap_hint, Ink::Muted);
        pages[1].push(swap_hint);

        // Appearance: light or dark, and the accent color; under them a
        // card of widgets to see it on.
        card(&mut form, &mut pages[2], 88, 2 * ROW + 2);
        name(&mut form, &mut pages[2], 88, "Dark theme");
        let dark = form.add(Rect::new(CARD_X + CARD_WIDTH - 52, 98, 36, 24), "", Kind::Switch { on: false });
        rule(&mut form, &mut pages[2], 88 + ROW);
        name(&mut form, &mut pages[2], 88 + ROW, "Accent color");
        let accent = form.add_swatches(Rect::new(CARD_X + CARD_WIDTH - 198, 88 + ROW + 6, 182, 32), &ACCENTS.map(|(light, _)| light));
        let preview = form.add(Rect::new(CARD_X + 16, 194, 200, 20), "Preview", Kind::Label);
        form.set_ink(preview, Ink::Muted);
        card(&mut form, &mut pages[2], 220, 66);
        let sample = form.add(Rect::new(CARD_X + 16, 236, 104, 32), "Button", Kind::Button { primary: true });
        let slider = form.add(Rect::new(CARD_X + 140, 240, 136, 24), "", Kind::Slider { value: 60, max: 100 });
        let check = form.add(Rect::new(CARD_X + 300, 240, 84, 24), "Check", Kind::Checkbox { on: true });
        pages[2].extend([dark, accent, preview, sample, slider, check]);

        // About: one card.
        card(&mut form, &mut pages[3], 88, 202);
        let bee = form.add(Rect::new(CARD_X + 16, 104, 48, 48), "Bee Coders", Kind::Avatar);
        let os = form.add(Rect::new(CARD_X + 80, 104, 300, 24), "BeeCodersOs", Kind::Label);
        let build = form.add(Rect::new(CARD_X + 80, 128, 300, 24), &facts.version, Kind::Label);
        form.set_ink(build, Ink::Muted);
        let words = form.add(Rect::new(CARD_X + 16, 168, CARD_WIDTH - 32, 72), "An operating system written from scratch in Rust and assembly: its own kernel, file system, network, windows and widgets. Every pixel of this window is drawn by the kernel.", Kind::Paragraph);
        let site = form.add(Rect::new(CARD_X + 16, 250, 136, 24), "os.beecoders.com", Kind::Link);
        form.set_tip(site, "Where the project lives");
        pages[3].extend([bee, os, build, words, site]);

        // In a larger window: the sidebar and its edge reach to the bottom.
        let tall = Anchor { tall: true, ..Anchor::default() };
        form.set_anchor(sidebar, tall);
        let mut settings = Settings { form, sidebar, title, about, refresh, dark, accent, site, processor, in_use, up, heap_meter, heap_text, swap_meter, swap_text, swap_hint, swap_on: false, pages };
        settings.show_facts(facts);
        settings.show_place(0);
        settings
    }

    /// Show the page of one place and hide the others'.
    fn show_place(&mut self, place: usize) {
        let place = place.min(PLACES.len() - 1);
        for (i, widgets) in self.pages.iter().enumerate() {
            for id in widgets {
                self.form.set_visible(*id, i == place && (*id != self.swap_meter || self.swap_on) && (*id != self.swap_hint || !self.swap_on));
            }
        }
        self.form.set_text(self.title, PLACES[place]);
        self.form.set_text(self.about, ABOUT_PLACE[place]);
    }

    /// Put the machine's numbers in the pages.
    pub fn show_facts(&mut self, facts: &Facts) {
        self.form.set_text(self.processor, &short_processor(&facts.processor));
        let (running, all) = facts.processors;
        self.form.set_text(self.in_use, &format!("{running} of {all} processor{}", if all == 1 { "" } else { "s" }));
        self.form.set_text(self.up, &time::format_duration(facts.uptime_ms));
        let percent = |used: u64, all: u64| (used.saturating_mul(100) / all.max(1)).min(100) as u32;
        self.form.set_value(self.heap_meter, percent(facts.heap.0, facts.heap.1));
        self.form.set_text(self.heap_text, &share_text(facts.heap.0, facts.heap.1));
        match &facts.swap {
            Some((used, all, name)) => {
                self.form.set_value(self.swap_meter, percent(*used, *all));
                self.form.set_text(self.swap_text, &format!("{} on {name}", share_text(*used, *all)));
            }
            None => {
                self.form.set_value(self.swap_meter, 0);
                self.form.set_text(self.swap_text, "Off");
            }
        }
        // Nothing to measure: no meter (an empty one looks broken).
        self.swap_on = facts.swap.is_some();
        let open = self.form.value(self.sidebar) == 1;
        self.form.set_visible(self.swap_meter, self.swap_on && open);
        self.form.set_visible(self.swap_hint, !self.swap_on && open);
    }

    /// The light or the dark theme, with the accent color chosen.
    fn show_theme(&mut self) {
        let (light, dark) = ACCENTS[self.form.value(self.accent) as usize % ACCENTS.len()];
        let theme = if self.form.value(self.dark) != 0 { Theme { accent: dark, ..DARK } } else { Theme { accent: light, ..LIGHT } };
        self.form.set_theme(theme);
    }

    /// What an event of the form changes. True: the machine's numbers are
    /// wanted again (`show_facts`).
    pub fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Chosen(id, place) if id == self.sidebar => {
                self.show_place(place);
                return true;
            }
            Event::Clicked(id) if id == self.refresh => {
                self.form.notice("Read again");
                return true;
            }
            Event::Toggled(id, _) if id == self.dark => self.show_theme(),
            Event::Chosen(id, _) if id == self.accent => self.show_theme(),
            Event::Clicked(id) if id == self.site => self.form.notice("The web viewer opens it: browse os.beecoders.com"),
            _ => {}
        }
        false
    }
}

/// The thread of the control panel's window: until Esc or its close box.
pub fn run(window: usize) {
    console::pane_pointer(window);
    let mut settings = Settings::new(&Facts::now());
    loop {
        let tip_due = settings.form.tick(time::uptime_ms());
        if settings.form.take_dirty() && !console::pane_draw(window, |canvas| settings.form.draw(canvas)) {
            return;
        }
        if let Some(due) = tip_due.filter(|_| !input::pending()) {
            crate::thread::pause(|| input::pending() || time::uptime_ms() >= due);
            if !input::pending() {
                continue;
            }
        }
        let event = match input::read_key() {
            Key::Ctrl('q') => return,
            Key::Escape if !settings.form.popup() => return,
            Key::Char('q') if !settings.form.typing() && !settings.form.popup() => return,
            Key::Ctrl('d') if session::current().is_none_or(session::is_closed) => return,
            Key::Pointer(x, y, down) => settings.form.pointer(x as usize, y as usize, down),
            Key::Resized => {
                if !console::pane_draw(window, |canvas| settings.form.draw(canvas)) {
                    return;
                }
                None
            }
            key => settings.form.key(key),
        };
        if event.is_some_and(|event| settings.event(event)) {
            settings.show_facts(&Facts::now());
        }
    }
}
