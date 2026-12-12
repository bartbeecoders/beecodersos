//! Widgets: the parts a mouse-driven program is built from. A `Form` holds
//! labels, buttons, check boxes, switches, sliders, progress bars, text
//! fields and lists, each at a place in the window; it draws them on a `Canvas` and turns what the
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
//!
//! A text field holds one line: a click puts the cursor between two
//! characters, typing goes in there, Enter says the line is done; a longer
//! line moves along so the cursor stays in view. A text area holds many
//! lines: Enter starts a new one, a line longer than the area goes on in
//! the next row, the arrows go through the rows (cut between words), and the rows move so the
//! cursor stays in view. A list shows its lines in
//! rows: a click or the arrow keys choose one, and with more lines than rows
//! it has a bar at its right to drag.
//!
//! Tabs are a row of names of which one is chosen; a program shows the
//! widgets of that page and hides the others (`set_visible`). A button may
//! carry a symbol (`symbols.rs`) before its text, and a symbol can be a
//! widget by itself.
//!
//! Two things lie over the other widgets. A select shows one of a handful
//! of choices; a click opens them in a menu under it, a click on one
//! chooses it, a click anywhere else closes the menu and does nothing more.
//! And a form can ask a question (`ask`): a panel in the middle with a
//! title, a few lines and buttons, the rest of the window dimmed; until it
//! is answered (`Event::Answered`) the pointer and the keys reach nothing else.
//!
//! A picture is pixels of the program's own among the widgets, shown as
//! large as fits its place; the pointer on it, pressed or dragged, tells
//! the program which of its pixels is meant (`Event::Pointed`): enough for
//! a program to draw with the mouse.
//!
//! A list with columns is a table (`set_columns`): its lines are cells
//! with a tab between them, each drawn under its column's name in a row of
//! names at the top; a click on a name says so (`Event::Header`), for the
//! program to put the lines in that order.
//!
//! A notice (`notice`) is a line of words in the bottom right corner of the window that
//! goes by itself after a few seconds: "Saved", and nothing to click.
//!
//! Segments are a few choices side by side in one frame, one of them
//! chosen: a click, or Left and Right (`Chosen`). For a handful of short
//! words that should all be in sight; a select hides them in a menu.
//!
//! A card (`Kind::Card`) is a surface of its own for what belongs
//! together: lighter than the window, round at its corners, with a thin
//! line around it and a darker one under it. Widgets added after it that
//! lie inside it are drawn on it (their background is the card's). A
//! panel is a frame with a name; a card is a sheet to put things on.
//!
//! A sidebar (`Kind::Sidebar`) is the places of a program one under the
//! other at the window's left, on a surface of its own that is a little
//! darker: the one that is open has a patch with some of the accent color
//! behind it and a bar of it at its left. A click, or Up and
//! Down, opens another (`Chosen`). Tabs do the same for a few pages side
//! by side; a sidebar has room for more, with longer names.
//!
//! A note (`Kind::Note`) is words in a box of their own, with a bar of
//! color at its left: something to know before going on. `set_ink` makes
//! it red, for what went wrong, or pale.
//!
//! Keys (`Kind::Keys`) show which keys to press, each as a small cap:
//! "Ctrl+S" is two caps with a plus between them, "Tab Esc" two caps
//! side by side.
//!
//! A meter (`Kind::Meter`) tells how full something is, a disk or a
//! battery: a bar like a progress bar, but one that warns when three
//! quarters are full and turns red at nine tenths.
//!
//! An avatar (`Kind::Avatar`) stands for somebody: a disc with the first
//! letters of their name, in a color that goes with the name.
//!
//! Crumbs (`Kind::Crumbs`) show the way to where one is, part after part
//! (Hive > Comb > Cell): a click on a part before the last goes back to
//! it (`Chosen`, with the part's place). The program then gives it the
//! parts that are left. For the folders of a path, the steps of a task.
//!
//! A trend (`Kind::Trend`) draws numbers as one line from left to right,
//! from the least at the bottom to the most at the top: how something
//! went, at a glance. A chart shows them as bars with names.
//!
//! The words of a label, a heading or a paragraph can be pale, for what
//! matters less, or in the accent color, or red for what went wrong
//! (`set_ink`).
//!
//! A toggle (`Kind::Toggle`) is a button that stays down: a click turns it
//! on (it is in the accent color then), another click off (`Toggled`).
//! For the tools of a toolbar: bold, a grid, a favorite.
//!
//! A rating (`Kind::Rating`) is a row of stars, so many of them lit: a
//! click on a star lights it and those before it, a click on the last
//! lit one puts it out; Left and Right too (`Changed`).
//!
//! A button can warn (`set_danger`): red, for what cannot be taken back
//! ("Delete", "Clear all"). It works like any other button.
//!
//! A second click on the same line of a list or table soon after the
//! first (`DOUBLE_CLICK`) tells `Clicked` for the list, as Enter does: the
//! line is not only chosen, it is wanted: open it.
//!
//! A paragraph (`Kind::Paragraph`) is words to read that go on in the next
//! row by themselves, in whatever width it has; a label is one line.
//!
//! A label or a heading stands at the left of its place, or in the middle
//! or at the right of it (`set_align`): a number above a column, a title
//! over a picture.
//!
//! A busy sign (`Kind::Busy`) is a ring of eight dots with a light that
//! goes round: something is going on, wait. It turns with `tick`, for as
//! long as it is in sight.
//!
//! A field can have a hint (`set_hint`): pale words that say what to type,
//! in sight for as long as the field is empty.
//!
//! A field can be secret (`set_secret`): what is typed shows as stars,
//! for a password. The program reads it as it was typed.
//!
//! A badge is a number or a word in a small pill in the accent color:
//! how many there are, or "New". Without text it does not show.
//!
//! A link is words to click: in the accent color, with a line under them
//! when the pointer is on them. It tells `Clicked`, like a button.
//!
//! A chart shows numbers as bars side by side, each with its name under
//! it and its number over it, as high as it is of the largest.
//!
//! A panel is a frame with a name in its top edge, around widgets that
//! belong together (add it before them: widgets are drawn in the order
//! they were added); a line parts what does not. Neither takes clicks or keys.
//!
//! Swatches are a row of colors to choose one from: a click, or Left and
//! Right, chooses (`Event::Chosen`); the chosen one has a ring around it.
//!
//! A menu bar is a row of titles, each with a menu of entries that opens
//! under it: a click on a title opens its menu, the pointer on another
//! title shows that one's instead, a click on an entry picks it
//! (`Event::Picked`), a click anywhere else closes the menu. With the
//! keys: Enter or Down opens, Left and Right go to the next menu, Up and
//! Down through its entries, Enter picks, Esc closes. An entry "-" is a
//! line between the others.
//!
//! A widget may have a tip: a few words that show under the pointer when
//! it has rested on the widget for a moment, and go when it leaves, a
//! button or a key is pressed. The form has no clock: the program tells it
//! the time (`tick`), which says when to tell it again.
//!
//! A form is laid out for a window of one size (640 x 400 unless
//! `set_design` says otherwise). In a window of another size each widget
//! stays where it is, unless its `Anchor` says that it follows the window's
//! right or bottom edge, or grows and shrinks with the window's width or
//! height (down to half the size the form was laid out for; a smaller
//! window cuts the form off).

use crate::font::{FONT, GLYPH_HEIGHT, GLYPH_WIDTH};
use crate::gfx::{Canvas, Rect};
use crate::input::Key;
use crate::symbols::{self, Symbol};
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
    /// A button that takes something away for good (`set_danger`).
    pub danger: u32,
}

pub const LIGHT: Theme = Theme {
    surface: 0xF4F6FA,
    text: 0x1B2430,
    muted: 0x5F6B7C,
    accent: 0x3A6EA5,
    accent_text: 0xFFFFFF,
    control: 0xFFFFFF,
    control_hover: 0xE6EEF8,
    control_pressed: 0xCFDDEE,
    border: 0xB4BFCD,
    track: 0xD3DAE4,
    danger: 0xC0392B,
};

pub const DARK: Theme = Theme {
    surface: 0x1B2130,
    text: 0xE8ECF2,
    muted: 0x9CA7B9,
    accent: 0x5B9BE0,
    accent_text: 0x0E1420,
    control: 0x2A3347,
    control_hover: 0x354059,
    control_pressed: 0x414E6B,
    border: 0x4A5670,
    track: 0x3A445C,
    danger: 0xF07167,
};

/// The theme new windows start with: the control panel's choice
/// (`settings::set_look`), the light one until it is made.
/// With it a number that goes up at every change: a form that follows the
/// system's theme (`Form::of_system`) sees by it that there is another.
static SYSTEM: crate::ring::Global<(Theme, u64)> = crate::ring::Global::new((LIGHT, 0));

pub fn system_theme() -> Theme {
    SYSTEM.get().0
}

pub fn set_system_theme(theme: Theme) {
    let system = SYSTEM.get();
    if system.0 != theme {
        *system = (theme, system.1 + 1);
    }
}

/// Is this a dark theme: light words on a dark window?
pub fn is_dark(theme: &Theme) -> bool {
    let light = |color: u32| (color >> 16 & 0xFF) + (color >> 8 & 0xFF) + (color & 0xFF);
    light(theme.surface) < light(theme.text)
}

/// The color of a card: what buttons are made of.
pub fn card_color(theme: &Theme) -> u32 {
    theme.control
}

/// The surface of a sidebar: the window's, a little towards its lines.
pub fn side_color(theme: &Theme) -> u32 {
    mix(theme.surface, theme.border, 31)
}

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

/// How much of its color the box of a note has (of 256).
pub const NOTE_TINT: u32 = 36;

/// The keys a text names, and for each whether it is pressed together with
/// the one before it: a plus joins keys ("Ctrl+S"), a space parts them
/// ("Tab Esc"). A plus alone is the key with the plus.
pub fn key_names(text: &str) -> Vec<(&str, bool)> {
    let mut keys = Vec::new();
    for group in text.split_whitespace() {
        let before = keys.len();
        keys.extend(group.split('+').filter(|name| !name.is_empty()).enumerate().map(|(place, name)| (name, place > 0)));
        if keys.len() == before {
            keys.push(("+", false));
        }
    }
    keys
}

/// The color of a meter that is three quarters full: it warns (at nine
/// tenths it has the theme's `danger`).
pub const METER_WARN: u32 = 0xD48A00;

/// The colors of avatars: each dark enough for white letters, in the
/// light theme and the dark one.
pub const AVATAR_COLORS: [u32; 6] = [0x3A6EA5, 0x2E8B57, 0xB5651D, 0x8E44AD, 0xC0392B, 0x16808A];

/// The letters of an avatar: the first of the name's first word and of
/// its last, as capitals (one word: one letter).
pub fn initials(name: &str) -> String {
    let first = |word: Option<&str>| word.and_then(|word| word.chars().next()).into_iter().flat_map(char::to_uppercase).take(1);
    let mut words = name.split_whitespace();
    let (start, end) = (words.next(), words.next_back());
    first(start).chain(first(end)).collect()
}

/// The color of an avatar: always the same for the same name.
pub fn avatar_color(name: &str) -> u32 {
    let sum = name.bytes().fold(0u32, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte as u32));
    AVATAR_COLORS[sum as usize % AVATAR_COLORS.len()]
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
        // The pixels outside the curve are left as they are.
        let mut outside = 0;
        for x in 0..radius {
            let cover = corner_cover(radius, x, y);
            if cover == 0 && outside == x {
                outside += 1;
            }
            let pixel = mix(behind, color, cover * 255 / 16);
            row[x] = pixel;
            row[rect.width - 1 - x] = pixel;
        }
        let part = &row[outside..rect.width - outside];
        canvas.put_row(rect.x + outside, rect.y + y, part);
        canvas.put_row(rect.x + outside, rect.y + rect.height - 1 - y, part);
    }
}

/// A rounded rectangle with a line of one pixel around it.
pub fn round_box(canvas: &Canvas, rect: Rect, radius: usize, fill: u32, border: u32, behind: u32) {
    round_rect(canvas, rect, radius, border, behind);
    if rect.width > 2 && rect.height > 2 {
        round_rect(canvas, Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2), radius.saturating_sub(1), fill, border);
    }
}

/// The color of the words of a label, heading or paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// As all text.
    Text,
    /// Paler: what matters less.
    Muted,
    /// The accent color.
    Accent,
    /// Red: what went wrong.
    Danger,
}

/// Where text goes in the room it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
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
        Align::Right => rect.x + rect.width - count * w,
    };
    let y = rect.y + (rect.height - h) / 2;
    for (i, c) in text.chars().take(count).enumerate() {
        let code = crate::vga::cp437(c);
        if scale == 2 {
            // Large letters: with their slanted and round strokes smoothed.
            for (row, bits) in large_glyph(code).iter().enumerate() {
                let line: [u32; 2 * GLYPH_WIDTH] = core::array::from_fn(|column| if bits & (0x8000 >> column) != 0 { fg } else { bg });
                canvas.put_row(x + i * w, y + row, &line);
            }
        } else {
            canvas.glyph(x + i * w, y, code, fg, bg, scale);
        }
    }
}

