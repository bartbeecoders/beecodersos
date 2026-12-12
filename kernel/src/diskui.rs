//! The window of a USB disk (`usbdisk open`, and by itself when a disk is
//! plugged in on the desktop).
//!
//! A disk nobody knows gets the set-up page: its name, how many partitions
//! for files, how much of it as memory extension, a bar that shows the
//! division, and the button that formats it (after a tick in "erase
//! everything" when there is something on it, and one more question).
//! A disk in use gets the page that shows how full it is, with buttons to
//! open its files and to let go of it, and the switch for its memory
//! extension. The work itself is done by usbdisk.rs.

use crate::gfx::Rect;
use crate::input::{self, Key};
use crate::install::size_text;
use crate::symbols::Symbol;
use crate::ui::{Align, Event, Form, Ink, Kind};
use crate::usbdisk::{self, State, View, MAX_FILE_PARTS};
use crate::{console, session, storage, thread, time};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// The window in characters, and the form in pixels (8 x 16 a character).
pub const SIZE: (usize, usize) = (70, 27);
const WIDTH: usize = 560;
const HEIGHT: usize = 432;
const EDGE: usize = 24;
const INNER: usize = WIDTH - 2 * EDGE;
const ROW: usize = 44;
/// The colors of the partitions in the bar: files, files, files, memory.
const PART_COLORS: [u32; 4] = [0x3A6EA5, 0x5B9BE0, 0x8DB9EA, 0x8E5BB5];
const BAR_HEIGHT: usize = 22;

/// The memory extension is chosen in steps: (MiB a step, most steps). Half
/// the disk at most, 64 steps at most; 1 GiB a step on a disk of 8 GiB or more.
pub fn memory_steps(sectors: u64) -> (u64, u32) {
    let mib = sectors / 2048;
    let unit = if mib >= 8192 { 1024 } else { (mib / 32).max(4) };
    (unit, (mib / 2 / unit).min(64) as u32)
}

/// A bar that shows how a disk is divided: `parts` are (size, color), drawn
/// side by side as wide as their share, with a gap between them. A part is
/// never thinner than 6 pixels, so that a small one still shows.
pub fn bar(parts: &[(u64, u32)], width: usize, height: usize, behind: u32) -> Vec<u32> {
    let mut pixels = alloc::vec![behind; width * height];
    let total: u64 = parts.iter().map(|p| p.0).sum();
    if total == 0 || width < parts.len() * 8 {
        return pixels;
    }
    let gaps = (parts.len() - 1) * 2;
    let room = (width - gaps) as u64;
    let mut widths: Vec<usize> = parts.iter().map(|p| ((p.0 as u128 * room as u128 / total as u128) as usize).max(6)).collect();
    // What the thin ones got extra, the widest gives up (and gets what rounding left).
    let widest = (0..widths.len()).max_by_key(|&i| widths[i]).unwrap_or(0);
    let others: usize = widths.iter().enumerate().filter(|(i, _)| *i != widest).map(|(_, w)| *w).sum();
    widths[widest] = (room as usize).saturating_sub(others).max(6);
    let mut x = 0;
    for (&(_, color), &w) in parts.iter().zip(&widths) {
        for row in 0..height {
            for col in x..(x + w).min(width) {
                // Round at the corners: two pixels off each.
                let (from_side, from_edge) = ((col - x).min(x + w - 1 - col), row.min(height - 1 - row));
                if from_side + from_edge >= 2 {
                    pixels[row * width + col] = color;
                }
            }
        }
        x += w + 2;
    }
    pixels
}

/// What a page asks its window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Nothing,
    Close,
    /// Leave the disk alone, and do not ask about it again.
    Leave,
    Format { name: String, files: usize, memory_mib: u64 },
    /// Open the file manager on this folder.
    Open(String),
    Eject,
    /// Mount a disk that was ejected again.
    Mount,
    Memory(bool),
}

/// The top of every page: a symbol, the disk's name, a line about it.
fn head(form: &mut Form, symbol: Symbol, title: &str, about: &str) {
    form.set_design(WIDTH, HEIGHT);
    form.add_icon(Rect::new(EDGE, 20, 40, 40), symbol);
    form.add(Rect::new(EDGE + 52, 16, INNER - 52, 32), title, Kind::Heading);
    let line = form.add(Rect::new(EDGE + 52, 50, INNER - 52, 20), about, Kind::Label);
    form.set_ink(line, Ink::Muted);
}