/// A character of the font at twice its size, a row of 16 pixels in each
/// number (the leftmost is bit 15). Not every pixel simply doubled: where
/// a stroke slants or bends, the steps of two pixels become steps of one
/// (the Scale2x rule: a quarter of a pixel takes the color of the two
/// neighbors at its corner when those agree and the ones opposite differ).
pub fn large_glyph(code: u8) -> [u16; 2 * GLYPH_HEIGHT] {
    let font = &FONT[code as usize];
    // Beyond the character's edge: as at the edge, so that what touches it (a line, a block) stays whole.
    let ink = |x: isize, y: isize| font[y.clamp(0, GLYPH_HEIGHT as isize - 1) as usize] & (0x80 >> x.clamp(0, GLYPH_WIDTH as isize - 1)) != 0;
    let mut rows = [0u16; 2 * GLYPH_HEIGHT];
    for y in 0..GLYPH_HEIGHT as isize {
        for x in 0..GLYPH_WIDTH as isize {
            let (here, up, down, left, right) = (ink(x, y), ink(x, y - 1), ink(x, y + 1), ink(x - 1, y), ink(x + 1, y));
            let quarters = [
                if left == up && left != down && up != right { up } else { here },
                if up == right && up != left && right != down { right } else { here },
                if down == left && down != right && left != up { left } else { here },
                if right == down && right != up && down != left { down } else { here },
            ];
            for (i, on) in quarters.into_iter().enumerate() {
                if on {
                    rows[2 * y as usize + i / 2] |= 0x8000 >> (2 * x as usize + i % 2);
                }
            }
        }
    }
    rows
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
/// A widget that shrinks with its window keeps at least this much each way.
const MIN_SIDE: usize = 32;
/// The round handle of a slider.
const KNOB: usize = 16;
/// Between a text field's edge and its text, and the most characters it holds.
const FIELD_PAD: usize = 8;
pub const MAX_FIELD: usize = 256;
/// Between two swatches.
const SWATCH_GAP: usize = 6;
/// The width of the minus and of the plus of a stepper.
const STEP: usize = 30;
/// How long the pointer rests on a widget before its tip shows
/// (milliseconds), and the most characters of a tip.
pub const TIP_DELAY: u64 = 600;
pub const MAX_TIP: usize = 60;
/// From one star of a rating to the next (a star and the room after it),
/// and how many stars a rating shows at most.
const STAR_STEP: usize = symbols::SIZE + 6;
pub const MAX_STARS: u32 = 10;
/// Two clicks on a line of a list no further apart are a double click
/// (milliseconds, by the time `tick` was told).
pub const DOUBLE_CLICK: u64 = 400;
/// How long the light of a busy sign stays on one dot (milliseconds).
pub const BUSY_STEP: u64 = 120;
/// How long a notice shows (milliseconds).
pub const NOTICE_TIME: u64 = 2500;
/// A text area: the height of a row, the room above and under its rows,
/// and the most characters it holds.
const AREA_ROW: usize = GLYPH_HEIGHT + 2;
const AREA_PAD: usize = 6;
pub const MAX_AREA: usize = 4000;
/// The height of a row of a list, the room around its rows, and the width
/// of the strip at its right where the bar is.
const ROW: usize = 24;
/// A sidebar's row, and the room between two.
const SIDE_ROW: usize = 34;
const SIDE_GAP: usize = 4;
/// The room between a sidebar's edges and its rows.
const SIDE_PAD: usize = 12;
const LIST_PAD: usize = 3;
const LIST_BAR: usize = 10;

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
    /// One of a few choices of which exactly one is on: a round box with
    /// a dot, and its text. Turning one on turns off the others of the
    /// form with the same `group`.
    Radio { on: bool, group: u8 },
    /// The same choice as a check box, shown as a switch.
    Switch { on: bool },
    Slider { value: u32, max: u32 },
    /// A whole number from 0 to `max` between a minus and a plus to click:
    /// one less, one more.
    /// A button that stays down while it is on.
    Toggle { on: bool },
    Stepper { value: u32, max: u32 },
    /// `max` stars in a row (10 at most show), `value` of them lit.
    Rating { value: u32, max: u32 },
    /// How far something is: filled up to `value` of `max`.
    Progress { value: u32, max: u32 },
    /// One line of text to type in (the widget's `text`); the cursor is
    /// before the character with this number.
    Field { cursor: usize },
    /// Lines of text to type in (the widget's `text`, '\n' between the
    /// lines); the cursor is before the character with this number, and
    /// `top` is the first row shown (the cursor's row is shown whatever it says).
    Area { cursor: usize, top: usize },
    /// The widget's `items` in rows: the chosen one, and the first shown.
    List { chosen: usize, top: usize },
    /// The widget's `items` as names in a row, one of them chosen.
    Tabs { chosen: usize },
    /// One of the widget's `items`, shown like a button; pressed, it opens
    /// them all in a menu below it.
    Select { chosen: usize },
    /// The widget's `text` in as many rows as it needs and its place has:
    /// a row ends after the last word that fits, and at a new line.
    Paragraph,
    /// The widget's text in a box with a bar of color at its left, in rows
    /// like a paragraph. Nothing to click.
    Note,
    /// The keys named in the widget's text, each as a cap. Nothing to click.
    Keys,
    /// How full something is: a bar that warns as it fills. Nothing to click.
    Meter { value: u32, max: u32 },
    /// A disc with the first letters of the widget's text, a name.
    /// Nothing to click.
    Avatar,
    /// The widget's `items` as the way to where one is, the last: a click
    /// on one before it goes back there. For the mouse only.
    Crumbs,
    /// The widget's `items`, a whole number each, as a line from left to
    /// right. Nothing to click.
    Trend,
    /// A ring of dots with a light going round: wait. Nothing to click.
    Busy,
    /// The widget's `items` side by side in one frame, each as wide as
    /// the others; one of them is chosen.
    Segments { chosen: usize },
    /// The widget's `items` one under the other, each a row to click; one
    /// of them is chosen: the places of a program, at the window's left.
    Sidebar { chosen: usize },
    /// The widget's `text` in a pill in the accent color, as wide as the
    /// text needs; nothing when there is no text. Nothing to click.
    Badge,
    /// Words to click, in the accent color (`Event::Clicked`).
    Link,
    /// The widget's `items` as bars: each a name, a tab and a whole number.
    /// Nothing to click.
    Chart,
    /// A frame around other widgets, with the widget's `text` as its name
    /// in the top edge (none: a plain frame). It is not filled.
    Panel,
    /// A surface of its own under other widgets: lighter than the window,
    /// round at its corners. Widgets added after it that lie inside it are
    /// drawn on it. Nothing to click.
    Card,
    /// A thin line through the middle of its rectangle: across it, or down
    /// when the rectangle is higher than it is wide.
    Line,
    /// The widget's `colors` as squares in a row, one of them chosen.
    Swatches { chosen: usize },
    /// A menu bar: the widget's `items` are its titles, `menus` the
    /// entries of each; `shown` is the title whose menu is open (while
    /// the form has this widget open), or the one the keys are at.
    Menus { shown: usize },
    /// The widget's `picture`, as large as fits in its rectangle (its
    /// shape kept), in the middle.
    Picture,
    /// The widget's `icon`, in the middle of its rectangle (twice as large
    /// with room for it).
    Icon,
}

/// What a widget does with the room a window has more (or less) than the
/// form was laid out for. Nothing set: it stays where it is, as large as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Anchor {
    /// It keeps its distance to the window's right edge (it moves).
    pub right: bool,
    /// It keeps its distance to the window's bottom edge.
    pub bottom: bool,
    /// It gets wider with the window.
    pub wide: bool,
    /// It gets taller with the window.
    pub tall: bool,
}

/// Pixels for a `Kind::Picture`: 0xRRGGBB, line by line.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

pub struct Widget {
    /// Where it is now, in the window as it was last drawn.
    pub rect: Rect,
    /// Where it is in a window of the size the form was laid out for.
    design: Rect,
    anchor: Anchor,
    pub text: String,
    pub kind: Kind,
    /// The lines of a list, the names of tabs.
    pub items: Vec<String>,
    /// The symbols before a sidebar's places (none, or fewer: those rows have none).
    pub marks: Vec<Option<Symbol>>,
    /// The symbol before a button's text, or the one an `Icon` shows.
    pub icon: Option<Symbol>,
    /// What a `Picture` shows.
    pub picture: Option<Picture>,
    /// A few words about it, for when the pointer rests on it (`set_tip`).
    pub tip: String,
    /// Of a label or a heading: where in its place the words stand (`set_align`).
    pub align: Align,
    /// Of a label, heading or paragraph: the color of its words (`set_ink`).
    pub ink: Ink,
    /// Of a button: it warns, in red (`set_danger`).
    pub danger: bool,
    /// Of a field: pale words in it while it is empty (`set_hint`).
    pub hint: String,
    /// Of a field: what is typed shows as stars (`set_secret`).
    pub secret: bool,
    /// Of a list that is a table: each column's name and its width in
    /// pixels (the last one takes the room that is left).
    pub columns: Vec<(String, usize)>,
    /// Of a table: the column its lines are in the order of, and whether
    /// that is from large to small (`set_sorted`): an arrow after its name.
    pub sorted: Option<(usize, bool)>,
    /// Of swatches: the colors (0xRRGGBB).
    pub colors: Vec<u32>,
    /// Of a menu bar: the entries under each title.
    pub menus: Vec<Vec<String>>,
    /// Hidden widgets are not drawn and take no clicks or keys (the pages
    /// of tabs that are not chosen).
    pub visible: bool,
    /// Switched off: drawn pale, and the pointer and keys pass it by.
    pub enabled: bool,
}

impl Widget {
    /// Can it be clicked?
    fn active(&self) -> bool {
        self.enabled && self.visible && !matches!(self.kind, Kind::Label | Kind::Heading | Kind::Progress { .. } | Kind::Icon | Kind::Panel | Kind::Card | Kind::Line | Kind::Chart | Kind::Badge | Kind::Busy | Kind::Paragraph | Kind::Trend | Kind::Avatar | Kind::Meter { .. } | Kind::Keys | Kind::Note)
    }

    /// Can it get the keys (Tab stops at it)?
    fn takes_keys(&self) -> bool {
        self.active() && !matches!(self.kind, Kind::Picture | Kind::Crumbs)
    }

    /// Where a picture's pixels are shown: as large as fits, in the middle.
    fn picture_place(&self) -> Option<Rect> {
        let p = self.picture.as_ref().filter(|p| p.width > 0 && p.height > 0 && p.pixels.len() >= p.width * p.height)?;
        let r = self.rect;
        let (mut w, mut h) = (r.width, p.height * r.width / p.width);
        if h > r.height {
            (w, h) = (p.width * r.height / p.height, r.height);
        }
        (w > 0 && h > 0).then(|| Rect::new(r.x + (r.width - w) / 2, r.y + (r.height - h) / 2, w, h))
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
    /// The text of a field was changed by typing.
    Edited(usize),
    /// Enter in a text field: the line is done.
    Submitted(usize),
    /// Another line of a list or another tab was chosen (its place in `items`).
    Chosen(usize, usize),
    /// The button is down on a picture, on this pixel of it (beside the
    /// picture: the nearest); true: it went down just now, false: it was
    /// dragged there.
    Pointed(usize, usize, usize, bool),
    /// The name of a column of a table was clicked (its place among the columns).
    Header(usize, usize),
    /// An entry of a menu bar was picked: the widget, the menu (its place
    /// among the titles) and the entry (its place in that menu).
    Picked(usize, usize, usize),
    /// The question of `Form::ask` was answered with this button (its place
    /// among the buttons; Esc is the first).
    Answered(usize),
}

/// A question over the form, see `Form::ask`.
struct Dialog {
    title: String,
    lines: Vec<String>,
    buttons: Vec<String>,
    /// The button under the pointer, the one held, and the one Enter presses.
    hover: Option<usize>,
    pressed: Option<usize>,
    focus: usize,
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
    /// The row of a list or the tab under the pointer: (the widget, the place in its `items`).
    hover_row: Option<(usize, usize)>,
    /// The button went down on a list's bar: it is being dragged.
    scrolling: bool,
    /// The pixel of a picture last told to the program.
    pointed: Option<(usize, usize)>,
    /// The select whose menu is open.
    open: Option<usize>,
    /// The question being asked.
    dialog: Option<Dialog>,
    /// The size of the picture the form was last drawn on (the question
    /// lies in its middle), and the size its widgets were placed for.
    size: (usize, usize),
    design: (usize, usize),
    /// The most the widgets give in a narrow window, and take in a wide one.
    reach: Option<(usize, usize)>,
    /// A widget was added or anchored since the widgets were last placed.
    stale: bool,
    /// The form has the system's theme and changes with it: the number of
    /// the one it has (see `SYSTEM`). None: a theme of its own.
    follows: Option<u64>,
    /// Was the button down at the last `pointer`?
    down: bool,
    /// The keys were used last, not the mouse: only then is there a line
    /// around the widget that has the keys.
    by_keys: bool,
    /// Where the pointer is; it moved since the last `tick`; since when
    /// (`tick`'s time) it rests.
    pointer_at: (usize, usize),
    moved: bool,
    rested: u64,
    /// The widget whose tip shows, and the one that shows none until the
    /// pointer has left it (it was pressed, or a key was).
    tip: Option<usize>,
    quiet: Option<usize>,
    /// The line of a list that was clicked last, and when (by `clock`):
    /// one more click on it in time is a double click.
    clicked: Option<(usize, usize, u64)>,
    /// The time of the last `tick`: where the light of a busy sign is.
    clock: u64,
    /// The notice that shows, and until when (`None`: from the next `tick` on).
    notice: Option<(String, Option<u64>)>,
    /// Something looks different since the last `take_dirty`.
    dirty: bool,
}

impl Form {
    pub fn new(theme: Theme) -> Form {
        Form { theme, widgets: Vec::new(), hover: None, pressed: None, focus: None, hover_row: None, scrolling: false, pointed: None, open: None, dialog: None, size: (640, 400), design: (640, 400), reach: None, stale: false, follows: None, down: false, by_keys: true, pointer_at: (0, 0), moved: false, rested: 0, tip: None, quiet: None, clicked: None, clock: 0, notice: None, dirty: true }
    }

    /// A form in the system's theme, which changes when that does (at the
    /// next `tick`), until `set_theme` gives it one of its own.
    pub fn of_system() -> Form {
        let mut form = Form::new(LIGHT);
        form.follow_system();
        form
    }

    /// Take the system's theme (again), and keep following it.
    pub fn follow_system(&mut self) {
        let (theme, number) = *SYSTEM.get();
        self.dirty |= self.theme != theme;
        (self.theme, self.follows) = (theme, Some(number));
    }

    /// One more widget; returns its number.
    pub fn add(&mut self, rect: Rect, text: &str, kind: Kind) -> usize {
        self.stale = true;
        self.widgets.push(Widget { rect, design: rect, anchor: Anchor::default(), text: String::from(text), kind, items: Vec::new(), marks: Vec::new(), icon: None, picture: None, tip: String::new(), align: Align::Left, ink: Ink::Text, danger: false, hint: String::new(), secret: false, columns: Vec::new(), sorted: None, colors: Vec::new(), menus: Vec::new(), visible: true, enabled: true });
        self.dirty = true;
        self.widgets.len() - 1
    }

    /// The size of the window the widgets' places are meant for.
    pub fn set_design(&mut self, width: usize, height: usize) {
        (self.design, self.stale, self.dirty) = ((width, height), true, true);
    }

    /// How far the widgets follow the window's width. In a wider window
    /// they take at most `more` pixels more: rows of a name at the left
    /// and a switch at the right are hard to read across a whole screen.
    /// In a narrower one they give at most `less`: below that the form is
    /// cut off at the right instead (what is at the right of a row would
    /// come over what is at its left).
    pub fn set_reach(&mut self, less: usize, more: usize) {
        (self.reach, self.stale, self.dirty) = (Some((less, more)), true, true);
    }

    /// What a widget does in a larger window.
    pub fn set_anchor(&mut self, id: usize, anchor: Anchor) {
        if let Some(widget) = self.widgets.get_mut(id) {
            widget.anchor = anchor;
            (self.stale, self.dirty) = (true, true);
        }
    }

    /// Place every widget for a window of this size.
    pub fn resize(&mut self, width: usize, height: usize) {
        if !self.stale && self.size == (width, height) {
            return;
        }
        (self.size, self.stale) = ((width, height), false);
        // How much more room there is, or less: but no less than half the
        // form's own size, below which it is cut off instead.
        let more = |now: usize, design: usize| (now as i64 - design as i64).max(-(design as i64 / 2));
        let (more_w, more_h) = (more(width, self.design.0), more(height, self.design.1));
        let more_w = self.reach.map_or(more_w, |(less, most)| more_w.clamp(-(less as i64), most as i64));
        // A widget does not leave the window at the left or top, nor shrink to nothing.
        let moved = |at: usize, by: i64, anchored: bool| if anchored { (at as i64 + by).max(0) as usize } else { at };
        let sized = |size: usize, by: i64, anchored: bool| if anchored { (size as i64 + by).max(MIN_SIDE.min(size) as i64) as usize } else { size };
        for widget in &mut self.widgets {
            let (d, a) = (widget.design, widget.anchor);
            widget.rect = Rect::new(moved(d.x, more_w, a.right), moved(d.y, more_h, a.bottom), sized(d.width, more_w, a.wide), sized(d.height, more_h, a.tall));
            // A list that got taller may show its last lines without scrolling.
            if let Kind::List { chosen, top } = widget.kind {
                let rows = Self::list_rows(widget);
                widget.kind = Kind::List { chosen, top: top.min(widget.items.len().saturating_sub(rows)) };
            }
        }
        (self.hover, self.hover_row) = (None, None);
    }

    /// A list with these lines, the first one chosen; returns its number.
    pub fn add_list(&mut self, rect: Rect, items: &[&str]) -> usize {
        let id = self.add(rect, "", Kind::List { chosen: 0, top: 0 });
        self.widgets[id].items = items.iter().map(|item| String::from(*item)).collect();
        id
    }