fn about(view: &View) -> String {
    format!("{}, USB port {}", size_text(view.sectors), view.port)
}

// --- a disk nobody knows: how to set it up ------------------------------------------

pub struct Setup {
    pub form: Form,
    pub name: usize,
    pub files: usize,
    pub memory: usize,
    memory_text: usize,
    pub bar: usize,
    pub legend: usize,
    /// "Erase everything": only for a disk with something on it.
    pub agree: Option<usize>,
    pub leave: usize,
    pub format: usize,
    sectors: u64,
    model: String,
    unit_mib: u64,
}

impl Setup {
    pub fn new(view: &View) -> Setup {
        let mut form = Form::new(crate::ui::system_theme());
        head(&mut form, Symbol::Info, &view.model, &about(view));
        let on_it = match &view.state {
            State::New(what) | State::Left(what) => format!("On it now: {what}. "),
            State::Failed(why) => format!("It could not be used: {why}. "),
            _ => String::new(),
        };
        let note = format!("{on_it}To use it here it must be formatted, which erases everything on it.");
        form.add(Rect::new(EDGE, 84, INNER, 68), &note, Kind::Note);
        // One card, a row for each choice: its name at the left, the widget at the right.
        let top = 164;
        form.add(Rect::new(EDGE, top, INNER, 3 * ROW), "", Kind::Card);
        let name = form.add(Rect::new(WIDTH - EDGE - 16 - 224, top + 6, 224, 32), &usbdisk::handle(view.port), Kind::Field { cursor: usbdisk::handle(view.port).len() });
        form.set_hint(name, "a-z, 0-9, - and _");
        form.set_tip(name, "The disk appears as /disks/NAME");
        let files = form.add(Rect::new(WIDTH - EDGE - 16 - 112, top + ROW + 6, 112, 32), "", Kind::Stepper { value: 1, max: MAX_FILE_PARTS as u32 });
        form.set_tip(files, "Partitions for files, of the same size: NAME, NAME-2, NAME-3");
        let (unit_mib, steps) = memory_steps(view.sectors);
        let memory = form.add(Rect::new(WIDTH - EDGE - 16 - 264, top + 2 * ROW + 10, 168, 24), "", Kind::Slider { value: 0, max: steps.max(1) });
        form.set_tip(memory, "Part of the disk as extra memory for large programs (swap)");
        form.set_enabled(memory, steps > 0);
        let memory_text = form.add(Rect::new(WIDTH - EDGE - 16 - 88, top + 2 * ROW + 10, 88, 24), "none", Kind::Label);
        form.set_align(memory_text, Align::Right);
        form.set_ink(memory_text, Ink::Muted);
        for (row, text) in ["Name", "Disks for files", "Memory extension"].into_iter().enumerate() {
            form.add(Rect::new(EDGE + 16, top + row * ROW + 10, 160, 24), text, Kind::Label);
            if row > 0 {
                form.add(Rect::new(EDGE + 16, top + row * ROW, INNER - 32, 1), "", Kind::Line);
            }
        }
        let bar = form.add_picture(Rect::new(EDGE, 308, INNER, BAR_HEIGHT));
        let legend = form.add(Rect::new(EDGE, 334, INNER, 20), "", Kind::Label);
        form.set_ink(legend, Ink::Muted);
        let agree = (!view.empty).then(|| form.add(Rect::new(EDGE, 380, 264, 24), "Erase everything on it", Kind::Checkbox { on: false }));
        let leave = form.add(Rect::new(WIDTH - EDGE - 248, 376, 128, 32), "Leave it alone", Kind::Button { primary: false });
        form.set_tip(leave, "Nothing is changed, and this disk is not asked about again");
        let format = form.add(Rect::new(WIDTH - EDGE - 112, 376, 112, 32), "Format", Kind::Button { primary: true });
        form.set_danger(format, true);
        let mut setup = Setup { form, name, files, memory, memory_text, bar, legend, agree, leave, format, sectors: view.sectors, model: view.model.clone(), unit_mib };
        setup.refresh();
        setup
    }

    /// What is chosen now: the name (as it will be used), the number of
    /// partitions for files, the memory extension in MiB.
    pub fn choice(&self) -> (String, usize, u64) {
        let name = self.form.widget(self.name).map(|w| w.text.trim().to_ascii_lowercase()).unwrap_or_default();
        let files = (self.form.value(self.files) as usize).clamp(1, MAX_FILE_PARTS);
        let steps = if self.form.widget(self.memory).is_some_and(|w| w.enabled) { self.form.value(self.memory) } else { 0 };
        (name, files, steps as u64 * self.unit_mib)
    }

    fn agreed(&self) -> bool {
        self.agree.is_none_or(|id| matches!(self.form.widget(id).map(|w| w.kind), Some(Kind::Checkbox { on: true })))
    }

    /// May the disk be formatted as chosen?
    pub fn ready(&self) -> bool {
        let (name, files, memory_mib) = self.choice();
        usbdisk::valid_name(&name) && usbdisk::layout(self.sectors, files, memory_mib).is_some() && self.agreed()
    }

    /// Bring the bar, the words under it and the button in line with the choice.
    fn refresh(&mut self) {
        let (name, files, memory_mib) = self.choice();
        self.form.set_text(self.memory_text, &if memory_mib == 0 { String::from("none") } else { size_text(memory_mib * 2048) });
        let shown = if usbdisk::valid_name(&name) { name } else { String::from("disk") };
        match usbdisk::layout(self.sectors, files, memory_mib) {
            Some(layout) => {
                let names = usbdisk::part_names(&shown, files);
                let mut parts: Vec<(u64, u32)> = layout.files().enumerate().map(|(n, (_, sectors))| (sectors, PART_COLORS[n % 3])).collect();
                let mut words: Vec<String> = layout.files().zip(&names).map(|((_, sectors), name)| format!("{name} {}", size_text(sectors))).collect();
                if memory_mib > 0 {
                    parts.push((memory_mib * 2048, PART_COLORS[3]));
                    words.push(format!("memory {}", size_text(memory_mib * 2048)));
                }
                self.form.set_picture(self.bar, INNER, BAR_HEIGHT, bar(&parts, INNER, BAR_HEIGHT, self.form.theme.surface));
                self.form.set_text(self.legend, &words.join("   "));
            }
            None => self.form.set_text(self.legend, "That does not fit on this disk."),
        }
        let ready = self.ready();
        self.form.set_enabled(self.format, ready);
    }

    pub fn event(&mut self, event: Event) -> Act {
        match event {
            Event::Changed(id, 0) if id == self.files => self.form.set_value(self.files, 1),
            Event::Clicked(id) if id == self.leave => return Act::Leave,
            Event::Clicked(id) | Event::Submitted(id) if (id == self.format || id == self.name) && self.ready() => {
                let (name, files, memory_mib) = self.choice();
                let mut what = format!("{files} disk{} for files", if files == 1 { "" } else { "s" });
                if memory_mib > 0 {
                    what += &format!(", {} of memory", size_text(memory_mib * 2048));
                }
                let model: String = self.model.chars().take(28).collect();
                let text = format!("Everything on {model} ({})\nwill be erased. There is no undo.\n\nIt becomes \"{name}\":\n{what}.", size_text(self.sectors));
                self.form.ask("Format this disk?", &text, &["Cancel", "Erase and format"]);
                return Act::Nothing;
            }
            Event::Submitted(id) if id == self.name => self.form.notice("A name: a-z, 0-9, - and _"),
            Event::Answered(1) => {
                let (name, files, memory_mib) = self.choice();
                return Act::Format { name, files, memory_mib };
            }
            _ => {}
        }
        self.refresh();
        Act::Nothing
    }
}

// --- a disk in use ------------------------------------------------------------------

pub struct Ready {
    pub form: Form,
    pub open: usize,
    pub eject: usize,
    pub close: usize,
    pub memory: Option<usize>,
    first: String,
}