    /// Tabs with these names, the first one chosen; returns their number.
    pub fn add_tabs(&mut self, rect: Rect, names: &[&str]) -> usize {
        let id = self.add(rect, "", Kind::Tabs { chosen: 0 });
        self.widgets[id].items = names.iter().map(|name| String::from(*name)).collect();
        id
    }

    /// A select with these choices, the first one chosen; returns its number.
    pub fn add_select(&mut self, rect: Rect, choices: &[&str]) -> usize {
        let id = self.add(rect, "", Kind::Select { chosen: 0 });
        self.widgets[id].items = choices.iter().map(|choice| String::from(*choice)).collect();
        id
    }

    /// Makes a list a table: the names of its columns and their widths in
    /// pixels (the last one takes what is left). A line's cells have a tab
    /// between them. No columns: a list again.
    pub fn set_columns(&mut self, id: usize, columns: &[(&str, usize)]) {
        let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::List { .. })) else { return };
        widget.columns = columns.iter().map(|(name, width)| (String::from(*name), *width)).collect();
        (self.stale, self.dirty) = (true, true);
    }

    /// Colors to choose one from (0xRRGGBB), the first one chosen; returns
    /// the widget's number. Each is a square as high as the rectangle.
    pub fn add_swatches(&mut self, rect: Rect, colors: &[u32]) -> usize {
        let id = self.add(rect, "", Kind::Swatches { chosen: 0 });
        self.widgets[id].colors = colors.to_vec();
        id
    }

    /// The color that is chosen of swatches (none: not swatches, or without colors).
    pub fn color(&self, id: usize) -> Option<u32> {
        let widget = self.widgets.get(id)?;
        let Kind::Swatches { chosen } = widget.kind else { return None };
        widget.colors.get(chosen).copied()
    }

    /// Where each swatch is: squares side by side, 6 pixels between them.
    fn swatch_rects(w: &Widget) -> Vec<Rect> {
        let side = w.rect.height;
        (0..w.colors.len()).map(|i| Rect::new(w.rect.x + i * (side + SWATCH_GAP), w.rect.y, side, side)).collect()
    }

    /// Choose a swatch (the last one, for a number too large).
    fn choose_swatch(&mut self, id: usize, swatch: usize) -> Option<Event> {
        let w = self.widgets.get_mut(id)?;
        let Kind::Swatches { chosen } = w.kind else { return None };
        let swatch = swatch.min(w.colors.len().checked_sub(1)?);
        w.kind = Kind::Swatches { chosen: swatch };
        self.dirty |= swatch != chosen;
        (swatch != chosen).then_some(Event::Chosen(id, swatch))
    }

    /// Says which column a table's lines are in the order of (true: from
    /// large to small), or none: an arrow after that column's name shows
    /// it. The program puts the lines in order itself.
    pub fn set_sorted(&mut self, id: usize, sorted: Option<(usize, bool)>) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| w.sorted != sorted) {
            (widget.sorted, self.dirty) = (sorted, true);
        }
    }

    /// A menu bar: titles, each with the entries of its menu ("-": a line
    /// between entries); returns its number.
    pub fn add_menus(&mut self, rect: Rect, menus: &[(&str, &[&str])]) -> usize {
        let id = self.add(rect, "", Kind::Menus { shown: 0 });
        self.set_menus(id, menus.iter().map(|(title, entries)| (String::from(*title), entries.iter().map(|entry| String::from(*entry)).collect())).collect());
        id
    }

    /// Other titles and entries for a menu bar (its menu closes).
    pub fn set_menus(&mut self, id: usize, menus: Vec<(String, Vec<String>)>) {
        let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::Menus { .. })) else { return };
        (widget.items, widget.menus) = menus.into_iter().unzip();
        widget.kind = Kind::Menus { shown: 0 };
        if self.open == Some(id) {
            (self.open, self.hover_row) = (None, None);
        }
        self.dirty = true;
    }

    /// Ask a question over the form: a title, text (lines parted by '\n')
    /// and buttons, of which the last is the one Enter presses at first.
    /// `Event::Answered` tells which one it was; Esc is the first. Until
    /// then nothing else in the form takes clicks or keys.
    pub fn ask(&mut self, title: &str, text: &str, buttons: &[&str]) {
        if buttons.is_empty() {
            return;
        }
        self.open = None;
        (self.hover, self.pressed, self.hover_row, self.scrolling) = (None, None, None, false);
        self.dialog = Some(Dialog {
            title: String::from(title),
            lines: text.lines().map(String::from).collect(),
            buttons: buttons.iter().map(|button| String::from(*button)).collect(),
            hover: None,
            pressed: None,
            focus: buttons.len() - 1,
        });
        self.dirty = true;
    }

    /// Is a menu open or a question asked? (Then Esc is for the form.)
    pub fn popup(&self) -> bool {
        self.open.is_some() || self.dialog.is_some()
    }

    /// A symbol as a widget; returns its number.
    pub fn add_icon(&mut self, rect: Rect, symbol: Symbol) -> usize {
        let id = self.add(rect, "", Kind::Icon);
        self.widgets[id].icon = Some(symbol);
        id
    }

    /// A place for a picture; returns its number. It shows nothing until
    /// `set_picture`.
    pub fn add_picture(&mut self, rect: Rect) -> usize {
        self.add(rect, "", Kind::Picture)
    }

    /// The pixels a picture shows: `width` x `height` of 0xRRGGBB, line by
    /// line. False (and nothing changes): not a picture, or too few pixels.
    pub fn set_picture(&mut self, id: usize, width: usize, height: usize, pixels: Vec<u32>) -> bool {
        let Some(widget) = self.widgets.get_mut(id).filter(|w| w.kind == Kind::Picture) else { return false };
        if width == 0 || height == 0 || width.checked_mul(height).is_none_or(|count| pixels.len() < count) {
            return false;
        }
        widget.picture = Some(Picture { width, height, pixels });
        self.dirty = true;
        true
    }

    /// A few words about a widget (60 characters at most; none: no tip),
    /// shown when the pointer rests on it. Only for what can be clicked.
    pub fn set_tip(&mut self, id: usize, tip: &str) {
        if let Some(widget) = self.widgets.get_mut(id) {
            widget.tip = tip.chars().filter(|c| !c.is_control()).take(MAX_TIP).collect();
            if self.tip == Some(id) {
                (self.tip, self.dirty) = (None, true);
            }
        }
    }

    /// The widget whose tip shows now.
    pub fn tip(&self) -> Option<usize> {
        self.tip
    }

    /// A few words in the bottom right corner of the window (60 characters
    /// at most) that go by themselves after `NOTICE_TIME`, counted from the next
    /// `tick`; another notice takes its place. "": none any more.
    pub fn notice(&mut self, words: &str) {
        let words: String = words.chars().filter(|c| !c.is_control()).take(MAX_TIP).collect();
        self.notice = (!words.is_empty()).then_some((words, None));
        self.dirty = true;
    }

    /// The notice that shows now.
    pub fn noticed(&self) -> Option<&str> {
        self.notice.as_ref().map(|(words, _)| words.as_str())
    }

    /// What time it is (milliseconds, from any start): shows the tip of
    /// the widget the pointer has rested on for `TIP_DELAY`, and takes
    /// away a notice whose time is up. Gives the time at which it wants to
    /// be told again; `None`: not before the next `pointer` or `key`.
    pub fn tick(&mut self, now: u64) -> Option<u64> {
        // The system has another theme: so does a form that follows it.
        if self.follows.is_some_and(|number| number != SYSTEM.get().1) {
            self.follow_system();
        }
        let notice_due = match &mut self.notice {
            Some((_, until)) if until.is_some_and(|until| now >= until) => {
                (self.notice, self.dirty) = (None, true);
                None
            }
            Some((_, until)) => Some(*until.get_or_insert(now.saturating_add(NOTICE_TIME))),
            None => None,
        };
        let tip_due = self.tick_tip(now);
        // A busy sign in sight: its light is one dot further every `BUSY_STEP`.
        let busy_due = self.widgets.iter().any(|w| w.visible && w.kind == Kind::Busy).then(|| {
            self.dirty |= now / BUSY_STEP != self.clock / BUSY_STEP;
            (now / BUSY_STEP + 1).saturating_mul(BUSY_STEP)
        });
        self.clock = now;
        [notice_due, tip_due, busy_due].into_iter().flatten().min()
    }

    fn tick_tip(&mut self, now: u64) -> Option<u64> {
        if self.moved {
            (self.moved, self.rested) = (false, now);
        }
        let id = self.hover.filter(|id| !self.down && self.tip.is_none() && self.quiet != Some(*id) && !self.popup() && !self.widgets[*id].tip.is_empty())?;
        let due = self.rested.saturating_add(TIP_DELAY);
        if now < due {
            return Some(due);
        }
        (self.tip, self.dirty) = (Some(id), true);
        None
    }

    /// No tip shows any more (if one did).
    fn hide_tip(&mut self) {
        self.dirty |= self.tip.take().is_some();
    }

    /// The symbol on a button (before its text), or of an `Icon`.
    /// The symbols before a sidebar's places, in their order (None: that
    /// place has none).
    pub fn set_marks(&mut self, id: usize, marks: Vec<Option<Symbol>>) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::Sidebar { .. }) && w.marks != marks) {
            widget.marks = marks;
            self.dirty = true;
        }
    }

    pub fn set_icon(&mut self, id: usize, symbol: Option<Symbol>) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| w.icon != symbol) {
            widget.icon = symbol;
            self.dirty = true;
        }
    }

    /// Show or hide a widget.
    pub fn set_visible(&mut self, id: usize, visible: bool) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| w.visible != visible) {
            widget.visible = visible;
            self.dirty = true;
            if !visible {
                self.forget(id);
            }
        }
    }

    /// The widget takes no part any more: the pointer and the keys let go of it.
    fn forget(&mut self, id: usize) {
        for state in [&mut self.hover, &mut self.pressed, &mut self.focus] {
            if *state == Some(id) {
                *state = None;
            }
        }
        if self.hover_row.is_some_and(|(widget, _)| widget == id) {
            self.hover_row = None;
        }
        if self.open == Some(id) {
            self.open = None;
        }
    }

    /// Other lines for a list, names for tabs or choices for a select; the
    /// first is chosen.
    pub fn set_items(&mut self, id: usize, items: Vec<String>) {
        if let Some(widget) = self.widgets.get_mut(id) {
            widget.kind = match widget.kind {
                Kind::List { .. } => Kind::List { chosen: 0, top: 0 },
                Kind::Tabs { .. } => Kind::Tabs { chosen: 0 },
                Kind::Segments { .. } => Kind::Segments { chosen: 0 },
                Kind::Sidebar { .. } => Kind::Sidebar { chosen: 0 },
                Kind::Select { .. } => Kind::Select { chosen: 0 },
                Kind::Chart => Kind::Chart,
                Kind::Trend => Kind::Trend,
                Kind::Crumbs => Kind::Crumbs,
                _ => return,
            };
            widget.items = items;
            self.hover_row = None;
            self.dirty = true;
        }
    }

    pub fn widget(&self, id: usize) -> Option<&Widget> {
        self.widgets.get(id)
    }

    /// Is a text field getting the keys? (Then a letter is no shortcut.)
    pub fn typing(&self) -> bool {
        self.focus.is_some_and(|id| matches!(self.widgets[id].kind, Kind::Field { .. } | Kind::Area { .. }))
    }

    /// A slider's or progress bar's value; 1 for a box or switch that is on.
    pub fn value(&self, id: usize) -> u32 {
        match self.widgets.get(id).map(|w| w.kind) {
            Some(Kind::Slider { value, .. } | Kind::Progress { value, .. } | Kind::Meter { value, .. } | Kind::Stepper { value, .. } | Kind::Rating { value, .. }) => value,
            Some(Kind::Checkbox { on } | Kind::Switch { on } | Kind::Toggle { on } | Kind::Radio { on, .. }) => on as u32,
            Some(Kind::List { chosen, .. } | Kind::Tabs { chosen } | Kind::Select { chosen } | Kind::Swatches { chosen } | Kind::Segments { chosen } | Kind::Sidebar { chosen }) => chosen as u32,
            _ => 0,
        }
    }

    /// Set it (no event follows: the program knows). More than a slider's
    /// `max` becomes `max`; a box or switch is on for anything but 0.
    pub fn set_value(&mut self, id: usize, new: u32) {
        if matches!(self.widgets.get(id).map(|w| w.kind), Some(Kind::List { .. })) {
            self.choose(id, new as usize);
            return;
        }
        if matches!(self.widgets.get(id).map(|w| w.kind), Some(Kind::Tabs { .. } | Kind::Select { .. } | Kind::Segments { .. } | Kind::Sidebar { .. })) {
            self.choose_tab(id, new as usize);
            return;
        }
        if matches!(self.widgets.get(id).map(|w| w.kind), Some(Kind::Swatches { .. })) {
            self.choose_swatch(id, new as usize);
            return;
        }
        if let Some(Kind::Radio { on, group }) = self.widgets.get(id).map(|w| w.kind) {
            if new != 0 {
                self.turn_on(id, group);
            } else if on {
                (self.widgets[id].kind, self.dirty) = (Kind::Radio { on: false, group }, true);
            }
            return;
        }
        let Some(widget) = self.widgets.get_mut(id) else { return };
        let before = widget.kind;
        match &mut widget.kind {
            Kind::Slider { value, max } | Kind::Progress { value, max } | Kind::Meter { value, max } | Kind::Stepper { value, max } | Kind::Rating { value, max } => *value = new.min(*max),
            Kind::Checkbox { on } | Kind::Switch { on } | Kind::Toggle { on } => *on = new != 0,
            _ => {}
        }
        self.dirty |= widget.kind != before;
    }

    pub fn set_text(&mut self, id: usize, text: &str) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| w.text != text) {
            widget.text = String::from(text);
            match &mut widget.kind {
                Kind::Field { cursor } => *cursor = text.chars().count(),
                Kind::Area { cursor, top } => (*cursor, *top) = (0, 0),
                _ => {}
            }
            self.dirty = true;
        }
    }

    /// Where the words of a label or a heading stand in its place: at the
    /// left (as they do without this), in the middle or at the right.
    /// Other widgets place their own words: for them nothing changes.
    pub fn set_align(&mut self, id: usize, align: Align) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::Label | Kind::Heading) && w.align != align) {
            widget.align = align;
            self.dirty = true;
        }
    }

    /// The color of the words of a label, a heading or a paragraph: as all
    /// text (without this), paler, the accent color, or red. Other widgets
    /// color their own words: for them nothing changes.
    pub fn set_ink(&mut self, id: usize, ink: Ink) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::Label | Kind::Heading | Kind::Paragraph | Kind::Note) && w.ink != ink) {
            widget.ink = ink;
            self.dirty = true;
        }
    }

    /// A button that warns: red words in a red frame (all red, if it is
    /// the primary one), for what cannot be taken back. Only a button can.
    pub fn set_danger(&mut self, id: usize, danger: bool) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::Button { .. }) && w.danger != danger) {
            widget.danger = danger;
            self.dirty = true;
        }
    }

    /// Pale words in a field for as long as it is empty, that say what to
    /// type there (60 characters at most; "": none). Only a field has one.
    pub fn set_hint(&mut self, id: usize, hint: &str) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::Field { .. })) {
            widget.hint = hint.chars().filter(|c| !c.is_control()).take(MAX_TIP).collect();
            self.dirty = true;
        }
    }

    /// A field for a password: every letter shows as a star. Only a field
    /// can be: for other widgets nothing changes.
    pub fn set_secret(&mut self, id: usize, secret: bool) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| matches!(w.kind, Kind::Field { .. }) && w.secret != secret) {
            widget.secret = secret;
            self.dirty = true;
        }
    }

    pub fn set_enabled(&mut self, id: usize, enabled: bool) {
        if let Some(widget) = self.widgets.get_mut(id).filter(|w| w.enabled != enabled) {
            widget.enabled = enabled;
            self.dirty = true;
            if !enabled {
                self.forget(id);
            }
        }
    }

    /// The colors it is drawn in now.
    pub fn theme(&self) -> Theme {
        self.theme
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.dirty |= self.theme != theme;
        (self.theme, self.follows) = (theme, None);
    }

    /// The widget the keys go to.
    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// Send the keys to this widget, if it can take them.
    pub fn set_focus(&mut self, id: usize) {
        if self.widgets.get(id).is_some_and(Widget::takes_keys) {
            self.dirty |= self.focus != Some(id);
            self.focus = Some(id);
        }
    }

    /// The form must be drawn again (its window has another size).
    pub fn touch(&mut self) {
        self.dirty = true;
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
        let (Kind::Slider { value, max } | Kind::Stepper { value, max } | Kind::Rating { value, max }) = &mut self.widgets[id].kind else { return None };
        let to = to.min(*max);
        if *value == to {
            return None;
        }
        *value = to;
        Some(Event::Changed(id, to))
    }

    /// How many characters of a field show, and the first of them: so that
    /// the cursor is in view.
    fn field_view(rect: &Rect, cursor: usize) -> (usize, usize) {
        let fits = (rect.width.saturating_sub(2 * FIELD_PAD) / GLYPH_WIDTH).max(1);
        ((cursor + 1).saturating_sub(fits), fits)
    }

    /// How many characters fit in a row of a text area, and how many rows it shows.
    fn area_room(rect: &Rect) -> (usize, usize) {
        ((rect.width.saturating_sub(2 * FIELD_PAD + LIST_BAR) / GLYPH_WIDTH).max(1), (rect.height.saturating_sub(2 * AREA_PAD) / AREA_ROW).max(1))
    }

    /// The rows of a text in an area that wide: for each its first
    /// character and how many it has. A line longer than the area goes on
    /// in the next row, after the last space that fits (the space stays
    /// at the end of its row), or cut in a word that is longer than a row;
    /// there is always one row.
    fn area_rows(chars: &[char], columns: usize) -> Vec<(usize, usize)> {
        let mut rows = Vec::new();
        let mut start = 0;
        loop {
            let end = chars[start..].iter().position(|c| *c == '\n').map_or(chars.len(), |n| start + n);
            let mut at = start;
            loop {
                let mut count = (end - at).min(columns);
                if at + count < end {
                    count = chars[at..at + count].iter().rposition(|c| *c == ' ').map_or(count, |space| space + 1);
                }
                rows.push((at, count));
                at += count;
                if at >= end {
                    break;
                }
            }
            if end >= chars.len() {
                return rows;
            }
            start = end + 1;
        }
    }

    /// The row the cursor is in: the last one that starts at or before it.
    fn area_row(rows: &[(usize, usize)], cursor: usize) -> usize {
        rows.iter().rposition(|(start, _)| *start <= cursor).unwrap_or(0)
    }

    /// The last place for the cursor in a row: after its last character,
    /// or before it when the line goes on in the next row (after it is
    /// that row's first place).
    fn area_row_end(rows: &[(usize, usize)], row: usize) -> usize {
        let (start, count) = rows[row];
        let goes_on = rows.get(row + 1).is_some_and(|next| next.0 == start + count);
        start + if goes_on { count.saturating_sub(1) } else { count }
    }

    /// The first row to show: as it was, unless the cursor's row would be
    /// out of view, or there would be empty rows under the last one.
    fn area_top(top: usize, row: usize, shown: usize, rows: usize) -> usize {
        let top = top.min(rows.saturating_sub(shown));
        if row < top { row } else if row >= top + shown { row + 1 - shown } else { top }
    }

    /// How many rows a list of this size shows.
    fn list_rows(w: &Widget) -> usize {
        (w.rect.height.saturating_sub(2 * LIST_PAD + Self::list_head(w)) / ROW).max(1)
    }

    /// The height of the row of column names above a table's lines.
    fn list_head(w: &Widget) -> usize {
        if w.columns.is_empty() { 0 } else { ROW }
    }

    /// Where each column of a table is: from where, and how wide (the
    /// last one up to `width`, the room of a row).
    fn columns_at(w: &Widget, width: usize) -> Vec<(usize, usize)> {
        let mut x = 0;
        let last = w.columns.len().saturating_sub(1);
        w.columns.iter().enumerate().map(|(i, (_, wide))| {
            let wide = if i == last { width.saturating_sub(x) } else { (*wide).min(width.saturating_sub(x)) };
            x += wide;
            (x - wide, wide)
        }).collect()
    }

    /// The room of a list's rows: all its width but the edges and the bar.
    fn list_width(w: &Widget) -> usize {
        w.rect.width.saturating_sub(2 * LIST_PAD + if w.items.len() > Self::list_rows(w) { LIST_BAR } else { 0 })
    }

    /// The column whose name is at this place, if it is in the row of names.
    fn header_at(w: &Widget, x: usize, y: usize) -> Option<usize> {
        let (left, top) = (w.rect.x + LIST_PAD, w.rect.y + LIST_PAD);
        if y < top || y >= top + Self::list_head(w) || x < left {
            return None;
        }
        Self::columns_at(w, Self::list_width(w)).iter().position(|(from, wide)| x - left >= *from && x - left < from + wide)
    }

    /// Is this place on the bar of a list that has more lines than rows?
    fn on_list_bar(w: &Widget, x: usize) -> bool {
        w.items.len() > Self::list_rows(w) && x + LIST_BAR + LIST_PAD >= w.rect.x + w.rect.width
    }

    /// The line of a list at this height, if there is one.
    fn list_row(w: &Widget, y: usize) -> Option<usize> {
        let Kind::List { top, .. } = w.kind else { return None };
        let row = y.checked_sub(w.rect.y + LIST_PAD + Self::list_head(w))? / ROW;
        (row < Self::list_rows(w) && top + row < w.items.len()).then_some(top + row)
    }

    /// Choose a line of a list (the last one, for a number too large), and
    /// show it if it was out of view.
    fn choose(&mut self, id: usize, line: usize) -> Option<Event> {
        let w = self.widgets.get_mut(id)?;
        let Kind::List { chosen, top } = w.kind else { return None };
        let rows = Self::list_rows(w);
        let line = line.min(w.items.len().checked_sub(1)?);
        let new_top = top.clamp((line + 1).saturating_sub(rows), line);
        w.kind = Kind::List { chosen: line, top: new_top };
        self.dirty |= (line, new_top) != (chosen, top);
        (line != chosen).then_some(Event::Chosen(id, line))
    }

    /// Where each tab is: its name with 12 pixels at each side, side by side.
    fn tab_rects(w: &Widget) -> Vec<Rect> {
        let mut x = w.rect.x;
        let mut out = Vec::new();
        for name in &w.items {
            let width = name.chars().count() * GLYPH_WIDTH + 24;
            out.push(Rect::new(x, w.rect.y, width, w.rect.height));
            x += width;
        }
        out
    }

    /// The tab at this place, if any.
    fn tab_at(w: &Widget, x: usize) -> Option<usize> {
        if !matches!(w.kind, Kind::Tabs { .. } | Kind::Menus { .. }) {
            return None;
        }
        Self::tab_rects(w).iter().position(|r| x >= r.x && x < r.x + r.width)
    }

    /// Where each crumb is: as wide as its letters, with room for a mark of
    /// three letters between two. When they do not all fit, the first ones
    /// are left out (those have no width).
    fn crumb_rects(w: &Widget) -> Vec<Rect> {
        let wide = |from: usize| w.items[from..].iter().map(|part| part.chars().count() + 3).sum::<usize>().saturating_sub(3) * GLYPH_WIDTH;
        let from = (0..w.items.len()).find(|from| wide(*from) <= w.rect.width).unwrap_or(w.items.len());
        let mut x = w.rect.x;
        w.items.iter().enumerate().map(|(part, name)| {
            let width = if part < from { 0 } else { name.chars().count() * GLYPH_WIDTH };
            let place = Rect::new(x, w.rect.y, width, w.rect.height);
            if part >= from {
                x += width + 3 * GLYPH_WIDTH;
            }
            place
        }).collect()
    }

    /// The crumb to go back to at this place, if any (the last is where one is).
    fn crumb_at(w: &Widget, x: usize) -> Option<usize> {
        Self::crumb_rects(w).iter().position(|r| x >= r.x && x < r.x + r.width).filter(|part| part + 1 < w.items.len())
    }

    /// Where each segment is: the frame in equal parts.
    fn segment_rects(w: &Widget) -> Vec<Rect> {
        let (r, count) = (w.rect, w.items.len());
        (0..count).map(|i| Rect::new(r.x + i * r.width / count, r.y, (i + 1) * r.width / count - i * r.width / count, r.height)).collect()
    }

    /// Where a sidebar's row is: inside its edges, one under the other.
    /// None: not a sidebar, or no room for the whole row.
    fn side_place(w: &Widget, row: usize) -> Option<Rect> {
        let (r, y) = (w.rect, SIDE_PAD + row * (SIDE_ROW + SIDE_GAP));
        (matches!(w.kind, Kind::Sidebar { .. }) && row < w.items.len() && y + SIDE_ROW <= r.height && r.width >= 2 * SIDE_PAD + 32)
            .then(|| Rect::new(r.x + SIDE_PAD, r.y + y, r.width - 2 * SIDE_PAD, SIDE_ROW))
    }

    /// The row of a sidebar at this place, if any (between two rows, or
    /// beside them: none).
    fn side_row(w: &Widget, x: usize, y: usize) -> Option<usize> {
        let row = y.checked_sub(w.rect.y + SIDE_PAD)? / (SIDE_ROW + SIDE_GAP);
        Self::side_place(w, row).filter(|p| x >= p.x && x < p.x + p.width && y >= p.y && y < p.y + p.height).map(|_| row)
    }

    /// Choose a tab, a segment, a row of a sidebar, or a choice of a select (the last one, for a number too large).
    fn choose_tab(&mut self, id: usize, tab: usize) -> Option<Event> {
        let w = self.widgets.get_mut(id)?;
        let (Kind::Tabs { chosen } | Kind::Select { chosen } | Kind::Segments { chosen } | Kind::Sidebar { chosen }) = w.kind else { return None };
        let tab = tab.min(w.items.len().checked_sub(1)?);
        w.kind = match w.kind {
            Kind::Tabs { .. } => Kind::Tabs { chosen: tab },
            Kind::Segments { .. } => Kind::Segments { chosen: tab },
            Kind::Sidebar { .. } => Kind::Sidebar { chosen: tab },
            _ => Kind::Select { chosen: tab },
        };
        self.dirty |= tab != chosen;
        (tab != chosen).then_some(Event::Chosen(id, tab))
    }

    /// Where the menu of a select is: under it, a row for each choice.
    fn menu_rect(w: &Widget) -> Rect {
        Rect::new(w.rect.x, w.rect.y + w.rect.height + 2, w.rect.width, w.items.len() * ROW + 2 * LIST_PAD)
    }

    /// The choice of a select's menu at this place, if any.
    fn menu_row(w: &Widget, x: usize, y: usize) -> Option<usize> {
        let menu = Self::menu_rect(w);
        let row = y.checked_sub(menu.y + LIST_PAD)? / ROW;
        (x >= menu.x && x < menu.x + menu.width && row < w.items.len()).then_some(row)
    }

    /// Where the open menu of a menu bar is: under its title, as wide as
    /// its longest entry, within the window at the right.
    fn bar_menu(&self, w: &Widget, shown: usize) -> Rect {
        let entries = w.menus.get(shown).map_or(&[][..], |entries| entries.as_slice());
        let width = (entries.iter().map(|entry| entry.chars().count()).max().unwrap_or(0) * GLYPH_WIDTH + 2 * LIST_PAD + 36).max(140);
        let x = Self::tab_rects(w).get(shown).map_or(w.rect.x, |title| title.x).min(self.size.0.saturating_sub(width + 2));
        Rect::new(x, w.rect.y + w.rect.height + 1, width, entries.len() * ROW + 2 * LIST_PAD)
    }

    /// The entry of the open menu at this place, if it is one to pick.
    fn bar_entry(&self, w: &Widget, shown: usize, x: usize, y: usize) -> Option<usize> {
        let menu = self.bar_menu(w, shown);
        let row = y.checked_sub(menu.y + LIST_PAD)? / ROW;
        (x >= menu.x && x < menu.x + menu.width && w.menus.get(shown)?.get(row)? != "-").then_some(row)
    }

    /// The next entry to pick after (or before) this one, around the ends; `None`: the menu has none.
    fn bar_step(w: &Widget, shown: usize, from: Option<usize>, forward: bool) -> Option<usize> {
        let entries = w.menus.get(shown)?;
        let count = entries.len();
        let start = match (from, forward) {
            (Some(from), true) => from + 1,
            (Some(from), false) => from + count - 1,
            (None, true) => 0,
            (None, false) => count.checked_sub(1)?,
        };
        (0..count).map(|i| if forward { (start + i) % count } else { (start + count - i) % count }).find(|row| entries[*row] != "-")
    }

    fn close_menu(&mut self) {
        (self.open, self.pressed, self.hover_row, self.dirty) = (None, None, None, true);
    }

    /// The pointer while a menu of a menu bar is open.
    fn bar_pointer(&mut self, id: usize, shown: usize, x: usize, y: usize, first: bool) -> Option<Event> {
        let w = &self.widgets[id];
        let title = (y >= w.rect.y && y < w.rect.y + w.rect.height).then(|| Self::tab_at(w, x)).flatten();
        let entry = self.bar_entry(w, shown, x, y);
        // On another title: that one's menu shows instead.
        if let Some(other) = title.filter(|title| *title != shown) {
            self.widgets[id].kind = Kind::Menus { shown: other };
            (self.hover, self.hover_row, self.dirty) = (None, None, true);
            return None;
        }
        let row = entry.map(|entry| (id, entry));
        self.dirty |= self.hover.is_some() || self.hover_row != row;
        (self.hover, self.hover_row) = (None, row);
        if !first {
            return None;
        }
        // A press closes it: on an entry, that one is picked.
        self.close_menu();
        entry.map(|entry| Event::Picked(id, shown, entry))
    }

    /// A key while a menu of a menu bar is open.
    fn bar_key(&mut self, id: usize, shown: usize, key: Key) -> Option<Event> {
        let w = &self.widgets[id];
        let count = w.items.len().max(1);
        let at = self.hover_row.filter(|(widget, _)| *widget == id).map(|(_, row)| row);
        match key {
            Key::Left | Key::Right => {
                let other = if key == Key::Left { (shown + count - 1) % count } else { (shown + 1) % count };
                let first = Self::bar_step(w, other, None, true);
                self.widgets[id].kind = Kind::Menus { shown: other };
                (self.hover_row, self.dirty) = (first.map(|row| (id, row)), true);
                None
            }
            Key::Up | Key::Down => {
                let row = Self::bar_step(w, shown, at, key == Key::Down);
                (self.hover_row, self.dirty) = (row.map(|row| (id, row)), true);
                None
            }
            Key::Enter | Key::Char(' ') => {
                let row = at?;
                self.close_menu();
                Some(Event::Picked(id, shown, row))
            }
            Key::Escape | Key::Tab => {
                self.close_menu();
                None
            }
            _ => None,
        }
    }

    /// The pointer while a menu is open: it is all there is.
    fn menu_pointer(&mut self, id: usize, x: usize, y: usize, first: bool) -> Option<Event> {
        if let Kind::Menus { shown } = self.widgets[id].kind {
            return self.bar_pointer(id, shown, x, y, first);
        }
        let row = Self::menu_row(&self.widgets[id], x, y);
        let before = (self.hover, self.hover_row);
        (self.hover, self.hover_row) = (None, row.map(|row| (id, row)));
        self.dirty |= before != (self.hover, self.hover_row);
        if !first {
            return None;
        }
        // A press closes it: on a choice, that one is chosen; anywhere
        // else nothing more happens (what lies there is not pressed).
        (self.open, self.pressed, self.hover_row, self.dirty) = (None, None, None, true);
        row.and_then(|row| self.choose_tab(id, row))
    }

    /// Where the question's panel is, and each of its buttons (from the
    /// right: the last one in the corner).
    fn dialog_layout(&self, dialog: &Dialog) -> (Rect, Vec<Rect>) {
        let (width, height) = self.size;
        let w = 380.min(width.saturating_sub(16));
        let h = 16 + 24 + 8 + dialog.lines.len() * 20 + 16 + 32 + 16;
        let panel = Rect::new(width.saturating_sub(w) / 2, height.saturating_sub(h) / 2, w, h);
        let mut right = panel.x + w.saturating_sub(16);
        let mut buttons = alloc::vec![Rect::new(0, 0, 0, 0); dialog.buttons.len()];
        for (i, name) in dialog.buttons.iter().enumerate().rev() {
            let width = (name.chars().count() * GLYPH_WIDTH + 32).min(right.saturating_sub(panel.x));
            buttons[i] = Rect::new(right - width, panel.y + h - 48, width, 32);
            right = buttons[i].x.saturating_sub(8);
        }
        (panel, buttons)
    }

    /// The question is answered: it goes away.
    fn answer(&mut self, button: usize) -> Option<Event> {
        self.dialog = None;
        self.dirty = true;
        Some(Event::Answered(button))
    }

    /// The pointer while a question is asked: only its buttons take it.
    fn dialog_pointer(&mut self, x: usize, y: usize, down: bool, first: bool) -> Option<Event> {
        let Some(dialog) = self.dialog.as_ref() else { return None };
        let (_, buttons) = self.dialog_layout(dialog);
        let at = buttons.iter().position(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height);
        let was_down = self.down;
        let dialog = self.dialog.as_mut()?;
        let before = (dialog.hover, dialog.pressed, dialog.focus);
        if first {
            dialog.pressed = at;
            dialog.focus = at.unwrap_or(dialog.focus);
        }
        let clicked = if !down && was_down { dialog.pressed.take().filter(|button| at == Some(*button)) } else { None };
        dialog.hover = at.filter(|button| dialog.pressed.is_none_or(|p| p == *button));
        self.dirty |= before != (dialog.hover, dialog.pressed, dialog.focus);
        clicked.and_then(|button| self.answer(button))
    }

    /// A key while a question is asked: Tab and the arrows go from button
    /// to button, Enter or Space presses the one in the accent color, Esc
    /// the first.
    fn dialog_key(&mut self, key: Key) -> Option<Event> {
        let dialog = self.dialog.as_mut()?;
        let count = dialog.buttons.len();
        match key {
            Key::Tab | Key::Right => dialog.focus = (dialog.focus + 1) % count,
            Key::Left => dialog.focus = (dialog.focus + count - 1) % count,
            Key::Enter | Key::Char(' ') => {
                let button = dialog.focus;
                return self.answer(button);
            }
            Key::Escape => return self.answer(0),
            _ => return None,
        }
        self.dirty = true;
        None
    }

    /// A key for the text field that has the focus.
    fn edit(&mut self, id: usize, cursor: usize, key: Key) -> Option<Event> {
        let w = &mut self.widgets[id];
        let mut chars: Vec<char> = w.text.chars().collect();
        let cursor = cursor.min(chars.len());
        let (to, changed) = match key {
            Key::Char(c) if !c.is_control() && chars.len() < MAX_FIELD => {
                chars.insert(cursor, c);
                (cursor + 1, true)
            }
            Key::Backspace if cursor > 0 => {
                chars.remove(cursor - 1);
                (cursor - 1, true)
            }
            Key::Delete if cursor < chars.len() => {
                chars.remove(cursor);
                (cursor, true)
            }
            Key::Left => (cursor.saturating_sub(1), false),
            Key::Right => ((cursor + 1).min(chars.len()), false),
            Key::Home => (0, false),
            Key::End => (chars.len(), false),
            Key::Enter => return Some(Event::Submitted(id)),
            _ => return None,
        };
        if changed {
            w.text = chars.into_iter().collect();
        }
        w.kind = Kind::Field { cursor: to };
        self.dirty |= changed || to != cursor;
        changed.then_some(Event::Edited(id))
    }

    /// A key for the text area that has the focus.
    fn edit_area(&mut self, id: usize, cursor: usize, top: usize, key: Key) -> Option<Event> {
        let w = &mut self.widgets[id];
        let mut chars: Vec<char> = w.text.chars().collect();
        let cursor = cursor.min(chars.len());
        let (columns, shown) = Self::area_room(&w.rect);
        let rows = Self::area_rows(&chars, columns);
        let row = Self::area_row(&rows, cursor);
        // The same place along another row, or that row's end.
        let in_row = |to: usize| (rows[to].0 + (cursor - rows[row].0)).min(Self::area_row_end(&rows, to));
        let (to, changed) = match key {
            Key::Char(c) if !c.is_control() && chars.len() < MAX_AREA => {
                chars.insert(cursor, c);
                (cursor + 1, true)
            }
            Key::Enter if chars.len() < MAX_AREA => {
                chars.insert(cursor, '\n');
                (cursor + 1, true)
            }
            Key::Backspace if cursor > 0 => {
                chars.remove(cursor - 1);
                (cursor - 1, true)
            }
            Key::Delete if cursor < chars.len() => {
                chars.remove(cursor);
                (cursor, true)
            }
            Key::Left => (cursor.saturating_sub(1), false),
            Key::Right => ((cursor + 1).min(chars.len()), false),
            Key::Up if row > 0 => (in_row(row - 1), false),
            Key::Down if row + 1 < rows.len() => (in_row(row + 1), false),
            Key::PageUp => (in_row(row.saturating_sub(shown)), false),
            Key::PageDown => (in_row((row + shown).min(rows.len() - 1)), false),
            Key::Home => (rows[row].0, false),
            Key::End => (Self::area_row_end(&rows, row), false),
            _ => return None,
        };
        let rows = if changed { Self::area_rows(&chars, columns) } else { rows };
        let new_top = Self::area_top(top, Self::area_row(&rows, to), shown, rows.len());
        if changed {
            w.text = chars.into_iter().collect();
        }
        w.kind = Kind::Area { cursor: to, top: new_top };
        self.dirty |= changed || (to, new_top) != (cursor, top);
        changed.then_some(Event::Edited(id))
    }

    /// A key for the list that has the focus.
    fn list_key(&mut self, id: usize, chosen: usize, key: Key) -> Option<Event> {
        let page = Self::list_rows(&self.widgets[id]);
        match key {
            Key::Up => self.choose(id, chosen.saturating_sub(1)),
            Key::Down => self.choose(id, chosen + 1),
            Key::PageUp => self.choose(id, chosen.saturating_sub(page)),
            Key::PageDown => self.choose(id, chosen + page),
            Key::Home => self.choose(id, 0),
            Key::End => self.choose(id, usize::MAX),
            Key::Enter => Some(Event::Clicked(id)),
            _ => None,
        }
    }

    /// The button is down on a text field or a list at (x, y); `first`: it
    /// went down just now.
    fn press_at(&mut self, id: usize, x: usize, y: usize, first: bool) -> Option<Event> {
        let w = &mut self.widgets[id];
        match w.kind {
            Kind::Field { cursor } if first => {
                // The cursor goes to the nearest gap between two characters.
                let (start, _) = Self::field_view(&w.rect, cursor);
                let along = (x + GLYPH_WIDTH / 2).saturating_sub(w.rect.x + FIELD_PAD) / GLYPH_WIDTH;
                w.kind = Kind::Field { cursor: (start + along).min(w.text.chars().count()) };
                self.dirty = true;
                None
            }
            Kind::Area { cursor, top } if first => {
                // The cursor goes to the row under the pointer (or the
                // last one), to the nearest gap between two characters.
                let chars: Vec<char> = w.text.chars().collect();
                let (columns, shown) = Self::area_room(&w.rect);
                let rows = Self::area_rows(&chars, columns);
                let top = Self::area_top(top, Self::area_row(&rows, cursor.min(chars.len())), shown, rows.len());
                let row = (top + y.saturating_sub(w.rect.y + AREA_PAD) / AREA_ROW).min(rows.len() - 1);
                let along = (x + GLYPH_WIDTH / 2).saturating_sub(w.rect.x + FIELD_PAD) / GLYPH_WIDTH;
                w.kind = Kind::Area { cursor: (rows[row].0 + along).min(Self::area_row_end(&rows, row)), top };
                self.dirty = true;
                None
            }
            Kind::List { chosen, .. } => {
                if first {
                    if let Some(column) = Self::header_at(w, x, y) {
                        return Some(Event::Header(id, column));
                    }
                    self.scrolling = Self::on_list_bar(w, x);
                }
                if !self.scrolling {
                    if !first {
                        return None;
                    }
                    let Some(line) = Self::list_row(w, y) else {
                        self.clicked = None;
                        return None;
                    };
                    // The same line again, soon: it is wanted, as with Enter.
                    if self.clicked.is_some_and(|(list, last, when)| (list, last) == (id, line) && self.clock.saturating_sub(when) <= DOUBLE_CLICK) {
                        self.clicked = None;
                        return Some(Event::Clicked(id));
                    }
                    self.clicked = Some((id, line, self.clock));
                    return self.choose(id, line);
                }
                // The bar: the line at this height comes to the middle.
                let (rows, room) = (Self::list_rows(w), w.rect.height.saturating_sub(2 * LIST_PAD).max(1));
                let line = y.saturating_sub(w.rect.y + LIST_PAD).min(room) * w.items.len() / room;
                let top = line.saturating_sub(rows / 2).min(w.items.len().saturating_sub(rows));
                self.dirty |= w.kind != Kind::List { chosen, top };
                w.kind = Kind::List { chosen, top };
                None
            }
            Kind::Tabs { .. } if first => Self::tab_at(w, x).and_then(|tab| self.choose_tab(id, tab)),
            Kind::Segments { .. } if first => {
                let segment = Self::segment_rects(w).iter().position(|r| x >= r.x && x < r.x + r.width)?;
                self.choose_tab(id, segment)
            }
            Kind::Sidebar { .. } if first => Self::side_row(w, x, y).and_then(|row| self.choose_tab(id, row)),
            Kind::Crumbs if first => Self::crumb_at(w, x).map(|part| Event::Chosen(id, part)),
            Kind::Swatches { .. } if first => {
                let swatch = Self::swatch_rects(w).iter().position(|r| x >= r.x && x < r.x + r.width)?;
                self.choose_swatch(id, swatch)
            }
            Kind::Picture => {
                let (place, picture) = (w.picture_place()?, w.picture.as_ref()?);
                let along = |at: usize, start: usize, shown: usize, pixels: usize| (at.clamp(start, start + shown - 1) - start) * pixels / shown;
                let pixel = (along(x, place.x, place.width, picture.width), along(y, place.y, place.height, picture.height));
                if !first && self.pointed == Some(pixel) {
                    return None;
                }
                self.pointed = Some(pixel);
                Some(Event::Pointed(id, pixel.0, pixel.1, first))
            }
            Kind::Select { .. } if first => {
                (self.open, self.hover_row, self.dirty) = (Some(id), None, true);
                None
            }
            Kind::Rating { value, max } if first => {
                // The star under the pointer (the room between two belongs to the one before).
                let star = x.saturating_sub(w.rect.x) / STAR_STEP;
                if star >= max.min(MAX_STARS) as usize {
                    return None;
                }
                // The last lit one goes out; any other is lit, with those before it.
                let to = if value as usize == star + 1 { star } else { star + 1 };
                self.dirty = true;
                self.slide(id, to as u32)
            }
            Kind::Stepper { value, .. } if first => {
                // The minus at its left, the plus at its right; between them nothing.
                let (rect, side) = (w.rect, STEP.min(w.rect.width / 2));
                if x < rect.x + side {
                    self.slide(id, value.saturating_sub(1))
                } else if x >= rect.x + rect.width - side {
                    self.slide(id, value.saturating_add(1))
                } else {
                    None
                }
            }
            Kind::Menus { .. } if first => {
                // A title: its menu opens.
                let title = Self::tab_at(w, x)?;
                w.kind = Kind::Menus { shown: title };
                (self.open, self.hover_row, self.dirty) = (Some(id), None, true);
                None
            }
            _ => None,
        }
    }

    /// What pressing a widget does (a click, or Space on the keyboard).
    /// This radio button on, the others of its group off.
    fn turn_on(&mut self, id: usize, group: u8) {
        for (other, widget) in self.widgets.iter_mut().enumerate() {
            if let Kind::Radio { on, group: its } = &mut widget.kind {
                if *its == group && *on != (other == id) {
                    (*on, self.dirty) = (other == id, true);
                }
            }
        }
    }

    fn press(&mut self, id: usize) -> Option<Event> {
        if let Kind::Radio { on, group } = self.widgets[id].kind {
            // One that is on stays on: another one turns it off.
            if on {
                return None;
            }
            self.turn_on(id, group);
            return Some(Event::Toggled(id, true));
        }
        match &mut self.widgets[id].kind {
            Kind::Button { .. } | Kind::Link => Some(Event::Clicked(id)),
            Kind::Checkbox { on } | Kind::Switch { on } | Kind::Toggle { on } => {
                *on = !*on;
                Some(Event::Toggled(id, *on))
            }
            _ => None,
        }
    }

    /// The pointer is at (x, y) of the window's content, with the left
    /// button down or not. Call it for every `Key::Pointer`.
    pub fn pointer(&mut self, x: usize, y: usize, down: bool) -> Option<Event> {
        let first = down && !self.down;
        (self.pointer_at, self.moved) = ((x, y), true);
        if first && self.by_keys {
            (self.by_keys, self.dirty) = (false, true);
        }
        if self.dialog.is_some() || self.open.is_some() {
            self.hide_tip();
            let event = match self.open {
                Some(id) if self.dialog.is_none() => self.menu_pointer(id, x, y, first),
                _ => self.dialog_pointer(x, y, down, first),
            };
            self.down = down;
            return event;
        }
        let before = (self.hover, self.pressed, self.focus, self.hover_row);
        let at = self.at(x, y);
        let mut event = None;
        if first {
            self.pressed = at;
            if at.is_some_and(|id| self.widgets[id].takes_keys()) {
                self.focus = at;
            }
        }
        if down {
            if let Some(id) = self.pressed {
                event = match self.widgets[id].kind {
                    Kind::Slider { max, .. } => self.slide(id, Self::slider_value(&self.widgets[id].rect, max, x)),
                    _ => self.press_at(id, x, y, first),
                };
            }
        } else if self.down {
            self.scrolling = false;
            // Let go on the widget it went down on: that is a click.
            if let Some(id) = self.pressed.take().filter(|id| at == Some(*id)) {
                event = self.press(id);
            }
        }
        self.down = down;
        // While a widget is held, no other lights up under the pointer.
        self.hover = at.filter(|id| self.pressed.is_none_or(|p| p == *id));
        self.hover_row = self.hover.filter(|_| !self.scrolling).and_then(|id| {
            let w = &self.widgets[id];
            let place = if matches!(w.kind, Kind::Tabs { .. } | Kind::Menus { .. }) { Self::tab_at(w, x) } else if w.kind == Kind::Crumbs { Self::crumb_at(w, x) } else if matches!(w.kind, Kind::Sidebar { .. }) { Self::side_row(w, x, y) } else { (!Self::on_list_bar(w, x)).then(|| Self::list_row(w, y)).flatten() };
            place.map(|place| (id, place))
        });
        self.dirty |= event.is_some() || before != (self.hover, self.pressed, self.focus, self.hover_row);
        // A tip goes when the pointer leaves its widget or the button goes
        // down; a pressed widget shows none until the pointer has left it.
        if down {
            self.quiet = self.hover;
        } else if self.quiet != self.hover {
            self.quiet = None;
        }
        if down || self.tip != self.hover {
            self.hide_tip();
        }
        event
    }

    /// A key: Tab goes to the next widget (after the last, the first),
    /// Space or Enter presses it, the arrows, Home and End move a slider
    /// or choose in a list; a text field takes what is typed.
    pub fn key(&mut self, key: Key) -> Option<Event> {
        self.hide_tip();
        if !self.by_keys {
            (self.by_keys, self.dirty) = (true, true);
        }
        self.quiet = self.hover;
        if self.dialog.is_some() {
            return self.dialog_key(key);
        }
        if let Some((id, Kind::Menus { shown })) = self.open.map(|id| (id, self.widgets[id].kind)) {
            return self.bar_key(id, shown, key);
        }
        if self.open.is_some() && matches!(key, Key::Tab | Key::Escape) {
            // The menu closes; Tab then goes on to the next widget.
            (self.open, self.hover_row, self.dirty) = (None, None, true);
            if key == Key::Escape {
                return None;
            }
        }
        if key == Key::Tab {
            let count = self.widgets.len();
            let from = self.focus.map_or(0, |f| f + 1);
            let next = (0..count).map(|i| (from + i) % count).find(|&i| self.widgets[i].takes_keys());
            self.dirty |= next != self.focus;
            self.focus = next;
            return None;
        }
        let id = self.focus.filter(|id| self.widgets[*id].active())?;
        let event = match (key, self.widgets[id].kind) {
            (_, Kind::Field { cursor }) => self.edit(id, cursor, key),
            (_, Kind::Area { cursor, top }) => self.edit_area(id, cursor, top, key),
            (_, Kind::List { chosen, .. }) => self.list_key(id, chosen, key),
            (Key::Enter | Key::Char(' '), Kind::Select { .. }) => {
                self.open = if self.open == Some(id) { None } else { Some(id) };
                (self.hover_row, self.dirty) = (None, true);
                None
            }
            (Key::Enter | Key::Char(' ') | Key::Down, Kind::Menus { shown }) => {
                // The menu of the title the keys are at opens, at its first entry.
                let first = Self::bar_step(&self.widgets[id], shown, None, true);
                (self.open, self.hover_row, self.dirty) = (Some(id), first.map(|row| (id, row)), true);
                None
            }
            (Key::Left | Key::Right, Kind::Menus { shown }) => {
                let last = self.widgets[id].items.len().saturating_sub(1);
                let other = if key == Key::Left { shown.saturating_sub(1) } else { (shown + 1).min(last) };
                self.widgets[id].kind = Kind::Menus { shown: other };
                self.dirty |= other != shown;
                None
            }
            (Key::Up, Kind::Select { chosen } | Kind::Sidebar { chosen }) => self.choose_tab(id, chosen.saturating_sub(1)),
            (Key::Down, Kind::Select { chosen } | Kind::Sidebar { chosen }) => self.choose_tab(id, chosen + 1),
            (Key::Home, Kind::Sidebar { .. }) => self.choose_tab(id, 0),
            (Key::End, Kind::Sidebar { .. }) => self.choose_tab(id, usize::MAX),
            (Key::Left, Kind::Swatches { chosen }) => self.choose_swatch(id, chosen.saturating_sub(1)),
            (Key::Right, Kind::Swatches { chosen }) => self.choose_swatch(id, chosen + 1),
            (Key::Left, Kind::Tabs { chosen } | Kind::Segments { chosen }) => self.choose_tab(id, chosen.saturating_sub(1)),
            (Key::Right, Kind::Tabs { chosen } | Kind::Segments { chosen }) => self.choose_tab(id, chosen + 1),
            (Key::Enter | Key::Char(' '), _) => self.press(id),
            (Key::Left | Key::Down | Key::Char('-'), Kind::Stepper { value, .. } | Kind::Rating { value, .. }) => self.slide(id, value.saturating_sub(1)),
            (Key::Right | Key::Up | Key::Char('+'), Kind::Stepper { value, .. } | Kind::Rating { value, .. }) => self.slide(id, value.saturating_add(1)),
            (Key::Home, Kind::Stepper { .. } | Kind::Rating { .. }) => self.slide(id, 0),
            (Key::End, Kind::Stepper { max, .. } | Kind::Rating { max, .. }) => self.slide(id, max),
            (Key::Left | Key::Down, Kind::Slider { value, max }) => self.slide(id, value.saturating_sub((max / 20).max(1))),
            (Key::Right | Key::Up, Kind::Slider { value, max }) => self.slide(id, value.saturating_add((max / 20).max(1))),
            (Key::Home, Kind::Slider { .. }) => self.slide(id, 0),
            (Key::End, Kind::Slider { max, .. }) => self.slide(id, max),
            _ => None,
        };
        self.dirty |= event.is_some();
        event
    }

    /// Draw the whole form: the window's background, then every widget
    /// (placed for a window of the canvas's size), then what lies over
    /// them: an open menu, a question.
    pub fn draw(&mut self, canvas: &Canvas) {
        self.resize(canvas.width(), canvas.height());
        canvas.fill_rect(canvas.bounds(), self.theme.surface);
        // A widget on a card is drawn on the card's color: for as long as
        // it is drawn, that is the surface.
        let window = self.theme.surface;
        for id in 0..self.widgets.len() {
            if self.widgets[id].visible {
                self.theme.surface = self.behind(id);
                self.draw_widget(canvas, id, &self.widgets[id]);
                self.theme.surface = window;
            }
        }
        if let Some(id) = self.open {
            self.draw_menu(canvas, id, &self.widgets[id]);
        }
        if let Some(tip) = self.tip.and_then(|id| self.widgets.get(id)).map(|w| w.tip.as_str()).filter(|tip| !tip.is_empty()) {
            // Under the pointer, or above it at the bottom of the window;
            // within the window at the sides. In the text's own colors, the other way round.
            let (width, height) = (tip.chars().count() * GLYPH_WIDTH + 16, GLYPH_HEIGHT + 8);
            let x = self.pointer_at.0.min(canvas.width().saturating_sub(width + 4)).max(4.min(canvas.width().saturating_sub(width)));
            let under = self.pointer_at.1 + 22;
            let y = if under + height + 4 <= canvas.height() { under } else { self.pointer_at.1.saturating_sub(height + 6) };
            let place = Rect::new(x, y, width, height);
            round_rect(canvas, place, 5, self.theme.text, self.theme.surface);
            text_in(canvas, place, tip, self.theme.surface, self.theme.text, Align::Center, 1);
        }
        if let Some(dialog) = &self.dialog {
            self.draw_dialog(canvas, dialog);
        }
        if let Some((words, _)) = &self.notice {
            // In the bottom right corner, over everything; like a tip, but larger.
            let (width, height) = ((words.chars().count() * GLYPH_WIDTH + 32).min(canvas.width()), GLYPH_HEIGHT + 16);
            let place = Rect::new((canvas.width() - width).saturating_sub(16), canvas.height().saturating_sub(height + 16), width, height);
            round_rect(canvas, place, 8, self.theme.text, self.theme.surface);
            text_in(canvas, place, words, self.theme.surface, self.theme.text, Align::Center, 1);
        }
    }

    /// What is behind a widget: the card it lies on (the last one added
    /// before it that is shown and holds it whole), or the window.
    fn behind(&self, id: usize) -> u32 {
        let inside = |r: Rect, card: Rect| r.x >= card.x && r.y >= card.y && r.x + r.width <= card.x + card.width && r.y + r.height <= card.y + card.height;
        let rect = self.widgets[id].rect;
        match self.widgets[..id].iter().rev().find(|w| w.kind == Kind::Card && w.visible && inside(rect, w.rect)) {
            Some(_) => card_color(&self.theme),
            None => self.theme.surface,
        }
    }

    /// A button: its box, and its symbol and text together in the middle.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn draw_button(&self, canvas: &Canvas, r: Rect, text: &str, icon: Option<Symbol>, primary: bool, danger: bool, hover: bool, pressed: bool, tone: &dyn Fn(u32) -> u32, behind: u32) {
        let t = &self.theme;
        // One that warns is red where another has the accent color, or its text and frame are.
        let main = if danger { t.danger } else { t.accent };
        let (rest, ink) = if primary { (main, t.accent_text) } else if danger { (t.control, t.danger) } else { (t.control, t.text) };
        let lit = |by: u32| if primary { mix(rest, t.accent_text, by) } else if danger { mix(t.control, t.danger, by / 2) } else if by > 40 { t.control_pressed } else { t.control_hover };
        let fill = tone(if pressed { lit(70) } else if hover { lit(30) } else { rest });
        round_box(canvas, r, 6, fill, tone(if primary || danger { main } else { t.border }), behind);
        let glyphs = text.chars().count().min(r.width / GLYPH_WIDTH);
        let before = if icon.is_none() { 0 } else if glyphs > 0 { symbols::SIZE + 8 } else { symbols::SIZE };
        let start = r.x + r.width.saturating_sub(before + glyphs * GLYPH_WIDTH) / 2;
        if let Some(symbol) = icon {
            symbols::draw(canvas, start, r.y + r.height.saturating_sub(symbols::SIZE) / 2, symbol, tone(ink), 1);
        }
        let room = Rect::new(start + before, r.y, (r.x + r.width).saturating_sub(start + before), r.height);
        text_in(canvas, room, text, tone(ink), fill, Align::Left, 1);
    }

    /// The open menu of a select: its choices in rows, a tick at the chosen one.
    fn draw_menu(&self, canvas: &Canvas, id: usize, w: &Widget) {
        let t = &self.theme;
        if let Kind::Menus { shown } = w.kind {
            let menu = self.bar_menu(w, shown);
            round_box(canvas, menu, 6, t.control, t.border, t.surface);
            for (row, entry) in w.menus.get(shown).into_iter().flatten().enumerate() {
                let place = Rect::new(menu.x + LIST_PAD, menu.y + LIST_PAD + row * ROW, menu.width.saturating_sub(2 * LIST_PAD), ROW);
                if entry == "-" {
                    canvas.fill_rect(Rect::new(place.x + 4, place.y + ROW / 2, place.width.saturating_sub(8), 1), t.border);
                    continue;
                }
                let (back, ink) = if self.hover_row == Some((id, row)) { (t.accent, t.accent_text) } else { (t.control, t.text) };
                round_rect(canvas, place, 4, back, t.control);
                text_in(canvas, Rect::new(place.x + 10, place.y, place.width.saturating_sub(20), ROW), entry, ink, back, Align::Left, 1);
            }
            return;
        }
        let Kind::Select { chosen } = w.kind else { return };
        let menu = Self::menu_rect(w);
        round_box(canvas, menu, 6, t.control, t.accent, t.surface);
        for (row, choice) in w.items.iter().enumerate() {
            let place = Rect::new(menu.x + LIST_PAD, menu.y + LIST_PAD + row * ROW, menu.width.saturating_sub(2 * LIST_PAD), ROW);
            let back = if self.hover_row == Some((id, row)) { t.control_hover } else { t.control };
            round_rect(canvas, place, 4, back, t.control);
            text_in(canvas, Rect::new(place.x + 6, place.y, place.width.saturating_sub(12 + symbols::SIZE), ROW), choice, t.text, back, Align::Left, 1);
            if row == chosen && place.width > 2 * symbols::SIZE {
                symbols::draw(canvas, place.x + place.width - symbols::SIZE - 4, place.y + (ROW - symbols::SIZE) / 2, Symbol::Check, t.accent, 1);
            }
        }
    }

    /// The question: the form dimmed, and a panel in its middle.
    fn draw_dialog(&self, canvas: &Canvas, dialog: &Dialog) {
        let t = &self.theme;
        let mut row = alloc::vec![0u32; canvas.width()];
        for y in 0..canvas.height() {
            for (x, pixel) in row.iter_mut().enumerate() {
                *pixel = mix(canvas.pixel(x, y), 0x000000, 110);
            }
            canvas.put_row(0, y, &row);
        }
        let (panel, buttons) = self.dialog_layout(dialog);
        round_box(canvas, panel, 10, t.surface, t.border, mix(t.surface, 0x000000, 110));
        let inside = Rect::new(panel.x + 16, panel.y + 16, panel.width.saturating_sub(32), 24);
        text_in(canvas, inside, &dialog.title, t.text, t.surface, Align::Left, 1);
        // The title once more, a pixel to the right: bold.
        for (i, c) in dialog.title.chars().take(inside.width.saturating_sub(1) / GLYPH_WIDTH).enumerate() {
            let code = crate::vga::cp437(c) as usize;
            for (gy, bits) in crate::font::FONT[code].iter().enumerate() {
                for gx in (0..GLYPH_WIDTH).filter(|gx| bits & (0x80 >> gx) != 0) {
                    canvas.fill_rect(Rect::new(inside.x + i * GLYPH_WIDTH + gx + 1, inside.y + 4 + gy, 1, 1), t.text);
                }
            }
        }
        for (i, line) in dialog.lines.iter().enumerate() {
            text_in(canvas, Rect::new(inside.x, panel.y + 48 + i * 20, inside.width, 20), line, t.muted, t.surface, Align::Left, 1);
        }
        for (i, (place, name)) in buttons.iter().zip(&dialog.buttons).enumerate() {
            let (hover, pressed) = (dialog.hover == Some(i), dialog.pressed == Some(i) && dialog.hover == Some(i));
            self.draw_button(canvas, *place, name, None, i == dialog.focus, false, hover, pressed, &|color| color, t.surface);
        }
    }

    fn draw_widget(&self, canvas: &Canvas, id: usize, w: &Widget) {
        let t = &self.theme;
        // Switched off: every color halfway to the background.
        let tone = |color: u32| if w.enabled { color } else { mix(t.surface, color, 110) };
        let (hover, pressed) = (self.hover == Some(id), self.pressed == Some(id) && self.hover == Some(id));
        let r = w.rect;
        let middle = |height: usize| r.y + r.height.saturating_sub(height) / 2;
        let focused = self.focus == Some(id) && w.active();
        // A field and a list show it in their own border.
        if focused && self.by_keys && !matches!(w.kind, Kind::Field { .. } | Kind::Area { .. } | Kind::List { .. } | Kind::Tabs { .. } | Kind::Menus { .. } | Kind::Swatches { .. } | Kind::Sidebar { .. }) {
            // The keys go here (and were used last: after a click there is
            // no need to say where it went): a line around it. Around a
            // switch it is round as the switch is, and leaves its name out.
            let (around, radius) = match w.kind {
                Kind::Switch { .. } => (Rect::new(r.x, middle(SWITCH.1), SWITCH.0, SWITCH.1), SWITCH.1 / 2 + 3),
                _ => (r, 8),
            };
            round_box(canvas, Rect::new(around.x.saturating_sub(3), around.y.saturating_sub(3), around.width + 6, around.height + 6), radius, t.surface, t.accent, t.surface);
        }
        let ink = tone(match w.ink {
            Ink::Text => t.text,
            Ink::Muted => t.muted,
            Ink::Accent => t.accent,
            Ink::Danger => t.danger,
        });
        match w.kind {
            Kind::Label => text_in(canvas, r, &w.text, ink, t.surface, w.align, 1),
            Kind::Heading => text_in(canvas, r, &w.text, ink, t.surface, w.align, 2),
            Kind::Card => {
                if r.width >= 16 && r.height >= 17 {
                    // The sheet with a faint line around it. On a light
                    // window it lies a little above it: two rows of shadow
                    // under it, between its corners. On a dark one a
                    // shadow does not show: there its top edge catches light.
                    let (sheet, card) = (Rect::new(r.x, r.y, r.width, r.height - 2), card_color(t));
                    let between = |y: usize| Rect::new(r.x + 8, y, r.width - 16, 1);
                    if is_dark(t) {
                        round_box(canvas, sheet, 8, card, mix(card, t.border, 128), t.surface);
                        canvas.fill_rect(between(r.y + 1), mix(card, 0xFFFFFF, 15));
                    } else {
                        round_box(canvas, sheet, 8, card, mix(card, t.border, 115), t.surface);
                        canvas.fill_rect(between(r.y + r.height - 2), mix(t.surface, t.text, 20));
                        canvas.fill_rect(between(r.y + r.height - 1), mix(t.surface, t.text, 10));
                    }
                }
            }
            Kind::Panel => {
                // The frame's top edge runs through the middle of the name's row.
                let half = if w.text.is_empty() { 0 } else { GLYPH_HEIGHT / 2 };
                let frame = Rect::new(r.x, r.y + half, r.width, r.height.saturating_sub(half));
                round_rect(canvas, frame, 8, tone(t.border), t.surface);
                round_rect(canvas, Rect::new(frame.x + 1, frame.y + 1, frame.width.saturating_sub(2), frame.height.saturating_sub(2)), 7, t.surface, tone(t.border));
                let name = Rect::new(r.x + 12, r.y, (w.text.chars().count() * GLYPH_WIDTH + 12).min(r.width.saturating_sub(24)), GLYPH_HEIGHT);
                if half > 0 && name.width > 12 {
                    canvas.fill_rect(name, t.surface);
                    text_in(canvas, Rect::new(name.x + 6, name.y, name.width - 12, name.height), &w.text, tone(t.muted), t.surface, Align::Left, 1);
                }
            }
            Kind::Sidebar { chosen } => {
                // A surface of its own, a little darker than the window's.
                let side = side_color(t);
                canvas.fill_rect(r, side);
                // Its right edge: a faint line between it and the page.
                if r.width > 1 {
                    canvas.fill_rect(Rect::new(r.x + r.width - 1, r.y, 1, r.height), mix(side, t.border, 48));
                }
                for (row, name) in w.items.iter().enumerate() {
                    let Some(place) = Self::side_place(w, row) else { break };
                    // The open place: a patch with a little of the accent
                    // color and a bar of it; under the pointer: a shade darker.
                    // With the keys here the patch is stronger.
                    let back = tone(if row == chosen { mix(side, t.accent, if focused { 64 } else { 44 }) } else if self.hover_row == Some((id, row)) { mix(side, t.text, 16) } else { side });
                    if back != side {
                        round_rect(canvas, place, 8, back, side);
                    }
                    // With a symbol: it stands before the name, in the
                    // accent color for the open place, pale for the others.
                    // Without: the open place has a bar of the accent color.
                    let mark = w.marks.get(row).copied().flatten();
                    match mark {
                        Some(symbol) => symbols::draw(canvas, place.x + 10, place.y + (SIDE_ROW - symbols::SIZE) / 2, symbol, tone(if row == chosen { t.accent } else { t.muted }), 1),
                        None if row == chosen => round_rect(canvas, Rect::new(place.x + 5, place.y + 9, 3, SIDE_ROW - 18), 1, tone(t.accent), back),
                        None => {}
                    }
                    let indent = if mark.is_some() { 34 } else { 18 };
                    let words = Rect::new(place.x + indent, place.y + 1, place.width.saturating_sub(indent + 6), place.height - 2);
                    text_in(canvas, words, name, tone(t.text), back, Align::Left, 1);
                }
            }
            Kind::Segments { chosen } => {
                round_box(canvas, r, 8, tone(t.control), tone(t.border), t.surface);
                for (segment, place) in Self::segment_rects(w).into_iter().enumerate() {
                    if place.width < 8 || place.height < 8 {
                        continue;
                    }
                    // The chosen one: a block in the accent color, a little inside the frame.
                    let inside = Rect::new(place.x + 3, place.y + 3, place.width - 6, place.height - 6);
                    if segment == chosen {
                        round_rect(canvas, inside, 5, tone(t.accent), tone(t.control));
                        text_in(canvas, inside, &w.items[segment], t.surface, tone(t.accent), Align::Center, 1);
                    } else {
                        text_in(canvas, inside, &w.items[segment], tone(t.text), tone(t.control), Align::Center, 1);
                    }
                }
            }
            Kind::Crumbs => {
                let last = w.items.len().saturating_sub(1);
                for (part, place) in Self::crumb_rects(w).into_iter().enumerate().filter(|(_, place)| place.width > 0) {
                    // Where one is: plain. The others are links, with a line under the one the pointer is on.
                    let color = tone(if part == last { t.text } else { t.accent });
                    text_in(canvas, place, &w.items[part], color, t.surface, Align::Left, 1);
                    if self.hover_row == Some((id, part)) && w.enabled {
                        canvas.fill_rect(Rect::new(place.x, (middle(GLYPH_HEIGHT) + GLYPH_HEIGHT).min(r.y + r.height.saturating_sub(1)), place.width, 1), color);
                    }
                    if part < last {
                        text_in(canvas, Rect::new(place.x + place.width, place.y, 3 * GLYPH_WIDTH, place.height), ">", tone(t.muted), t.surface, Align::Center, 1);
                    }
                }
            }
            Kind::Trend => {
                // The line it stands on, and room for the line's two pixels at each edge.
                if r.width < 6 || r.height < 8 {
                    return;
                }
                canvas.fill_rect(Rect::new(r.x, r.y + r.height - 1, r.width, 1), tone(t.border));
                let numbers: Vec<u64> = w.items.iter().map(|item| item.trim().parse().unwrap_or(0)).collect();
                let (Some(least), Some(most)) = (numbers.iter().min().copied(), numbers.iter().max().copied()) else { return };
                let (left, right, top, bottom) = (r.x + 2, r.x + r.width - 3, r.y + 2, r.y + r.height - 6);
                // How far down a number is: the most at the top; all the same, in the middle.
                let down = |number: u64| if most == least { (bottom - top) / 2 } else { ((most - number) as u128 * (bottom - top) as u128 / (most - least) as u128) as usize };
                let color = tone(t.accent);
                if numbers.len() == 1 {
                    round_rect(canvas, Rect::new(right - 2, top + down(numbers[0]) - 1, 4, 4), 2, color, t.surface);
                    return;
                }
                let steps = numbers.len() - 1;
                let mut before = top + down(numbers[0]);
                for x in left..=right {
                    // Between two numbers the line goes straight from one to the other.
                    let along = (x - left) * steps;
                    let (from, part) = ((along / (right - left)).min(steps - 1), along % (right - left));
                    let part = if along / (right - left) >= steps { right - left } else { part };
                    let (a, b) = (down(numbers[from]) as isize, down(numbers[from + 1]) as isize);
                    let y = top + (a + (b - a) * part as isize / (right - left) as isize) as usize;
                    // Two pixels thick, and joined to the column before it.
                    canvas.fill_rect(Rect::new(x, y.min(before), 1, y.abs_diff(before) + 2), color);
                    before = y;
                }
            }
            Kind::Note => {
                if r.width < 24 || r.height < 16 {
                    return;
                }
                // Plain is the accent color: a note is there to be seen.
                let color = tone(match w.ink {
                    Ink::Text | Ink::Accent => t.accent,
                    Ink::Muted => t.muted,
                    Ink::Danger => t.danger,
                });
                let fill = mix(t.surface, color, NOTE_TINT);
                round_rect(canvas, r, 6, fill, t.surface);
                canvas.fill_rect(Rect::new(r.x + 1, r.y + 6, 3, r.height - 12), color);
                let chars: Vec<char> = w.text.chars().collect();
                let inside = Rect::new(r.x + 14, r.y + 8, r.width - 24, r.height - 14);
                let (columns, shown) = (inside.width / GLYPH_WIDTH, inside.height / AREA_ROW);
                if columns > 0 && !chars.is_empty() {
                    for (line, (start, count)) in Self::area_rows(&chars, columns).iter().enumerate().take(shown) {
                        let row: String = chars[*start..start + count].iter().filter(|c| **c != '\n').collect();
                        text_in(canvas, Rect::new(inside.x, inside.y + line * AREA_ROW, inside.width, AREA_ROW), &row, tone(t.text), fill, Align::Left, 1);
                    }
                }
            }
            Kind::Paragraph => {
                let chars: Vec<char> = w.text.chars().collect();
                let (columns, shown) = (r.width / GLYPH_WIDTH, r.height / AREA_ROW);
                if columns > 0 {
                    for (line, (start, count)) in Self::area_rows(&chars, columns).iter().enumerate().take(shown) {
                        let row: String = chars[*start..start + count].iter().filter(|c| **c != '\n').collect();
                        text_in(canvas, Rect::new(r.x, r.y + line * AREA_ROW, r.width, AREA_ROW), &row, ink, t.surface, Align::Left, 1);
                    }
                }
            }
            Kind::Busy => {
                // Eight dots on a ring; the light is on one, and fades behind it.
                let side = r.width.min(r.height);
                let dot = (side / 6).max(2);
                if side >= 3 * dot {
                    let reach = ((side - dot) / 2) as isize;
                    let (cx, cy) = ((r.x + (r.width - dot) / 2) as isize, (r.y + (r.height - dot) / 2) as isize);
                    let lit = (self.clock / BUSY_STEP % 8) as usize;
                    const RING: [(isize, isize); 8] = [(0, -10), (7, -7), (10, 0), (7, 7), (0, 10), (-7, 7), (-10, 0), (-7, -7)];
                    const FADE: [u32; 8] = [255, 200, 150, 110, 80, 60, 45, 35];
                    for (i, (dx, dy)) in RING.iter().enumerate() {
                        let place = Rect::new((cx + dx * reach / 10) as usize, (cy + dy * reach / 10) as usize, dot, dot);
                        round_rect(canvas, place, dot / 2, mix(t.surface, tone(t.accent), FADE[(lit + 8 - i) % 8]), t.surface);
                    }
                }
            }
            Kind::Avatar => {
                // A disc as large as fits, in the middle; its letters when there is room for them.
                let across = r.width.min(r.height);
                if across < 8 {
                    return;
                }
                let disc = Rect::new(r.x + (r.width - across) / 2, r.y + (r.height - across) / 2, across, across);
                let color = tone(avatar_color(&w.text));
                round_rect(canvas, disc, across / 2, color, t.surface);
                let letters = initials(&w.text);
                if letters.chars().count() * GLYPH_WIDTH + 4 <= across && GLYPH_HEIGHT <= across {
                    text_in(canvas, disc, &letters, 0xFFFFFF, color, Align::Center, 1);
                }
            }
            Kind::Badge => {
                let (wide, high) = ((w.text.chars().count() * GLYPH_WIDTH + 16).min(r.width), (GLYPH_HEIGHT + 4).min(r.height));
                if !w.text.is_empty() && wide > 16 {
                    let pill = Rect::new(r.x, middle(high), wide, high);
                    round_rect(canvas, pill, high / 2, tone(t.accent), t.surface);
                    text_in(canvas, pill, &w.text, t.surface, tone(t.accent), Align::Center, 1);
                }
            }
            Kind::Link => {
                // Darker while pressed; the line under the words while the pointer is on them.
                let color = tone(if pressed { mix(t.accent, t.text, 96) } else { t.accent });
                text_in(canvas, r, &w.text, color, t.surface, Align::Left, 1);
                if hover && w.enabled {
                    let wide = (w.text.chars().count() * GLYPH_WIDTH).min(r.width);
                    canvas.fill_rect(Rect::new(r.x, (middle(GLYPH_HEIGHT) + GLYPH_HEIGHT).min(r.y + r.height.saturating_sub(1)), wide, 1), color);
                }
            }
            Kind::Chart => {
                // A row for the numbers at the top, one for the names at the bottom, the bars between.
                let count = w.items.len();
                if count == 0 || r.width < count || r.height < 2 * (GLYPH_HEIGHT + 4) + 2 {
                    return;
                }
                let bars: Vec<(&str, u64)> = w.items.iter().map(|item| {
                    let (name, number) = item.split_once('\t').unwrap_or((item, ""));
                    (name, number.trim().parse().unwrap_or(0))
                }).collect();
                let most = bars.iter().map(|(_, number)| *number).max().unwrap_or(0).max(1);
                let (floor, slot) = (r.y + r.height - GLYPH_HEIGHT - 4, r.width / count);
                let room = floor - (r.y + GLYPH_HEIGHT + 4);
                canvas.fill_rect(Rect::new(r.x, floor, r.width, 1), tone(t.border));
                for (i, (name, number)) in bars.iter().enumerate() {
                    // A bar that stands for something shows, however small beside the largest.
                    let high = if *number == 0 { 0 } else { ((*number as u128 * room as u128 / most as u128) as usize).max(2) };
                    let wide = (slot * 3 / 4).max(1);
                    let x = r.x + i * slot;
                    if high > 0 {
                        round_rect(canvas, Rect::new(x + (slot - wide) / 2, floor - high, wide, high), 3.min(high / 2).min(wide / 2), tone(t.accent), t.surface);
                    }
                    text_in(canvas, Rect::new(x, floor - high - GLYPH_HEIGHT - 2, slot, GLYPH_HEIGHT), &alloc::format!("{number}"), tone(t.muted), t.surface, Align::Center, 1);
                    text_in(canvas, Rect::new(x, floor + 3, slot, GLYPH_HEIGHT), name, tone(t.text), t.surface, Align::Center, 1);
                }
            }
            Kind::Line => {
                let line = if r.height > r.width { Rect::new(r.x + r.width / 2, r.y, 1, r.height) } else { Rect::new(r.x, r.y + r.height / 2, r.width, 1) };
                // On a card (the surface is the card's, see `draw`) it parts rows: fainter.
                let color = if t.surface == card_color(t) { mix(t.surface, t.border, 96) } else { t.border };
                canvas.fill_rect(line, tone(color));
            }
            Kind::Button { primary } => self.draw_button(canvas, r, &w.text, w.icon, primary, w.danger, hover, pressed, &tone, t.surface),
            Kind::Select { chosen } => {
                let open = self.open == Some(id);
                let fill = tone(if open { t.control_pressed } else if hover { t.control_hover } else { t.control });
                round_box(canvas, r, 6, fill, tone(if open { t.accent } else { t.border }), t.surface);
                let name = w.items.get(chosen).map_or("", |choice| choice.as_str());
                text_in(canvas, Rect::new(r.x + 10, r.y, r.width.saturating_sub(36), r.height), name, tone(t.text), fill, Align::Left, 1);
                // An arrow down at the right: there is more to choose.
                for i in 0..5 {
                    canvas.fill_rect(Rect::new((r.x + r.width).saturating_sub(22) + i, middle(5) + i, 9 - 2 * i, 1), tone(t.muted));
                }
            }
            Kind::Picture => {
                let (Some(place), Some(picture)) = (w.picture_place(), w.picture.as_ref()) else { return };
                // Each shown pixel takes the picture's pixel under it; a
                // line is made once for all the rows that show it.
                let mut row = alloc::vec![0u32; place.width];
                let mut made = usize::MAX;
                for y in 0..place.height {
                    let from = y * picture.height / place.height;
                    if from != made {
                        made = from;
                        let line = &picture.pixels[from * picture.width..(from + 1) * picture.width];
                        for (x, pixel) in row.iter_mut().enumerate() {
                            *pixel = line[x * picture.width / place.width];
                        }
                    }
                    canvas.put_row(place.x, place.y + y, &row);
                }
            }
            Kind::Icon => {
                let Some(symbol) = w.icon else { return };
                let scale = if r.width >= 2 * symbols::SIZE && r.height >= 2 * symbols::SIZE { 2 } else { 1 };
                let size = symbols::SIZE * scale;
                symbols::draw(canvas, r.x + r.width.saturating_sub(size) / 2, middle(size), symbol, tone(t.text), scale);
            }
            Kind::Menus { shown } => {
                // A line under the titles; the one whose menu is open, the
                // one under the pointer and the one the keys are at are lit.
                canvas.fill_rect(Rect::new(r.x, (r.y + r.height).saturating_sub(1), r.width, 1), tone(t.border));
                let open = self.open == Some(id);
                for (title, place) in Self::tab_rects(w).into_iter().enumerate() {
                    let lit = if open { title == shown } else { self.hover_row == Some((id, title)) || (focused && title == shown) };
                    let back = if open && lit { t.control_pressed } else if lit { t.control_hover } else { t.surface };
                    if lit {
                        round_rect(canvas, Rect::new(place.x + 2, place.y + 2, place.width.saturating_sub(4), place.height.saturating_sub(5)), 4, tone(back), t.surface);
                    }
                    text_in(canvas, place, &w.items[title], tone(t.text), tone(back), Align::Center, 1);
                }
            }
            Kind::Tabs { chosen } => {
                // A line under them all, and a thicker one under the chosen tab.
                canvas.fill_rect(Rect::new(r.x, (r.y + r.height).saturating_sub(1), r.width, 1), tone(t.border));
                for (tab, place) in Self::tab_rects(w).into_iter().enumerate() {
                    let lit = self.hover_row == Some((id, tab)) || (focused && tab == chosen);
                    let color = if tab == chosen { t.accent } else if lit { t.text } else { t.muted };
                    text_in(canvas, place, &w.items[tab], tone(color), t.surface, Align::Center, 1);
                    if tab == chosen {
                        let under = Rect::new(place.x + 4, (place.y + place.height).saturating_sub(3), place.width.saturating_sub(8), 3);
                        round_rect(canvas, under, 1, tone(t.accent), t.surface);
                    }
                }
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
            Kind::Rating { value, max } => {
                for star in 0..max.min(MAX_STARS) as usize {
                    let x = r.x + star * STAR_STEP;
                    if x + symbols::SIZE > r.x + r.width || r.height < symbols::SIZE {
                        break;
                    }
                    let color = if (star as u32) < value { t.accent } else if hover { t.border } else { t.track };
                    symbols::draw(canvas, x, middle(symbols::SIZE), Symbol::Star, tone(color), 1);
                }
            }
            Kind::Stepper { value, max } => {
                let fill = tone(t.control);
                round_box(canvas, r, 6, fill, tone(t.border), t.surface);
                let side = STEP.min(r.width / 2);
                // The side under the pointer lights up; one that can go no further is dim.
                let at = self.pointer_at.0;
                for (x, symbol, can, here) in [(r.x, Symbol::Minus, value > 0, at < r.x + side), (r.x + r.width - side, Symbol::Plus, value < max, at >= r.x + r.width - side)] {
                    let back = if hover && here && can { if pressed { t.control_pressed } else { t.control_hover } } else { t.control };
                    let place = Rect::new(x + 2, r.y + 2, side.saturating_sub(4), r.height.saturating_sub(4));
                    round_rect(canvas, place, 4, tone(back), fill);
                    let ink = if can { t.text } else { mix(t.control, t.text, 80) };
                    symbols::draw(canvas, x + side.saturating_sub(symbols::SIZE) / 2, middle(symbols::SIZE), symbol, tone(ink), 1);
                }
                let room = Rect::new(r.x + side, r.y + 2, r.width.saturating_sub(2 * side), r.height.saturating_sub(4));
                text_in(canvas, room, &alloc::format!("{value}"), tone(t.text), fill, Align::Center, 1);
            }
            Kind::Swatches { chosen } => {
                let at = self.pointer_at.0;
                for (swatch, place) in Self::swatch_rects(w).into_iter().enumerate() {
                    let color = tone(w.colors[swatch]);
                    let inset = |by: usize| Rect::new(place.x + by, place.y + by, place.width.saturating_sub(2 * by), place.height.saturating_sub(2 * by));
                    if swatch == chosen {
                        // A ring around it, a little apart; thicker when the keys are here.
                        round_rect(canvas, place, 8, tone(t.accent), t.surface);
                        round_rect(canvas, inset(if focused { 3 } else { 2 }), 6, t.surface, tone(t.accent));
                    } else if hover && at >= place.x && at < place.x + place.width {
                        round_rect(canvas, inset(2), 6, tone(t.muted), t.surface);
                        round_rect(canvas, inset(3), 5, t.surface, tone(t.muted));
                    }
                    // A thin darker edge, so that a color like the window's shows.
                    round_rect(canvas, inset(5), 4, mix(color, 0x000000, 50), t.surface);
                    round_rect(canvas, inset(6), 3, color, mix(color, 0x000000, 50));
                }
            }
            Kind::Radio { on, .. } => {
                let round = Rect::new(r.x, middle(BOX), BOX, BOX);
                let fill = tone(if hover && !on { t.control_hover } else { t.control });
                round_box(canvas, round, BOX / 2, fill, tone(if on { t.accent } else { t.border }), t.surface);
                if on {
                    round_rect(canvas, Rect::new(round.x + 5, round.y + 5, BOX - 10, BOX - 10), (BOX - 10) / 2, tone(t.accent), fill);
                }
                let label = Rect::new(r.x + BOX + 8, r.y, r.width.saturating_sub(BOX + 8), r.height);
                text_in(canvas, label, &w.text, tone(t.text), t.surface, Align::Left, 1);
            }
            // On: like the primary button. Off: like any other.
            Kind::Toggle { on } => self.draw_button(canvas, r, &w.text, w.icon, on, false, hover, pressed, &tone, t.surface),
            Kind::Switch { on } => {
                let pill = Rect::new(r.x, middle(SWITCH.1), SWITCH.0, SWITCH.1);
                // Off, it must show on a white card too: the color of a
                // border, not of a track.
                let fill = tone(if on { t.accent } else if hover { mix(t.border, t.text, 48) } else { t.border });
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
                // What is still to go has the color of a border: one drags it, it must show.
                round_rect(canvas, track, 2, tone(t.border), t.surface);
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
            Kind::Keys => {
                let high = r.height.min(GLYPH_HEIGHT + 8);
                if high < GLYPH_HEIGHT + 2 {
                    return;
                }
                let (mut x, end, top) = (r.x, r.x + r.width, middle(high));
                for (place, (name, joined)) in key_names(&w.text).into_iter().enumerate() {
                    // A plus before a key pressed with the last one, a little room before any other.
                    let (gap, wide) = (if place == 0 { 0 } else if joined { 2 * GLYPH_WIDTH } else { GLYPH_WIDTH }, name.chars().count() * GLYPH_WIDTH + 12);
                    if x + gap + wide > end {
                        break;
                    }
                    if joined {
                        text_in(canvas, Rect::new(x, top, gap, high), "+", tone(t.muted), t.surface, Align::Center, 1);
                    }
                    // The cap: a box with a thicker edge under it.
                    let cap = Rect::new(x + gap, top, wide, high);
                    round_box(canvas, cap, 4, tone(t.control), tone(t.border), t.surface);
                    canvas.fill_rect(Rect::new(cap.x + 3, cap.y + high - 2, wide - 6, 1), tone(t.border));
                    text_in(canvas, Rect::new(cap.x, cap.y, wide, high - 1), name, tone(t.text), tone(t.control), Align::Center, 1);
                    x += gap + wide;
                }
            }
            Kind::Meter { value, max } => {
                if r.width < 10 || r.height < 4 {
                    return;
                }
                let high = r.height.min(10);
                let bar = Rect::new(r.x, middle(high), r.width, high);
                round_rect(canvas, bar, high / 2, tone(t.track), t.surface);
                let (value, max) = (value.min(max) as u64, max.max(1) as u64);
                let filled = (r.width as u64 * value / max) as usize;
                // Three quarters full: it warns. Nine tenths: red.
                let color = if value * 10 >= max * 9 { t.danger } else if value * 4 >= max * 3 { METER_WARN } else { t.accent };
                if filled > 0 {
                    round_rect(canvas, Rect::new(bar.x, bar.y, filled.max(high).min(r.width), high), high / 2, tone(color), tone(t.track));
                }
            }
            Kind::Field { cursor } => {
                let fill = tone(t.control);
                round_box(canvas, r, 6, fill, tone(if focused { t.accent } else if hover { t.muted } else { t.border }), t.surface);
                let (start, fits) = Self::field_view(&r, cursor);
                let shown: String = w.text.chars().skip(start).take(fits).map(|c| if w.secret { '*' } else { c }).collect();
                let room = Rect::new(r.x + FIELD_PAD, r.y, r.width.saturating_sub(2 * FIELD_PAD), r.height);
                if w.text.is_empty() {
                    // Nothing typed yet: what to type, pale and never as stars.
                    let hint: String = w.hint.chars().take(fits).collect();
                    text_in(canvas, room, &hint, mix(fill, tone(t.muted), 150), fill, Align::Left, 1);
                } else {
                    text_in(canvas, room, &shown, tone(t.text), fill, Align::Left, 1);
                }
                if focused {
                    canvas.fill_rect(Rect::new(room.x + (cursor - start) * GLYPH_WIDTH, middle(GLYPH_HEIGHT + 2), 2, GLYPH_HEIGHT + 2), t.accent);
                }
            }
            Kind::Area { cursor, top } => {
                let fill = tone(t.control);
                round_box(canvas, r, 6, fill, tone(if focused { t.accent } else if hover { t.muted } else { t.border }), t.surface);
                let chars: Vec<char> = w.text.chars().collect();
                let cursor = cursor.min(chars.len());
                let (columns, shown) = Self::area_room(&r);
                let rows = Self::area_rows(&chars, columns);
                let at = Self::area_row(&rows, cursor);
                let top = Self::area_top(top, at, shown, rows.len());
                for (line, (start, count)) in rows.iter().enumerate().skip(top).take(shown) {
                    let place = Rect::new(r.x + FIELD_PAD, r.y + AREA_PAD + (line - top) * AREA_ROW, columns * GLYPH_WIDTH, AREA_ROW);
                    let text: String = chars[*start..start + count].iter().collect();
                    text_in(canvas, place, &text, tone(t.text), fill, Align::Left, 1);
                    if focused && line == at {
                        canvas.fill_rect(Rect::new(place.x + (cursor - start) * GLYPH_WIDTH, place.y, 2, AREA_ROW), t.accent);
                    }
                }
                if rows.len() > shown {
                    // A bar that shows where in the text the rows are.
                    let room = r.height.saturating_sub(2 * LIST_PAD + 4);
                    let height = (room * shown / rows.len()).max(16).min(room);
                    let y = r.y + LIST_PAD + 2 + (room - height) * top / (rows.len() - shown);
                    round_rect(canvas, Rect::new(r.x + r.width - LIST_PAD - 7, y, 6, height), 3, tone(t.border), fill);
                }
            }
            Kind::List { chosen, top } => {
                let fill = tone(t.control);
                round_box(canvas, r, 6, fill, tone(if focused { t.accent } else { t.border }), t.surface);
                let rows = Self::list_rows(w);
                let more = w.items.len() > rows;
                let width = r.width.saturating_sub(2 * LIST_PAD + if more { LIST_BAR } else { 0 });
                let (head, columns) = (Self::list_head(w), Self::columns_at(w, width));
                // A table: the names of its columns, and a line under them.
                for (column, ((name, _), (from, wide))) in w.columns.iter().zip(&columns).enumerate() {
                    let sorted = w.sorted.filter(|(by, _)| *by == column);
                    let ink = tone(if sorted.is_some() { t.text } else { t.muted });
                    text_in(canvas, Rect::new(r.x + LIST_PAD + from + 6, r.y + LIST_PAD, wide.saturating_sub(10), ROW), name, ink, fill, Align::Left, 1);
                    // The arrow after the name of the column the lines are in the order of:
                    // pointing up from small to large, down the other way.
                    let after = 6 + name.chars().count() * GLYPH_WIDTH + 6;
                    if let Some((_, down)) = sorted.filter(|_| after + 7 + 4 <= *wide) {
                        for line in 0..4 {
                            let half = if down { 3 - line } else { line };
                            canvas.fill_rect(Rect::new(r.x + LIST_PAD + from + after + 3 - half, r.y + LIST_PAD + ROW / 2 - 2 + line, 2 * half + 1, 1), ink);
                        }
                    }
                }
                if head > 0 {
                    canvas.fill_rect(Rect::new(r.x + LIST_PAD + 2, r.y + LIST_PAD + head - 2, width.saturating_sub(4), 1), tone(t.border));
                }
                for (row, (line, item)) in w.items.iter().enumerate().skip(top).take(rows).enumerate() {
                    let place = Rect::new(r.x + LIST_PAD, r.y + LIST_PAD + head + row * ROW, width, ROW);
                    let (back, text) = if line == chosen {
                        (tone(t.accent), tone(t.accent_text))
                    } else if self.hover_row == Some((id, line)) {
                        (tone(t.control_hover), tone(t.text))
                    } else {
                        (fill, tone(t.text))
                    };
                    round_rect(canvas, place, 4, back, fill);
                    if columns.is_empty() {
                        text_in(canvas, Rect::new(place.x + 6, place.y, width.saturating_sub(12), ROW), item, text, back, Align::Left, 1);
                    }
                    // Each cell under its column's name, cut where the next column starts.
                    for (cell, (from, wide)) in item.split('\t').zip(&columns) {
                        text_in(canvas, Rect::new(place.x + from + 6, place.y, wide.saturating_sub(10), ROW), cell, text, back, Align::Left, 1);
                    }
                }
                if more {
                    // The bar: as much of the strip as the rows are of the lines.
                    let room = r.height.saturating_sub(2 * LIST_PAD + 4);
                    let height = (room * rows / w.items.len()).max(16).min(room);
                    let y = r.y + LIST_PAD + 2 + (room - height) * top.min(w.items.len() - rows) / (w.items.len() - rows);
                    round_rect(canvas, Rect::new(r.x + r.width - LIST_PAD - 7, y, 6, height), 3, tone(t.border), fill);
                }
            }
        }
    }
}