impl Ready {
    pub fn new(view: &View) -> Ready {
        let mut form = Form::new(crate::ui::system_theme());
        let first = view.parts.first().map(|p| p.0.clone()).unwrap_or_default();
        head(&mut form, Symbol::Folder, &first, &format!("{}, {}", view.model, about(view)));
        let mut y = 84;
        for (name, stats) in view.parts.iter().take(MAX_FILE_PARTS) {
            form.add(Rect::new(EDGE, y, INNER, 68), "", Kind::Card);
            form.add(Rect::new(EDGE + 16, y + 10, 248, 24), &storage::disk_dir(name), Kind::Label);
            let sectors = |blocks: u32| blocks as u64 * stats.block_size as u64 / 512;
            let used = stats.total_blocks.saturating_sub(stats.free_blocks);
            let text = form.add(Rect::new(WIDTH - EDGE - 16 - 232, y + 10, 232, 24), &format!("{} of {} used", size_text(sectors(used)), size_text(sectors(stats.total_blocks))), Kind::Label);
            form.set_align(text, Align::Right);
            form.set_ink(text, Ink::Muted);
            // In thousandths: a nearly empty disk still shows a sliver.
            let share = (used as u64 * 1000 / stats.total_blocks.max(1) as u64) as u32;
            form.add(Rect::new(EDGE + 16, y + 44, INNER - 32, 8), "", Kind::Meter { value: share, max: 1000 });
            y += 76;
        }
        let memory = view.memory_mib.map(|mib| {
            form.add(Rect::new(EDGE, y, INNER, ROW), "", Kind::Card);
            form.add_icon(Rect::new(EDGE + 12, y + 12, 20, 20), Symbol::Memory);
            form.add(Rect::new(EDGE + 40, y + 10, 320, 24), &format!("Memory extension, {}", size_text(mib * 2048)), Kind::Label);
            let switch = form.add(Rect::new(WIDTH - EDGE - 16 - 36, y + 10, 36, 24), "", Kind::Switch { on: view.memory_on });
            form.set_enabled(switch, !view.memory_elsewhere);
            form.set_tip(switch, if view.memory_elsewhere { "Another disk is the memory extension now ('swap off' first)" } else { "Use it as extra memory; keep the disk plugged in meanwhile" });
            switch
        });
        let open = form.add(Rect::new(EDGE, 376, 128, 32), "Open files", Kind::Button { primary: true });
        form.set_icon(open, Some(Symbol::Folder));
        let eject = form.add(Rect::new(WIDTH - EDGE - 216, 376, 104, 32), "Eject", Kind::Button { primary: false });
        form.set_tip(eject, "Let go of the disk, so that it can be unplugged");
        let close = form.add(Rect::new(WIDTH - EDGE - 104, 376, 104, 32), "Close", Kind::Button { primary: false });
        Ready { form, open, eject, close, memory, first }
    }

    pub fn event(&mut self, event: Event) -> Act {
        match event {
            Event::Clicked(id) if id == self.open => Act::Open(storage::disk_dir(&self.first)),
            Event::Clicked(id) if id == self.eject => Act::Eject,
            Event::Clicked(id) if id == self.close => Act::Close,
            Event::Toggled(id, on) if Some(id) == self.memory => Act::Memory(on),
            _ => Act::Nothing,
        }
    }
}

// --- everything else: a few words, and a button or two ------------------------------

pub struct Words {
    pub form: Form,
    pub again: Option<usize>,
    pub close: usize,
}

impl Words {
    /// `again`: a button that mounts the disk again.
    pub fn new(view: &View, symbol: Symbol, text: &str, again: bool) -> Words {
        let mut form = Form::new(crate::ui::system_theme());
        head(&mut form, symbol, &view.model, &about(view));
        form.add(Rect::new(EDGE, 96, INNER, 120), text, Kind::Paragraph);
        let again = again.then(|| form.add(Rect::new(WIDTH - EDGE - 248, 376, 128, 32), "Use it again", Kind::Button { primary: false }));
        let close = form.add(Rect::new(WIDTH - EDGE - 104, 376, 104, 32), "Close", Kind::Button { primary: true });
        Words { form, again, close }
    }

    pub fn event(&mut self, event: Event) -> Act {
        match event {
            Event::Clicked(id) if id == self.close => Act::Close,
            Event::Clicked(id) if Some(id) == self.again => Act::Mount,
            _ => Act::Nothing,
        }
    }
}

enum Page {
    Setup(Setup),
    Ready(Ready),
    Words(Words),
}

impl Page {
    fn of(view: &View) -> Page {
        match &view.state {
            State::New(_) | State::Left(_) | State::Failed(_) => Page::Setup(Setup::new(view)),
            State::Mounted(_) => Page::Ready(Ready::new(view)),
            State::Ejected => Page::Words(Words::new(view, Symbol::Check, "The disk was let go of: it can be unplugged now.", true)),
            State::Busy | State::Waiting => Page::Words(Words::new(view, Symbol::Info, "The disk is busy. Try again in a moment.", false)),
        }
    }

    fn form(&mut self) -> &mut Form {
        match self {
            Page::Setup(page) => &mut page.form,
            Page::Ready(page) => &mut page.form,
            Page::Words(page) => &mut page.form,
        }
    }

    fn event(&mut self, event: Event) -> Act {
        match self {
            Page::Setup(page) => page.event(event),
            Page::Ready(page) => page.event(event),
            Page::Words(page) => page.event(event),
        }
    }
}

/// Show a page until it asks for something. `None`: the window is gone,
/// or the disk is, or its state changed behind the page's back.
fn show(window: usize, uid: u32, page: &mut Page, state: &State) -> Option<Act> {
    loop {
        let now = time::uptime_ms();
        let tip_due = page.form().tick(now);
        if page.form().take_dirty() && !console::pane_draw(window, |canvas| page.form().draw(canvas)) {
            return Some(Act::Close);
        }
        // Twice a second: is the disk still there, and still what the page shows?
        let due = tip_due.unwrap_or(u64::MAX).min(now + 500);
        while !input::pending() && time::uptime_ms() < due {
            thread::pause(|| input::pending() || time::uptime_ms() >= due);
        }
        if !input::pending() {
            match usbdisk::view(uid) {
                Some(view) if view.state == *state => continue,
                _ => return None,
            }
        }
        let event = match input::read_key() {
            Key::Ctrl('q') => return Some(Act::Close),
            Key::Escape if !page.form().popup() => return Some(Act::Close),
            Key::Ctrl('d') if session::current().is_none_or(session::is_closed) => return Some(Act::Close),
            Key::Pointer(x, y, down) => page.form().pointer(x as usize, y as usize, down),
            Key::Resized => {
                if !console::pane_draw(window, |canvas| page.form().draw(canvas)) {
                    return Some(Act::Close);
                }
                None
            }
            key => page.form().key(key),
        };
        match event.map(|event| page.event(event)) {
            Some(Act::Nothing) | None => {}
            Some(act) => return Some(act),
        }
    }
}

/// Format the disk, with a bar that fills while it goes. `Err`: why not.
fn format(window: usize, view: &View, name: &str, files: usize, memory_mib: u64) -> Result<(), String> {
    let mut form = Form::new(crate::ui::system_theme());
    head(&mut form, Symbol::Info, &view.model, &about(view));
    form.add(Rect::new(EDGE, 120, INNER, 24), &format!("Formatting \"{name}\"..."), Kind::Label);
    let progress = form.add(Rect::new(EDGE, 152, INNER, 24), "", Kind::Progress { value: 0, max: 100 });
    form.add(Rect::new(EDGE, 200, INNER, 52), "Keep the disk plugged in. A large disk takes a few minutes: its tables are written from start to end.", Kind::Note);
    console::pane_draw(window, |canvas| form.draw(canvas));
    usbdisk::format(view.uid, name, files, memory_mib, |percent| {
        form.set_value(progress, percent);
        console::pane_draw(window, |canvas| form.draw(canvas));
    })
    .map(|_| ())
}

/// The thread of a disk's window: until it is closed or the disk is unplugged.
pub fn run(window: usize, uid: u32) {
    console::pane_pointer(window);
    // What went wrong last, to say on the next page.
    let mut trouble: Option<String> = None;
    loop {
        let Some(view) = usbdisk::view(uid) else { return };
        let mut page = match trouble.take() {
            Some(why) if !matches!(view.state, State::Mounted(_)) => Page::Words(Words::new(&view, Symbol::Warning, &why, false)),
            Some(why) => {
                let mut page = Page::of(&view);
                page.form().notice(&why);
                page
            }
            None => Page::of(&view),
        };
        let name = usbdisk::handle(view.port);
        match show(window, uid, &mut page, &view.state) {
            None | Some(Act::Nothing) => {}
            Some(Act::Close) => return,
            Some(Act::Leave) => return usbdisk::leave(uid),
            Some(Act::Format { name, files, memory_mib }) => trouble = format(window, &view, &name, files, memory_mib).err().map(|why| format!("The disk is not ready: {why}.")),
            Some(Act::Open(folder)) => {
                let _ = crate::desk::open_files(&folder);
                return;
            }
            Some(Act::Eject) => trouble = usbdisk::eject(&name).err(),
            Some(Act::Mount) => trouble = usbdisk::mount(&name).err(),
            Some(Act::Memory(true)) => trouble = usbdisk::memory_on(uid).err(),
            Some(Act::Memory(false)) => trouble = usbdisk::memory_off(uid).err().map(|why| format!("Not switched off: {why}")),
        }
    }
}
