//! The control panel (`settings`): a window about this machine, how it
//! behaves and how it looks, made of the widgets of `ui.rs`, and the place
//! where new widgets are tried in a real program: a sidebar with its places
//! at the left, the open place's page at the right. `Settings` is the form
//! and what its events do, without a window, so the self-tests can use it:
//! what the user wants changed on the machine comes out of it as an
//! `Action`, which `run` (the window's thread) carries out with `apply`.

use crate::gfx::Rect;
use crate::symbols::Symbol;
use crate::input::{self, Key};
use crate::layouts::Layout;
use crate::time::Zone;
use crate::ui::{Align, Anchor, Event, Form, Ink, Kind, Theme, DARK, LIGHT};
use crate::{allocator, console, keyboard, session, storage, time};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// The symbols of the places in the sidebar.
pub const SYMBOLS: [Symbol; 10] = [Symbol::Chip, Symbol::Memory, Symbol::Home, Symbol::Network, Symbol::Contrast, Symbol::Update, Symbol::User, Symbol::Spark, Symbol::Disk, Symbol::Info];

/// The places in the sidebar, in order.
pub const PLACES: [&str; 10] = ["System", "Memory", "Desktop", "Network", "Appearance", "Updates", "Users", "AI", "Storage", "About"];
/// Where each place is in the sidebar.
pub const DESKTOP: usize = 2;
pub const NETWORK: usize = 3;
pub const APPEARANCE: usize = 4;
pub const UPDATES: usize = 5;
pub const USERS: usize = 6;
pub const AI: usize = 7;
pub const STORAGE: usize = 8;
pub const ABOUT: usize = 9;
/// The most file systems the place "Storage" shows (the rest: `df`), and
/// how far apart their cards are (each 8 less high).
pub const MOST_DISKS: usize = 4;
const DISK_PITCH: usize = 72;

/// The files the choices of "Desktop" are saved in: the ones the commands
/// `desktop tile`, `layout` and `timezone` write, read again at boot.
pub const TILE_FILE: &str = "/system/desktop-tile";
pub const LAYOUT_FILE: &str = "/system/keyboard";
pub const TIMEZONE_FILE: &str = "/system/timezone";
/// The path of the desktop's wallpaper picture (`desktop wallpaper`).
pub const WALLPAPER_FILE: &str = "/system/wallpaper";
/// The most pictures the control panel offers as wallpaper: with "None"
/// what the select's menu shows inside the window.
pub const MOST_PAPERS: usize = 6;
/// "dark 2": the theme and the accent color (its place in `ACCENTS`) that
/// new windows start with.
pub const THEME_FILE: &str = "/system/theme";
/// "auto" or "off": what `update auto on|off` saves, read again at boot.
pub const UPDATE_FILE: &str = "/system/update";
/// "off" when the AI features are switched off (`ai off`, the kill switch).
pub const AI_FILE: &str = "/system/ai";
/// "on": the AI host may run commands here and see the screen (`ai control on`).
pub const CONTROL_FILE: &str = "/system/hive-control";

/// The look in use: dark or not, and the accent color.
static LOOK: crate::ring::Global<(bool, usize)> = crate::ring::Global::new((false, 0));

pub fn look() -> (bool, usize) {
    *LOOK.get()
}

/// The theme of a look.
pub fn theme_of((dark, accent): (bool, usize)) -> Theme {
    let (light_accent, dark_accent) = ACCENTS[accent % ACCENTS.len()];
    if dark { Theme { accent: dark_accent, ..DARK } } else { Theme { accent: light_accent, ..LIGHT } }
}

/// New windows look like this from now on.
pub fn set_look(look: (bool, usize)) {
    let look = (look.0, look.1 % ACCENTS.len());
    *LOOK.get() = look;
    crate::ui::set_system_theme(theme_of(look));
    // The desktop itself: its background, the frames, the bar at the top.
    console::set_palette(crate::wm::Palette::of(look.0, ACCENTS[look.1].0));
    // The windows that are open follow at once.
    crate::desk::wake_all();
}

/// What `THEME_FILE` holds for a look, and the look of such a text
/// (anything else: none).
pub fn look_text((dark, accent): (bool, usize)) -> String {
    format!("{} {accent}\n", if dark { "dark" } else { "light" })
}

pub fn parse_look(text: &str) -> Option<(bool, usize)> {
    let mut words = text.split_whitespace();
    let dark = match words.next()? {
        "dark" => true,
        "light" => false,
        _ => return None,
    };
    let accent = words.next()?.parse::<usize>().ok().filter(|accent| *accent < ACCENTS.len())?;
    words.next().is_none().then_some((dark, accent))
}

/// At boot: the saved look (the light theme without one).
pub fn load_look() {
    let saved = storage::handle().and_then(|mut storage| storage.fs().read_file(THEME_FILE).ok());
    if let Some(look) = saved.as_deref().and_then(|data| core::str::from_utf8(data).ok()).and_then(parse_look) {
        set_look(look);
    }
}

/// What the user wants changed on the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Windows side by side, or floating.
    Tile(bool),
    Layout(Layout),
    Zone(Zone),
    /// The sound card's volume, 0 to 100.
    Volume(u32),
    /// The status page for the local network (`httpd`), on or off.
    StatusPage(bool),
    /// The file server (`fileserver`), on or off.
    FileServer(bool),
    /// The remote desktop (`vnc`), on or off.
    RemoteDesktop(bool),
    /// Automatic updates (`update auto`), on or off.
    AutoUpdate(bool),
    /// A new account (`useradd`): its name, password and whether it is an
    /// admin are in the form; `Settings::new_account` gives them.
    AddUser,
    /// Remove the account with this place in the list (`userdel`).
    RemoveUser(usize),
    /// Another resolution (`display mode`); `true`: on trial, asked to
    /// keep (and then saved), else back to the one before.
    Resolution(u32, u32, bool),
    /// Keep the resolution on trial: saved in /system/display.
    KeepResolution(u32, u32),
    /// The text size (`display font`): 0 automatic, 1 normal, 2 large.
    TextSize(usize),
    /// Set the clock from the time server the form names (`ntp`).
    SetClock,
    /// A new password (`passwd`) for the account the form names; the
    /// current one too for your own. `Settings::new_password` gives them.
    SetPassword,
    /// The AI features (`ai on|off`, the kill switch), on or off.
    Ai(bool),
    /// Remote control by the AI host (`ai control on|off`).
    RemoteControl(bool),
    /// Start the machine again (`reboot`), or switch it off (`shutdown`).
    Restart,
    ShutDown,
    /// The wallpaper: the choice with this number in the select (0: none).
    /// `set_wallpaper` carries it out, with the picture's path.
    Wallpaper(usize),
    /// Dark or not, and the accent color (its place in `ACCENTS`): for new windows.
    Look(bool, usize),
}
/// The accent colors to choose from: in the light and in the dark theme.
pub const ACCENTS: [(u32, u32); 5] = [(LIGHT.accent, DARK.accent), (0x2E8B57, 0x5CC98A), (0xB87A00, 0xF2C14E), (0xC2456B, 0xF08BA8), (0x6B56C9, 0xA796F0)];

/// What the pages show about the machine, read at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub version: String,
    pub processor: String,
    pub processors: (usize, usize),
    pub uptime_ms: u64,
    /// Bytes of kernel memory: in use, and all.
    pub heap: (u64, u64),
    /// The swap area, if one is on: bytes in use, all, and what it is on.
    pub swap: Option<(u64, u64, String)>,
    /// Are the windows tiled?
    pub tiling: bool,
    pub layout: Layout,
    pub zone: Zone,
    /// The local date and time ("2026-12-12 14:30 CET"), if there is a
    /// clock; the time server `ntp` asks.
    pub clock: Option<String>,
    pub server: String,
    /// The sound card's volume, if there is a card that can play.
    pub volume: Option<u32>,
    /// Whoever is logged in is no admin: the system's settings are to look at.
    pub locked: bool,
    /// Is there a network card, and the machine's address if it has one.
    pub card: bool,
    pub address: Option<String>,
    /// The ports the status page and the file server listen on, if they are on.
    pub status_page: Option<u16>,
    pub file_server: Option<u16>,
    pub remote_desktop: Option<u16>,
    /// The look new windows start with.
    pub look: (bool, usize),
    /// The screen's resolution, and whether its driver can change it.
    pub screen: Option<(u32, u32, bool)>,
    /// The text size: 0 automatic, 1, 2.
    pub font: usize,
    /// The path of the wallpaper's picture, if one is set.
    pub wallpaper: Option<String>,
    /// The paths of the pictures in the home folder, in name order.
    pub pictures: Vec<String>,
    /// Does the machine take kernels from the AI host by itself?
    pub auto_update: bool,
    /// The link to the AI host (beehive): switched on (`ai on`), and connected.
    pub hive: (bool, bool),
    /// The kernel slots, if the machine started from a disk with two: the
    /// one it runs from, whether that is still a trial, and their state.
    pub slots: Option<(u8, bool, crate::bootslots::State)>,
    /// The accounts, in their order, and whether each is an admin.
    pub accounts: Vec<(String, bool)>,
    /// Who is logged in at the console.
    pub me: Option<String>,
    /// The AI features on (the kill switch), and remote control by the host.
    pub ai: (bool, bool),
    /// The network link to the AI host, if one is set up: this machine's
    /// name there, connected or not, and for how long (milliseconds).
    /// connected or not, why not, whether beehive answered yet, how long.
    pub link: Option<(String, bool, Option<String>, bool, u64)>,
    /// A bridge on COM2 (QEMU), without a network link.
    pub com2: bool,
    /// The file systems, as `df` has them: name, where, bytes used and all.
    pub disks: Vec<(String, String, u64, u64)>,
}

impl Facts {
    /// `sound`: ask the sound card too. Its driver starts at the first
    /// question, which takes a moment, so only when the answer is shown.
    /// `pictures`: look for pictures in the home folder too (a wallpaper to
    /// choose): only for the place that shows them.
    /// `slots`: read the slots' state from the boot disk too (only for the
    /// place that shows it); `disks`: the file systems' numbers too.
    pub fn now(sound: bool, pictures: bool, slots: bool, disks: bool) -> Facts {
        Facts {
            version: format!("{} b{}", crate::OS_VERSION, crate::OS_BUILD),
            processor: crate::cpu::name(),
            processors: (crate::smp::running(), crate::cpu::processors().len().max(1)),
            uptime_ms: time::uptime_ms(),
            heap: (allocator::used() as u64, allocator::heap_size() as u64),
            swap: crate::swap::status().map(|s| (s.taken, s.size, s.name)),
            tiling: console::tiling_on(),
            layout: keyboard::layout(),
            zone: time::zone(),
            clock: time::now_unix().map(|unix| clock_text(time::zone(), unix)),
            server: time_server(),
            volume: if sound { crate::hda::volume() } else { None },
            locked: !may_change(storage::handle().as_mut()),
            card: crate::net::present(),
            address: crate::net::address().map(|ip| format!("{ip}")),
            status_page: crate::httpd::port(),
            file_server: crate::fileserver::port(),
            remote_desktop: crate::vnc::port(),
            look: look(),
            screen: crate::display::current().map(|(_, mode)| (mode.width, mode.height, crate::display::can_change())),
            font: console::font(),
            wallpaper: saved_wallpaper(),
            pictures: if pictures { home_pictures() } else { Vec::new() },
            auto_update: crate::update::auto(),
            hive: (crate::aibridge::enabled(), crate::aibridge::enabled() && crate::aibridge::peer().is_some()),
            accounts: storage::handle().map(|mut storage| crate::users::load(&mut storage).into_iter().map(|user| { let admin = user.is_admin(); (user.name, admin) }).collect()).unwrap_or_default(),
            me: crate::users::console_user().map(|user| user.name),
            ai: (crate::aibridge::enabled(), crate::aibridge::control()),
            link: crate::aibridge::link_status().map(|(name, connected, problem, ms)| (name, connected, problem, crate::aibridge::peer().is_some(), ms)),
            com2: crate::aibridge::present(),
            disks: if disks { file_systems() } else { Vec::new() },
            slots: if slots { crate::bootslots::booted_slot().zip(crate::bootslots::state()).map(|(booted, state)| (booted, crate::bootslots::on_trial(), state)) } else { None },
        }
    }
}

/// Where the cards are, how wide, and how high a row on one is.
const CARD_X: usize = 200;
const CARD_WIDTH: usize = 416;
const ROW: usize = 44;
/// The most the cards get wider than `CARD_WIDTH`.
pub const WIDEST: usize = 224;
/// The most they get narrower.
pub const NARROWEST: usize = 40;

/// A processor's name without what every name has: "Intel(R) Core(TM)
/// i5-4590S CPU @ 3.00GHz" is "Intel Core i5-4590S".
pub fn short_processor(name: &str) -> String {
    let name = name.split(" @ ").next().unwrap_or("").replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let words: Vec<&str> = name.split_whitespace().filter(|word| !matches!(*word, "CPU" | "Processor")).collect();
    words.join(" ")
}

/// The resolutions offered (`display mode`), and the one in use if it is
/// another; the card may refuse the largest (too little video memory).
pub const MODES: [(u32, u32); 7] = [(1024, 768), (1280, 720), (1280, 800), (1366, 768), (1600, 900), (1920, 1080), (2560, 1440)];
/// The text sizes, as `display font` has them: auto, 1, 2.
const TEXT_SIZES: [&str; 3] = ["Automatic", "Normal (8 x 16)", "Large (16 x 32)"];
/// Where the screen's settings are kept (`display`), a line each.
pub const DISPLAY_FILE: &str = "/system/display";
/// Where the time server `ntp` asks is kept, and the one without it.
pub const NTP_FILE: &str = "/system/ntp";
pub const NTP_DEFAULT: &str = "pool.ntp.org";

/// The time server: the one last used (`ntp SERVER`, or the control
/// panel), else `NTP_DEFAULT`.
pub fn time_server() -> String {
    let saved = storage::handle().and_then(|mut storage| storage.fs().read_file(NTP_FILE).ok());
    // The first line (a file edited by hand may hold more).
    let saved = saved.map(|data| String::from(String::from_utf8_lossy(&data).lines().next().unwrap_or("").trim())).unwrap_or_default();
    if saved.is_empty() || saved.len() > 255 { String::from(NTP_DEFAULT) } else { saved }
}

/// The date and time for the clock's row: "2026-12-12 14:30 CET".
pub fn clock_text(zone: Zone, unix: u64) -> String {
    let full = time::local(zone, unix);
    // "YYYY-MM-DD HH:MM:SS ZONE" without the seconds.
    match full.split_once(' ').and_then(|(day, rest)| rest.split_once(' ').map(|(hms, zone)| (day, hms, zone))) {
        Some((day, hms, zone)) if hms.len() == 8 => format!("{day} {} {zone}", &hms[..5]),
        _ => full,
    }
}

/// How far off the clock was: "it was 3m 05s behind".
pub fn clock_was(offset: Option<i64>) -> String {
    match offset {
        None => String::from("there was no clock before"),
        Some(ms) if ms.abs() < 1000 => String::from("it was right to within a second"),
        Some(ms) => format!("it was {} {}", time::format_duration(ms.unsigned_abs()), if ms > 0 { "behind" } else { "ahead" }),
    }
}

/// Set the clock from a time server, as `ntp` does (noted in the event
/// log, the offset only), for everyone. The server is remembered for next
/// time, by admins only (once there are accounts): what the machine
/// trusts for its time is a setting of the system (TLS and the file
/// server's links check dates). The default server: nothing kept.
/// Gives the new time, how far off the clock was, the server's stratum.
pub fn set_clock(server: &str) -> Result<(u64, Option<i64>, u8), String> {
    let (host, port) = crate::net::split_host_port(server, beenet::sntp::PORT).ok_or_else(|| format!("Not a time server: NAME or NAME:PORT"))?;
    let ip = crate::net::resolve(host)?;
    let before = time::now_unix_ms();
    let (secs, millis, stratum) = crate::net::sntp_query(ip, port).map_err(|e| format!("{host}: {e}"))?;
    time::set_unix(secs, millis);
    let offset = before.map(|old| (secs * 1000 + millis as u64) as i64 - old as i64);
    if let Some(mut storage) = storage::handle() {
        let keep = may_change(Some(&mut storage));
        let mut fs = storage.fs();
        crate::eventlog::write(&mut fs, crate::eventlog::event("ntp").num("offset_s", offset.unwrap_or(0) / 1000).finish());
        if keep && server == NTP_DEFAULT {
            let _ = fs.remove(NTP_FILE);
        } else if keep && server.len() <= 255 {
            let _ = fs.mkdir_all("/system").and_then(|_| fs.write_file(NTP_FILE, format!("{server}\n").as_bytes()));
        }
    }
    Ok((secs, offset, stratum))
}

/// What a change of the screen does to the windows.
const LAID_OUT: &str = "The screen is laid out anew: every\nwindow closes (what is not saved in\nthem is lost); this one opens again.";
/// How long a new resolution is on trial before it goes back by itself.
pub const TRIAL_MS: u64 = 15_000;

/// The resolutions to choose from: `MODES` and the one in use, in order.
pub fn mode_list(now: Option<(u32, u32)>) -> Vec<(u32, u32)> {
    let mut modes: Vec<(u32, u32)> = MODES.to_vec();
    if let Some(now) = now.filter(|now| !modes.contains(now)) {
        modes.push(now);
        modes.sort();
    }
    modes
}

/// Remember one display setting ("mode" or "font"); the other one stays.
pub fn save_display(storage: &mut storage::Storage, key: &str, value: &str) -> &'static str {
    let mut fs = storage.fs();
    let old = fs.read_file(DISPLAY_FILE).map(|d| String::from_utf8_lossy(&d).into_owned()).unwrap_or_default();
    let mut text: String = old.lines().filter(|l| l.split_whitespace().next() != Some(key)).map(|l| format!("{l}\n")).collect();
    text += &format!("{key} {value}\n");
    let saved = fs.mkdir_all("/system").and_then(|_| fs.write_file(DISPLAY_FILE, text.as_bytes()));
    drop(fs);
    match (saved, storage.persistent) {
        (Ok(()), true) => "saved",
        (Ok(()), false) => "RAM disk: not kept after reboot",
        (Err(_), _) => "could not save",
    }
}

/// How full a disk is: "13 of 867 GiB", in MiB below 10 GiB; both
/// rounded the same way, so a full disk is never more than full.
pub fn space_text(used: u64, all: u64) -> String {
    let (unit, name) = if all < 10 << 30 { (1u64 << 20, "MiB") } else { (1 << 30, "GiB") };
    let all = all.div_ceil(unit);
    format!("{} of {all} {name}", used.div_ceil(unit).min(all))
}

/// How much of a disk is in use, 0 to 100, rounded up: a little in use
/// shows on the meter too, as in the words.
pub fn disk_percent(used: u64, all: u64) -> u32 {
    (used.saturating_mul(100).div_ceil(all.max(1))).min(100) as u32
}

/// The file systems, as `df` lists them: the system's own (or the RAM
/// disk), the data partition, and every disk mounted under /disks.
fn file_systems() -> Vec<(String, String, u64, u64)> {
    let Some(mut storage) = storage::handle() else { return Vec::new() };
    let fs = storage.fs();
    let (root, data, extra) = (fs.stats(), fs.data_stats(), fs.extra_stats());
    drop(fs);
    let bytes = |s: &beefs::FsStats| {
        let block = s.block_size as u64;
        // A disk from elsewhere may say it has more free than all.
        (s.total_blocks.saturating_sub(s.free_blocks) as u64 * block, s.total_blocks as u64 * block)
    };
    let mut disks = Vec::new();
    let (used, all) = bytes(&root);
    disks.push((String::from(if storage.persistent { "System" } else { "RAM disk" }), String::from("/"), used, all));
    if let Some(data) = data {
        let (used, all) = bytes(&data);
        disks.push((String::from("Data"), String::from("/data"), used, all));
    }
    for (name, stats) in extra {
        let (used, all) = bytes(&stats);
        // Its place says its name: "/disks/usb5".
        disks.push((String::new(), storage::disk_dir(&name), used, all));
    }
    disks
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
    /// The card of "Desktop".
    pub desktop_card: usize,
    pub tile: usize,
    pub layout: usize,
    pub zone: usize,
    /// The time zones the select offers, in its order.
    zones: Vec<Zone>,
    pub volume: usize,
    pub volume_text: usize,
    /// The clock: the date and time, the time server, "Set clock".
    pub clock: usize,
    pub server: usize,
    pub set_clock: usize,
    /// The time server last read from the machine (the field keeps what
    /// was typed until that changes).
    known_server: String,
    pub no_sound: usize,
    volume_name: usize,
    sound: bool,
    locked: bool,
    pub address: usize,
    pub status_page: usize,
    pub status_port: usize,
    pub file_server: usize,
    pub file_port: usize,
    pub remote_desktop: usize,
    pub remote_port: usize,
    pub auto_update: usize,
    pub source: usize,
    pub slot_values: [usize; 3],
    pub wallpaper: usize,
    pub resolution: usize,
    pub text_size: usize,
    /// The resolutions `resolution` offers, in its order.
    modes: Vec<(u32, u32)>,
    /// A resolution on trial: the one before, and when it comes back by
    /// itself if nobody says Keep.
    trial: Option<((u32, u32), u64)>,
    /// The pictures the select offers after "None": their paths.
    papers: Vec<String>,
    /// The system's look when the facts were last read.
    look: (bool, usize),
    /// A service the user switched on, until the question about it is answered.
    pending: Option<Action>,
    /// What the last event asked for, until `take_action`.
    action: Option<Action>,
    pub restart: usize,
    pub shut_down: usize,
    pub ai_switch: usize,
    pub control: usize,
    pub link_values: [usize; 2],
    /// Each disk's card, name, words and meter, `MOST_DISKS` of them.
    pub disk_widgets: [[usize; 4]; MOST_DISKS],
    pub more_disks: usize,
    disk_count: usize,
    pub accounts_list: usize,
    pub no_accounts: usize,
    pub remove: usize,
    pub new_name: usize,
    pub new_password: usize,
    pub new_again: usize,
    pub new_admin: usize,
    pub add: usize,
    /// "Password": the card below asks for a new password of the chosen
    /// account instead of a new account, until Cancel.
    pub password: usize,
    new_words: usize,
    /// The account whose password is being changed, if any.
    changing: Option<String>,
    me: Option<String>,
    /// The names in the list, in its order.
    names: Vec<String>,
    /// The widgets of each place's page.
    pages: [Vec<usize>; 10],
}

/// What the select says for a time zone.
fn zone_words(zone: Zone) -> String {
    match zone {
        Zone::Cet => String::from("Central Europe (CET)"),
        other => time::zone_name(other),
    }
}

/// What each place says under its name.
const ABOUT_PLACE: [&str; 10] = ["This machine, right now", "What is in use, and what is free", "Windows, keyboard, clock and sound", "The address, and what others may reach here", "Light or dark, and a color: for every window", "New kernels, and the two slots they start from", "Who may log in, and who may change the system", "What the AI host may do here", "The disks, and how full they are", "The system on this machine"];

/// What the rows of the card "Kernel slots" say: the slot running, the
/// last new kernel and how its trial went, the slot of the next start.
/// Without slots: why there is nothing to say.
pub fn slot_rows(slots: Option<(u8, bool, crate::bootslots::State)>) -> [String; 3] {
    use crate::bootslots::Phase;
    let Some((booted, trial, state)) = slots else {
        return [String::from("Not a disk with two slots"), String::from("-"), String::from("-")];
    };
    let name = |slot: u8| format!("Slot {}", (slot as char).to_ascii_uppercase());
    let running = if trial { format!("{}, on trial", name(booted)) } else { name(booted) };
    let last = match (state.trial, state.phase) {
        (b'a' | b'b', phase) => format!("b{}, slot {}: {}", state.build, (state.trial as char).to_ascii_uppercase(), match phase {
            Phase::Ok => "passed",
            Phase::Failed => "rolled back",
            Phase::Pending => "starts next",
            Phase::Armed => "on trial",
        }),
        _ => String::from("None yet"),
    };
    [running, last, name(state.default)]
}

/// What the list of accounts says of one: its name, and what it is.
pub fn account_row(name: &str, admin: bool, me: bool) -> String {
    match (admin, me) {
        (true, true) => format!("{name}  (admin, you)"),
        (true, false) => format!("{name}  (admin)"),
        (false, true) => format!("{name}  (you)"),
        (false, false) => String::from(name),
    }
}

/// Is this a new account that can be made, as `useradd` would? The words
/// say why not.
pub fn check_account(name: &str, password: &str, again: &str, names: &[&str]) -> Result<(), &'static str> {
    if !crate::users::valid_name(name) {
        return Err("A name: a lowercase letter, then up to 15 letters, digits, - or _");
    }
    if names.contains(&name) {
        return Err("There is an account with that name already");
    }
    if names.len() >= crate::users::MAX_USERS {
        return Err("Too many accounts");
    }
    check_password(password, again)
}

/// A new password as `passwd` takes one: long enough, not too long, the
/// same twice.
pub fn check_password(password: &str, again: &str) -> Result<(), &'static str> {
    if password.chars().count() < crate::users::MIN_PASSWORD {
        return Err("A password needs at least 6 characters");
    }
    // In bytes, as the login counts them (é is two).
    if password.len() > crate::users::MAX_PASSWORD {
        return Err("That password is too long");
    }
    if password != again {
        return Err("The two passwords differ");
    }
    Ok(())
}

/// A new password, as `passwd` sets it: your own with the current one
/// (a wrong one waits 2 s, as the login does), another's as an admin.
pub fn change_password(name: &str, current: Option<&str>, password: &str) -> Result<Option<String>, String> {
    let Some(mut storage) = storage::handle() else { return Err(String::from("No disk with accounts")) };
    let mut accounts = crate::users::load(&mut storage);
    let at = accounts.iter().position(|user| user.name == name).ok_or("No such account")?;
    match current {
        Some(current) if !accounts[at].password_ok(current) => {
            drop(storage);
            crate::thread::sleep_ms(2_000);
            return Err(String::from("That is not the current password"));
        }
        Some(_) => {}
        None if !may_change(Some(&mut storage)) => return Err(String::from(ADMINS_ONLY)),
        None => {}
    }
    check_password(password, password).map_err(String::from)?;
    accounts[at].set_password(&crate::users::new_salt(), password);
    crate::users::save(&mut storage, &accounts)?;
    Ok(Some(format!("Password of {name} changed")))
}

/// What the rows about the link to the AI host say: the machine's name
/// there, and how the link is (each at most `MOST_VALUE` characters).
/// `com2`: without a network link, a bridge on the second serial port.
pub fn link_rows(ai: bool, link: Option<&(String, bool, Option<String>, bool, u64)>, com2: bool) -> [String; 2] {
    let Some((name, connected, problem, welcomed, ms)) = link else {
        return [String::from("-"), String::from(if com2 { "Over COM2" } else { "Not set up (ai connect)" })];
    };
    let mut name: String = name.chars().take(MOST_VALUE).collect();
    if name.is_empty() {
        name = String::from("-");
    }
    let state = match (ai, connected, welcomed, problem) {
        (false, ..) => String::from("Closed: AI is off"),
        (true, true, true, _) => format!("Connected, {}", time::format_duration(*ms)),
        (true, true, false, _) => String::from("Connecting"),
        (true, false, _, Some(why)) => format!("Not connected: {why}"),
        (true, false, _, None) => String::from("Not connected"),
    };
    [name, state.chars().take(MOST_VALUE).collect()]
}

/// Where new kernels come from, in a few words (at most `MOST_VALUE`).
pub fn source_words((enabled, connected): (bool, bool)) -> &'static str {
    match (enabled, connected) {
        (false, _) => "The AI host (AI is off)",
        (true, false) => "The AI host (not connected)",
        (true, true) => "The AI host",
    }
}

/// The most characters a row's value shows, in the narrowest window.
pub const MOST_VALUE: usize = (CARD_WIDTH - 152 - NARROWEST) / 8;

/// Is this something keys from the host may not do, in the session (the
/// window) they went to? Switching the remote desktop or automatic
/// updates on (the commands for them are refused afar too), and making or
/// removing accounts: a host must not give itself an admin with a password
/// it knows, nor lock the owner out.
pub fn refused_afar(action: Action, session: Option<u32>) -> bool {
    matches!(action, Action::RemoteDesktop(true) | Action::AutoUpdate(true) | Action::AddUser | Action::RemoveUser(_) | Action::SetPassword | Action::Ai(true) | Action::RemoteControl(true)) && session.is_some_and(crate::session::from_host)
}

/// Why a window the host typed in does not switch the AI or remote control on.
pub const FROM_HOST_AI: &str = "Keys from afar went to this window: only the machine's own keyboard switches this on";

/// Why a window the host typed in does not change the accounts.
pub const FROM_HOST_USERS: &str = "Keys from afar went to this window: only the machine's own keyboard changes the accounts";

impl Settings {
    pub fn new(facts: &Facts) -> Settings {
        let mut form = Form::new(theme_of(facts.look));
        // The left side: the places, from top to bottom (the window's
        // title says what this is).
        let sidebar = form.add(Rect::new(0, 0, 176, 400), "", Kind::Sidebar { chosen: 0 });
        form.set_items(sidebar, PLACES.iter().map(|place| String::from(*place)).collect());
        form.set_marks(sidebar, SYMBOLS.iter().map(|symbol| Some(*symbol)).collect());
        // The right side: the open place's name, a few words, its page.
        let title = form.add(Rect::new(CARD_X, 16, 280, 32), PLACES[0], Kind::Heading);
        let about = form.add(Rect::new(CARD_X, 52, CARD_WIDTH, 20), ABOUT_PLACE[0], Kind::Label);
        form.set_ink(about, Ink::Muted);
        let mut pages: [Vec<usize>; 10] = Default::default();
        // Cards hold what belongs together: 400 wide, 16 from their edges
        // to what is on them. A row on a card is 44 high: its name at the
        // left, what it is (or the widget that sets it) at the right.
        // In a wider window the cards get wider (up to `WIDEST` more) and
        // what is at their right stays there; in a narrower one they shrink
        // (by `NARROWEST` at most: the selects would reach the names).
        form.set_reach(NARROWEST, WIDEST);
        let (at_right, wide) = (Anchor { right: true, ..Anchor::default() }, Anchor { wide: true, ..Anchor::default() });
        let card = |form: &mut Form, page: &mut Vec<usize>, y: usize, height: usize| {
            let card = form.add(Rect::new(CARD_X, y, CARD_WIDTH, height), "", Kind::Card);
            form.set_anchor(card, wide);
            page.push(card);
        };
        let name = |form: &mut Form, page: &mut Vec<usize>, y: usize, text: &str| page.push(form.add(Rect::new(CARD_X + 16, y + 10, 176, 24), text, Kind::Label));
        let rule = |form: &mut Form, page: &mut Vec<usize>, y: usize| {
            let rule = form.add(Rect::new(CARD_X + 16, y, CARD_WIDTH - 32, 1), "", Kind::Line);
            form.set_anchor(rule, wide);
            page.push(rule);
        };
        let value = |form: &mut Form, page: &mut Vec<usize>, y: usize| {
            let value = form.add(Rect::new(CARD_X + 136, y + 10, CARD_WIDTH - 152, 24), "", Kind::Label);
            form.set_align(value, Align::Right);
            form.set_ink(value, Ink::Muted);
            form.set_anchor(value, at_right);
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
        form.set_anchor(refresh, at_right);
        // Refresh is on "System" and "Storage": `show_place` shows it.
        // Under the numbers: start again or switch off, as `reboot` and
        // `shutdown` do; each asks first.
        let power_words = form.add(Rect::new(CARD_X + 16, 106 + 4 * ROW, 300, 20), "Power", Kind::Label);
        form.set_ink(power_words, Ink::Muted);
        card(&mut form, &mut pages[0], 132 + 4 * ROW, ROW + 18);
        name(&mut form, &mut pages[0], 132 + 4 * ROW + 9, "This machine");
        let edge = CARD_X + CARD_WIDTH - 16;
        // Restart first: Tab goes from left to right.
        let restart = form.add(Rect::new(edge - 232, 132 + 4 * ROW + 15, 104, 32), "Restart", Kind::Button { primary: false });
        let shut_down = form.add(Rect::new(edge - 120, 132 + 4 * ROW + 15, 120, 32), "Shut down", Kind::Button { primary: false });
        form.set_danger(shut_down, true);
        form.set_tip(restart, "Start this machine again");
        form.set_tip(shut_down, "Switch this machine off");
        form.set_anchor(restart, at_right);
        form.set_anchor(shut_down, at_right);
        pages[0].extend([power_words, restart, shut_down]);

        // Memory: a card with a meter for the kernel's memory, one for the swap disk.
        let mut meter = |form: &mut Form, y: usize, text: &str| {
            card(form, &mut pages[1], y, 74);
            name(form, &mut pages[1], y, text);
            let amount = value(form, &mut pages[1], y);
            let meter = form.add(Rect::new(CARD_X + 16, y + 46, CARD_WIDTH - 32, 8), "", Kind::Meter { value: 0, max: 100 });
            form.set_anchor(meter, wide);
            pages[1].push(meter);
            (amount, meter)
        };
        let (heap_text, heap_meter) = meter(&mut form, 88, "Kernel memory");
        let (swap_text, swap_meter) = meter(&mut form, 177, "Disk as memory");
        // Without a swap disk: how to get one, where its meter would be.
        let swap_hint = form.add(Rect::new(CARD_X + 16, 177 + 40, CARD_WIDTH - 32, 20), "The command swap switches it on", Kind::Label);
        form.set_ink(swap_hint, Ink::Muted);
        pages[1].push(swap_hint);

        // Desktop: what the commands `desktop tile`, `layout`, `timezone`
        // and `sound volume` set, a row each; the widget at the right.
        card(&mut form, &mut pages[DESKTOP], 88, 4 * ROW + 2);
        let desktop_card = pages[DESKTOP][0];
        let mut volume_name = 0;
        for (i, text) in ["Tile windows", "Keyboard", "Time zone", "Volume"].into_iter().enumerate() {
            name(&mut form, &mut pages[DESKTOP], 88 + i * ROW, text);
            volume_name = *pages[DESKTOP].last().unwrap_or(&0);
            if i > 0 {
                rule(&mut form, &mut pages[DESKTOP], 88 + i * ROW);
            }
        }
        let right = CARD_X + CARD_WIDTH - 16;
        let tile = form.add(Rect::new(right - 36, 98, 36, 24), "", Kind::Switch { on: false });
        form.set_tip(tile, "Side by side, the newest splitting the room of the one before");
        let layout = form.add_select(Rect::new(right - 216, 88 + ROW + 6, 216, 32), &Layout::ALL.map(Layout::name));
        let zone = form.add_select(Rect::new(right - 216, 88 + 2 * ROW + 6, 216, 32), &[]);
        let volume = form.add(Rect::new(right - 136, 88 + 3 * ROW + 10, 136, 24), "", Kind::Slider { value: 0, max: 100 });
        // Left of the slider: its number; without a sound card: that, alone.
        let volume_text = form.add(Rect::new(CARD_X + 136, 88 + 3 * ROW + 10, CARD_WIDTH - 152 - 148, 24), "", Kind::Label);
        form.set_align(volume_text, Align::Right);
        form.set_ink(volume_text, Ink::Muted);
        let no_sound = value(&mut form, &mut pages[DESKTOP], 88 + 3 * ROW);
        form.set_text(no_sound, "No sound card");
        for id in [tile, layout, zone, volume, volume_text] {
            form.set_anchor(id, at_right);
        }
        pages[DESKTOP].extend([tile, layout, zone, volume, volume_text]);
        // The clock: the date and time; the time server and a button that
        // sets the clock from it, as `ntp` does.
        let clock_words = form.add(Rect::new(CARD_X + 16, 282, 300, 20), "Clock", Kind::Label);
        form.set_ink(clock_words, Ink::Muted);
        pages[DESKTOP].push(clock_words);
        let y = 132 + 4 * ROW;
        card(&mut form, &mut pages[DESKTOP], y, 2 * ROW + 2);
        name(&mut form, &mut pages[DESKTOP], y, "Date and time");
        let clock = value(&mut form, &mut pages[DESKTOP], y);
        rule(&mut form, &mut pages[DESKTOP], y + ROW);
        name(&mut form, &mut pages[DESKTOP], y + ROW, "Time server");
        let server = form.add(Rect::new(right - 248, y + ROW + 6, 136, 32), "", Kind::Field { cursor: 0 });
        form.set_hint(server, NTP_DEFAULT);
        form.set_tip(server, "A name or address, :PORT if not 123");
        let set_clock = form.add(Rect::new(right - 104, y + ROW + 6, 104, 32), "Set clock", Kind::Button { primary: false });
        form.set_tip(set_clock, "Ask the time server for the time, as ntp does");
        form.set_anchor(server, at_right);
        form.set_anchor(set_clock, at_right);
        pages[DESKTOP].extend([server, set_clock]);

        // Network: the address, and a switch for each thing others on the
        // network may reach (`httpd`, `fileserver`, `vnc`): off until switched on.
        card(&mut form, &mut pages[NETWORK], 88, ROW + 2);
        name(&mut form, &mut pages[NETWORK], 88, "Address");
        let address = value(&mut form, &mut pages[NETWORK], 88);
        let shared = form.add(Rect::new(CARD_X + 16, 150, 300, 20), "Reachable from the network", Kind::Label);
        form.set_ink(shared, Ink::Muted);
        card(&mut form, &mut pages[NETWORK], 176, 3 * ROW + 2);
        let mut service = |form: &mut Form, y: usize, text: &str, tip: &str| {
            name(form, &mut pages[NETWORK], y, text);
            let switch = form.add(Rect::new(right - 36, y + 10, 36, 24), "", Kind::Switch { on: false });
            form.set_tip(switch, tip);
            // Left of the switch: the port, while it is on.
            let port = form.add(Rect::new(CARD_X + 136, y + 10, CARD_WIDTH - 152 - 48, 24), "", Kind::Label);
            form.set_align(port, Align::Right);
            form.set_ink(port, Ink::Muted);
            form.set_anchor(switch, at_right);
            form.set_anchor(port, at_right);
            pages[NETWORK].extend([switch, port]);
            (switch, port)
        };
        let (status_page, status_port) = service(&mut form, 176, "Status page", "A web page about this machine and the files in /public: no password");
        let (file_server, file_port) = service(&mut form, 176 + ROW, "File server", "One folder for programs on the network, with a key: fileserver key shows it");
        let (remote_desktop, remote_port) = service(&mut form, 176 + 2 * ROW, "Remote desktop", "This screen, mouse and keyboard for a VNC viewer, with a PIN");
        rule(&mut form, &mut pages[NETWORK], 176 + ROW);
        rule(&mut form, &mut pages[NETWORK], 176 + 2 * ROW);
        pages[NETWORK].push(shared);

        // Appearance: light or dark, and the accent color; under them a
        // card of widgets to see it on.
        card(&mut form, &mut pages[APPEARANCE], 88, 3 * ROW + 2);
        name(&mut form, &mut pages[APPEARANCE], 88, "Dark theme");
        let dark = form.add(Rect::new(CARD_X + CARD_WIDTH - 52, 98, 36, 24), "", Kind::Switch { on: false });
        rule(&mut form, &mut pages[APPEARANCE], 88 + ROW);
        name(&mut form, &mut pages[APPEARANCE], 88 + ROW, "Accent color");
        let accent = form.add_swatches(Rect::new(CARD_X + CARD_WIDTH - 198, 88 + ROW + 6, 182, 32), &ACCENTS.map(|(light, _)| light));
        // The wallpaper: none, or a picture from the home folder.
        rule(&mut form, &mut pages[APPEARANCE], 88 + 2 * ROW);
        name(&mut form, &mut pages[APPEARANCE], 88 + 2 * ROW, "Wallpaper");
        let wallpaper = form.add_select(Rect::new(right - 216, 88 + 2 * ROW + 6, 216, 32), &["None"]);
        form.set_tip(wallpaper, "A picture from the home folder, behind the windows");
        // The screen (`display`): its resolution, where the graphics card
        // can change it, and the size of the text.
        let screen_words = form.add(Rect::new(CARD_X + 16, 194 + ROW, 200, 20), "Screen", Kind::Label);
        form.set_ink(screen_words, Ink::Muted);
        card(&mut form, &mut pages[APPEARANCE], 220 + ROW, 2 * ROW + 2);
        name(&mut form, &mut pages[APPEARANCE], 220 + ROW, "Resolution");
        let resolution = form.add_select(Rect::new(right - 216, 220 + ROW + 6, 216, 32), &[]);
        rule(&mut form, &mut pages[APPEARANCE], 220 + 2 * ROW);
        name(&mut form, &mut pages[APPEARANCE], 220 + 2 * ROW, "Text size");
        let text_size = form.add_select(Rect::new(right - 216, 220 + 2 * ROW + 6, 216, 32), &TEXT_SIZES);
        form.set_tip(text_size, "How large the letters of the terminals are");
        form.set_anchor(dark, at_right);
        form.set_anchor(accent, at_right);
        form.set_anchor(wallpaper, at_right);
        form.set_anchor(resolution, at_right);
        form.set_anchor(text_size, at_right);
        pages[APPEARANCE].extend([dark, accent, wallpaper, screen_words, resolution, text_size]);

        // Updates: a switch for automatic updates and where they come
        // from; under it a card about the two kernel slots (`slots`).
        card(&mut form, &mut pages[UPDATES], 88, 2 * ROW + 2);
        name(&mut form, &mut pages[UPDATES], 88, "Automatic updates");
        let auto_update = form.add(Rect::new(right - 36, 98, 36, 24), "", Kind::Switch { on: false });
        form.set_tip(auto_update, "Take the kernels the AI host offers, and restart to try each");
        form.set_anchor(auto_update, at_right);
        rule(&mut form, &mut pages[UPDATES], 88 + ROW);
        name(&mut form, &mut pages[UPDATES], 88 + ROW, "Comes from");
        let source = value(&mut form, &mut pages[UPDATES], 88 + ROW);
        let slots_name = form.add(Rect::new(CARD_X + 16, 106 + 2 * ROW, 300, 20), "Kernel slots", Kind::Label);
        form.set_ink(slots_name, Ink::Muted);
        card(&mut form, &mut pages[UPDATES], 132 + 2 * ROW, 3 * ROW + 2);
        let mut slot_values = [0; 3];
        for (i, text) in ["Running from", "Last new kernel", "Next start"].into_iter().enumerate() {
            let y = 132 + (2 + i) * ROW;
            name(&mut form, &mut pages[UPDATES], y, text);
            slot_values[i] = value(&mut form, &mut pages[UPDATES], y);
            if i > 0 {
                rule(&mut form, &mut pages[UPDATES], y);
            }
        }
        pages[UPDATES].extend([auto_update, slots_name]);

        // Users: the accounts in a list on a card (Remove beside the
        // place's name acts on the chosen one); under it a card to make a
        // new one, as `useradd` does: name, password twice, admin or not.
        card(&mut form, &mut pages[USERS], 88, 116);
        let accounts_list = form.add_list(Rect::new(CARD_X + 8, 96, CARD_WIDTH - 16, 100), &[]);
        form.set_anchor(accounts_list, wide);
        let no_accounts = form.add(Rect::new(CARD_X + 16, 104, CARD_WIDTH - 32, 84), "No accounts yet: anyone here may change everything. The first account is an admin, and the console asks for it at boot.", Kind::Paragraph);
        form.set_ink(no_accounts, Ink::Muted);
        form.set_anchor(no_accounts, wide);
        let remove = form.add(Rect::new(CARD_X + CARD_WIDTH - 104, 16, 104, 32), "Remove", Kind::Button { primary: false });
        form.set_danger(remove, true);
        form.set_icon(remove, Some(Symbol::Trash));
        form.set_tip(remove, "Remove the chosen account; its home folder stays");
        form.set_anchor(remove, at_right);
        let password = form.add(Rect::new(CARD_X + CARD_WIDTH - 216, 16, 104, 32), "Password", Kind::Button { primary: false });
        form.set_icon(password, Some(Symbol::Key));
        form.set_tip(password, "A new password for the chosen account");
        form.set_anchor(password, at_right);
        let new_words = form.add(Rect::new(CARD_X + 16, 220, 300, 20), "New account", Kind::Label);
        form.set_ink(new_words, Ink::Muted);
        // Fields 168 wide in two columns: they fit the narrowest card.
        card(&mut form, &mut pages[USERS], 246, 3 * ROW + 8);
        let field = |form: &mut Form, x: usize, y: usize, hint: &str| {
            let field = form.add(Rect::new(x, y, 168, 32), "", Kind::Field { cursor: 0 });
            form.set_hint(field, hint);
            field
        };
        let new_name = field(&mut form, CARD_X + 16, 258, "Name");
        let new_password = field(&mut form, CARD_X + 192, 258, "Password");
        let new_again = field(&mut form, CARD_X + 192, 298, "The same again");
        form.set_secret(new_password, true);
        form.set_secret(new_again, true);
        let new_admin = form.add(Rect::new(CARD_X + 16, 302, 120, 24), "Admin", Kind::Checkbox { on: false });
        form.set_tip(new_admin, "May change the system's settings, and the accounts");
        let add = form.add(Rect::new(right - 104, 342, 104, 32), "Add", Kind::Button { primary: true });
        form.set_icon(add, Some(Symbol::Plus));
        form.set_anchor(add, at_right);
        pages[USERS].extend([accounts_list, no_accounts, remove, password, new_words, new_name, new_password, new_again, new_admin, add]);

        // AI: the kill switch (`ai on|off`) and remote control (`ai control
        // on|off`); under them the link to the AI host, as `ai` shows it.
        card(&mut form, &mut pages[AI], 88, 2 * ROW + 2);
        name(&mut form, &mut pages[AI], 88, "AI features");
        let ai_switch = form.add(Rect::new(right - 36, 98, 36, 24), "", Kind::Switch { on: false });
        form.set_tip(ai_switch, "Off: the link to the AI host is closed, and no new requests are taken");
        rule(&mut form, &mut pages[AI], 88 + ROW);
        name(&mut form, &mut pages[AI], 88 + ROW, "Remote control");
        let control = form.add(Rect::new(right - 36, 98 + ROW, 36, 24), "", Kind::Switch { on: false });
        form.set_tip(control, "The AI host may run commands here and see the screen");
        form.set_anchor(ai_switch, at_right);
        form.set_anchor(control, at_right);
        let link_words = form.add(Rect::new(CARD_X + 16, 106 + 2 * ROW, 300, 20), "Link to the AI host", Kind::Label);
        form.set_ink(link_words, Ink::Muted);
        card(&mut form, &mut pages[AI], 132 + 2 * ROW, 2 * ROW + 2);
        let mut link_values = [0; 2];
        for (i, text) in ["Paired as", "The link"].into_iter().enumerate() {
            let y = 132 + (2 + i) * ROW;
            name(&mut form, &mut pages[AI], y, text);
            link_values[i] = value(&mut form, &mut pages[AI], y);
            if i > 0 {
                rule(&mut form, &mut pages[AI], y);
            }
        }
        let link_note = form.add(Rect::new(CARD_X + 16, 148 + 4 * ROW, CARD_WIDTH - 32, 40), "The AI host is beehive on another computer; ai connect sets the link up.", Kind::Paragraph);
        form.set_ink(link_note, Ink::Muted);
        form.set_anchor(link_note, wide);
        pages[AI].extend([ai_switch, control, link_words, link_note]);

        // Storage: a card for each file system, its name and where it is
        // at the left, how full at the right, a meter under them.
        let mut disk_widgets = [[0; 4]; MOST_DISKS];
        for (i, widgets) in disk_widgets.iter_mut().enumerate() {
            let y = 88 + i * DISK_PITCH;
            let card = form.add(Rect::new(CARD_X, y, CARD_WIDTH, DISK_PITCH - 8), "", Kind::Card);
            form.set_anchor(card, wide);
            let name = form.add(Rect::new(CARD_X + 16, y + 10, 208, 24), "", Kind::Label);
            let amount = form.add(Rect::new(CARD_X + 136, y + 10, CARD_WIDTH - 152, 24), "", Kind::Label);
            form.set_align(amount, Align::Right);
            form.set_ink(amount, Ink::Muted);
            form.set_anchor(amount, at_right);
            let meter = form.add(Rect::new(CARD_X + 16, y + 42, CARD_WIDTH - 32, 8), "", Kind::Meter { value: 0, max: 100 });
            form.set_anchor(meter, wide);
            *widgets = [card, name, amount, meter];
            pages[STORAGE].extend(*widgets);
        }
        let more_disks = form.add(Rect::new(CARD_X + 16, 88 + MOST_DISKS * DISK_PITCH - 4, CARD_WIDTH - 32, 20), "", Kind::Label);
        form.set_ink(more_disks, Ink::Muted);
        pages[STORAGE].push(more_disks);

        // About: one card.
        card(&mut form, &mut pages[ABOUT], 88, 202);
        let bee = form.add(Rect::new(CARD_X + 16, 104, 48, 48), "Bee Coders", Kind::Avatar);
        let os = form.add(Rect::new(CARD_X + 80, 104, 300, 24), "BeeCodersOs", Kind::Label);
        let build = form.add(Rect::new(CARD_X + 80, 128, 300, 24), &facts.version, Kind::Label);
        form.set_ink(build, Ink::Muted);
        let words = form.add(Rect::new(CARD_X + 16, 168, CARD_WIDTH - 32, 72), "An operating system written from scratch in Rust and assembly: its own kernel, file system, network, windows and widgets. Every pixel of this window is drawn by the kernel.", Kind::Paragraph);
        let site = form.add(Rect::new(CARD_X + 16, 250, 136, 24), "os.beecoders.com", Kind::Link);
        form.set_tip(site, "Where the project lives");
        pages[ABOUT].extend([bee, os, build, words, site]);

        // In a larger window: the sidebar and its edge reach to the bottom.
        let tall = Anchor { tall: true, ..Anchor::default() };
        form.set_anchor(sidebar, tall);
        let mut settings = Settings { form, sidebar, title, about, refresh, dark, accent, site, processor, in_use, up, heap_meter, heap_text, swap_meter, swap_text, swap_hint, swap_on: false, desktop_card, tile, layout, zone, zones: Vec::new(), volume, volume_text, clock, server, set_clock, known_server: String::new(), no_sound, volume_name, sound: false, locked: false, address, status_page, status_port, file_server, file_port, remote_desktop, remote_port, auto_update, source, slot_values, restart, shut_down, ai_switch, control, link_values, disk_widgets, more_disks, disk_count: 0, accounts_list, no_accounts, remove, password, new_words, changing: None, me: None, new_name, new_password, new_again, new_admin, add, names: Vec::new(), wallpaper, resolution, text_size, modes: Vec::new(), trial: None, papers: Vec::new(), look: (false, 0), pending: None, action: None, pages };
        settings.show_facts(facts);
        settings.show_place(0);
        settings
    }

    /// Show the page of one place and hide the others'.
    fn show_place(&mut self, place: usize) {
        let place = place.min(PLACES.len() - 1);
        for (i, widgets) in self.pages.iter().enumerate() {
            for id in widgets {
                self.form.set_visible(*id, i == place && !self.absent(*id));
            }
        }
        self.form.set_text(self.title, PLACES[place]);
        self.form.set_visible(self.refresh, place == 0 || place == STORAGE);
        // Someone who is no admin sees why the page does not answer.
        let about = match place {
            DESKTOP if self.locked => "For the admins to change; the volume is everyone's",
            NETWORK | APPEARANCE | UPDATES | USERS | AI if self.locked => "For the admins to change",
            _ => ABOUT_PLACE[place],
        };
        self.form.set_text(self.about, about);
    }

    /// Is this widget left out of its page, as things are? (A meter with
    /// nothing to measure looks broken, a slider with nothing to set too.)
    fn absent(&self, id: usize) -> bool {
        self.disk_widgets.iter().skip(self.disk_count).any(|widgets| widgets.contains(&id)) || (id == self.accounts_list && self.names.is_empty()) || (id == self.no_accounts && !self.names.is_empty()) || ((id == self.remove || id == self.password) && self.names.is_empty()) || (id == self.new_admin && self.changing.is_some()) || (id == self.swap_meter && !self.swap_on) || (id == self.swap_hint && self.swap_on) || ((id == self.volume || id == self.volume_text) && !self.sound) || (id == self.no_sound && self.sound)
    }

    /// The picture of a choice of the wallpaper select: `Some(None)` for
    /// "None", nothing for a choice that is not there.
    pub fn paper(&self, choice: usize) -> Option<Option<&str>> {
        match choice {
            0 => Some(None),
            n => self.papers.get(n - 1).map(|path| Some(path.as_str())),
        }
    }

    /// The new account in the form: name, password, admin or not.
    pub fn new_account(&self) -> (String, String, bool) {
        let text = |id: usize| self.form.widget(id).map_or(String::new(), |w| w.text.clone());
        (String::from(text(self.new_name).trim()), text(self.new_password), self.form.value(self.new_admin) != 0)
    }

    /// The account whose password is being changed, the current one
    /// (only for your own) and the new one.
    pub fn new_password(&self) -> Option<(String, Option<String>, String)> {
        let text = |id: usize| self.form.widget(id).map_or(String::new(), |w| w.text.clone());
        let name = self.changing.clone()?;
        let current = (self.me.as_deref() == Some(name.as_str())).then(|| text(self.new_name));
        Some((name, current, text(self.new_password)))
    }

    /// The card under the accounts: a new account (`None`), or a new
    /// password for this one. Your own asks for the current password in
    /// the name's field; another's shows its name there.
    pub fn set_changing(&mut self, changing: Option<String>) {
        self.clear_account(true);
        let own = changing.is_some() && changing == self.me;
        let words = changing.as_ref().map_or(String::from("New account"), |name| format!("New password for {name}"));
        self.form.set_text(self.new_words, &words);
        self.form.set_secret(self.new_name, own);
        self.form.set_hint(self.new_name, if own { "Current password" } else { "Name" });
        self.form.set_hint(self.new_password, if changing.is_some() { "New password" } else { "Password" });
        if let Some(name) = changing.as_ref().filter(|_| !own) {
            self.form.set_text(self.new_name, name);
        }
        self.form.set_text(self.password, if changing.is_some() { "Cancel" } else { "Password" });
        self.form.set_text(self.add, if changing.is_some() { "Change" } else { "Add" });
        self.form.set_icon(self.add, Some(if changing.is_some() { Symbol::Check } else { Symbol::Plus }));
        self.changing = changing;
        self.enable_accounts();
        // Admin shows only for a new account.
        self.show_place(self.form.value(self.sidebar) as usize);
    }

    /// Who may use the account card: admins (or anyone, with no accounts);
    /// your own password also without being an admin.
    fn enable_accounts(&mut self) {
        let own = self.changing.is_some() && self.changing == self.me;
        for id in [self.new_name, self.new_password, self.new_again, self.add] {
            self.form.set_enabled(id, !self.locked || own);
        }
        // Another's name is not typed over.
        if self.changing.is_some() && !own {
            self.form.set_enabled(self.new_name, false);
        }
        self.form.set_enabled(self.password, !self.locked || self.me.is_some());
    }

    /// The passwords out of the form; `all`: the name and Admin too.
    pub fn clear_account(&mut self, all: bool) {
        for id in [self.new_password, self.new_again] {
            self.form.set_text(id, "");
        }
        if all {
            self.form.set_text(self.new_name, "");
            self.form.set_value(self.new_admin, 0);
        }
    }

    /// The name of the account with this place in the list.
    pub fn account(&self, at: usize) -> Option<&str> {
        self.names.get(at).map(String::as_str)
    }

    /// A new resolution is on: ask to keep it, `TRIAL_MS` long; the one
    /// before comes back if nobody says Keep.
    pub fn try_resolution(&mut self, before: (u32, u32), now: (u32, u32), at_ms: u64) {
        self.trial = Some((before, at_ms + TRIAL_MS));
        self.pending = Some(Action::KeepResolution(now.0, now.1));
        let secs = TRIAL_MS / 1000;
        self.form.ask("Keep this resolution?", &format!("The screen is {} x {} now. Without an\nanswer the one before comes back in\n{secs} seconds.", now.0, now.1), &["Go back", "Keep"]);
    }

    /// Open on Appearance, the place of the screen's settings.
    pub fn open_appearance(&mut self) {
        self.form.set_value(self.sidebar, APPEARANCE as u32);
        self.event(Event::Chosen(self.sidebar, APPEARANCE));
        self.form.set_focus(self.resolution);
    }

    /// The resolution on trial was not kept in time: its question goes,
    /// and the one before comes back.
    pub fn time_up(&mut self) {
        let Some((before, _)) = self.trial.take() else { return };
        if self.form.popup() {
            if let Some(event) = self.form.key(Key::Escape) {
                self.event(event);
            }
        }
        self.pending = None;
        self.action = Some(Action::Resolution(before.0, before.1, false));
    }

    /// The time server in the form: what was typed, else the default.
    pub fn server_text(&self) -> String {
        let typed = self.form.widget(self.server).map(|w| String::from(w.text.trim())).unwrap_or_default();
        if typed.is_empty() { String::from(NTP_DEFAULT) } else { typed }
    }

    /// While "Desktop" is open its clock goes on: the next minute, when
    /// the numbers are read again.
    pub fn clock_due(&self, now_unix_ms: Option<u64>, uptime: u64) -> Option<u64> {
        let now = now_unix_ms.filter(|_| self.form.value(self.sidebar) as usize == DESKTOP)?;
        Some(uptime + 60_000 - now % 60_000)
    }

    /// When a resolution on trial goes back by itself, if one is.
    pub fn trial_due(&self) -> Option<u64> {
        self.trial.map(|(_, due)| due)
    }

    /// What the last event asked to change on the machine, once.
    pub fn take_action(&mut self) -> Option<Action> {
        self.action.take()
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
        self.swap_on = facts.swap.is_some();
        // The clock; the time server, unless another was typed since.
        self.form.set_text(self.clock, facts.clock.as_deref().unwrap_or("No clock"));
        if facts.server != self.known_server {
            self.form.set_text(self.server, if facts.server == NTP_DEFAULT { "" } else { &facts.server });
            self.known_server = facts.server.clone();
        }
        // Desktop: as the machine is now (a command may have changed it).
        self.form.set_value(self.tile, facts.tiling as u32);
        self.form.set_value(self.layout, Layout::ALL.iter().position(|l| *l == facts.layout).unwrap_or(0) as u32);
        // The zones to choose from: the two with a name, and the offset in
        // use if it is another (`timezone +05:30`).
        let mut zones = alloc::vec![Zone::Utc, Zone::Cet];
        if !zones.contains(&facts.zone) {
            zones.push(facts.zone);
        }
        if zones != self.zones {
            self.form.set_items(self.zone, zones.iter().map(|zone| zone_words(*zone)).collect());
            self.zones = zones;
        }
        self.form.set_value(self.zone, self.zones.iter().position(|zone| *zone == facts.zone).unwrap_or(0) as u32);
        self.locked = facts.locked;
        for id in [self.tile, self.layout, self.zone] {
            self.form.set_enabled(id, !facts.locked);
        }
        // Network: without a card there is nothing to switch on.
        self.form.set_text(self.address, match (&facts.address, facts.card) {
            (Some(address), _) => address,
            (None, true) => "None yet",
            (None, false) => "No network card",
        });
        for (switch, words, port) in [(self.status_page, self.status_port, facts.status_page), (self.file_server, self.file_port, facts.file_server), (self.remote_desktop, self.remote_port, facts.remote_desktop)] {
            self.form.set_value(switch, port.is_some() as u32);
            self.form.set_enabled(switch, facts.card && !facts.locked);
            self.form.set_text(words, &port.map(|port| format!("Port {port}")).unwrap_or_default());
        }
        // Appearance: the system's look, when it is another than it was
        // (what someone chose for this window alone stays until then).
        if facts.look != self.look || self.form.theme() == theme_of(self.look) {
            self.form.set_value(self.dark, facts.look.0 as u32);
            self.form.set_value(self.accent, facts.look.1 as u32);
            self.form.set_theme(theme_of(facts.look));
        }
        self.look = facts.look;
        // The screen, as the machine has it (not while a resolution is on
        // trial: its question is open).
        if self.trial.is_none() {
            let now = facts.screen.map(|(width, height, _)| (width, height));
            let modes = mode_list(now);
            if modes != self.modes {
                self.form.set_items(self.resolution, modes.iter().map(|(w, h)| format!("{w} x {h}")).collect());
                self.modes = modes;
            }
            let at = now.and_then(|now| self.modes.iter().position(|m| *m == now));
            self.form.set_value(self.resolution, at.unwrap_or(0) as u32);
            self.form.set_enabled(self.resolution, facts.screen.is_some_and(|(.., change)| change) && !facts.locked);
            self.form.set_tip(self.resolution, if facts.screen.is_some_and(|(.., change)| change) { "The size of the picture on the screen" } else { "Set by the machine's firmware: this graphics driver keeps it" });
        }
        self.form.set_value(self.text_size, facts.font.min(2) as u32);
        self.form.set_enabled(self.text_size, facts.screen.is_some() && !facts.locked);
        // Updates: the switch as the machine has it, where kernels come
        // from; the slots only while their place is open (read from disk).
        // Users: the list as the machine has it; the same one chosen.
        let names: Vec<String> = facts.accounts.iter().map(|(name, _)| name.clone()).collect();
        // Not while a question about one of them is open: the answer is
        // about the row it named.
        if names != self.names && !self.form.popup() {
            let chosen = self.names.get(self.form.value(self.accounts_list) as usize).and_then(|name| names.iter().position(|n| n == name));
            self.form.set_items(self.accounts_list, facts.accounts.iter().map(|(name, admin)| account_row(name, *admin, facts.me.as_deref() == Some(name))).collect());
            self.form.set_value(self.accounts_list, chosen.unwrap_or(0) as u32);
            self.names = names;
        }
        // Storage: only while its place is open (the numbers are read
        // then); a card for each disk, the rest named in a line.
        if self.form.value(self.sidebar) as usize == STORAGE || !facts.disks.is_empty() {
            self.disk_count = facts.disks.len().min(MOST_DISKS);
            for (widgets, (name, place, used, all)) in self.disk_widgets.iter().zip(&facts.disks) {
                let [_, name_id, amount, meter] = *widgets;
                self.form.set_text(name_id, &if name.is_empty() { place.clone() } else { format!("{name}  {place}") });
                self.form.set_text(amount, &space_text(*used, *all));
                self.form.set_value(meter, disk_percent(*used, *all));
            }
            let more = facts.disks.len().saturating_sub(MOST_DISKS);
            self.form.set_text(self.more_disks, &if more > 0 { format!("And {more} more: the command df lists them all") } else { String::new() });
        }
        // AI: the switches as the machine has them; remote control only
        // means something while the AI features are on.
        self.form.set_value(self.ai_switch, facts.ai.0 as u32);
        self.form.set_value(self.control, facts.ai.1 as u32);
        // Off is always possible; on only while the AI features are on.
        self.form.set_enabled(self.control, (facts.ai.0 || facts.ai.1) && !facts.locked);
        for (id, text) in self.link_values.into_iter().zip(link_rows(facts.ai.0, facts.link.as_ref(), facts.com2)) {
            self.form.set_text(id, &text);
        }
        for id in [self.ai_switch, self.restart, self.shut_down, self.remove, self.new_admin] {
            self.form.set_enabled(id, !facts.locked);
        }
        self.locked = facts.locked;
        // Someone else logged in, or the account gone: the card is for a
        // new account again (what it asked no longer fits).
        let gone = self.changing.as_ref().is_some_and(|name| !facts.accounts.iter().any(|(n, _)| n == name));
        if self.changing.is_some() && (facts.me != self.me || gone) {
            self.me = facts.me.clone();
            self.set_changing(None);
        }
        self.me = facts.me.clone();
        self.enable_accounts();
        self.form.set_value(self.auto_update, facts.auto_update as u32);
        self.form.set_enabled(self.auto_update, !facts.locked);
        self.form.set_text(self.source, source_words(facts.hive));
        if self.form.value(self.sidebar) as usize == UPDATES || facts.slots.is_some() {
            for (id, text) in self.slot_values.into_iter().zip(slot_rows(facts.slots)) {
                self.form.set_text(id, &text);
            }
        }
        // The wallpapers to choose from: the pictures of the home folder,
        // and the one in use if it is from elsewhere (set by the command).
        let mut papers: Vec<String> = facts.pictures.iter().take(MOST_PAPERS).cloned().collect();
        if let Some(path) = facts.wallpaper.as_ref().filter(|path| !papers.contains(path)) {
            papers.push(path.clone());
        }
        // While the pictures were not looked for (another place is open)
        // the select keeps what it has.
        if papers != self.papers && (self.form.value(self.sidebar) as usize == APPEARANCE || self.papers.is_empty()) {
            let home = alloc::format!("{}/", crate::desk::home().trim_end_matches('/'));
            let mut items = alloc::vec![String::from("None")];
            items.extend(papers.iter().map(|path| String::from(path.strip_prefix(home.as_str()).filter(|name| !name.contains('/')).unwrap_or(path))));
            self.form.set_items(self.wallpaper, items);
            self.papers = papers;
        }
        let chosen = facts.wallpaper.as_ref().and_then(|path| self.papers.iter().position(|p| p == path)).map_or(0, |at| at + 1);
        self.form.set_value(self.wallpaper, chosen as u32);
        self.form.set_enabled(self.wallpaper, !facts.locked);
        self.sound = facts.volume.is_some();
        // Nothing to set: the row's name is pale too.
        self.form.set_ink(self.volume_name, if self.sound { Ink::Text } else { Ink::Muted });
        let volume = facts.volume.unwrap_or(0).min(100);
        self.form.set_value(self.volume, volume);
        self.form.set_text(self.volume_text, &format!("{volume} %"));
        self.show_place(self.form.value(self.sidebar) as usize);
    }

    /// The light or the dark theme, with the accent color chosen.
    fn show_theme(&mut self) {
        let look = (self.form.value(self.dark) != 0, self.form.value(self.accent) as usize);
        self.form.set_theme(theme_of(look));
        self.action = Some(Action::Look(look.0, look.1));
    }

    /// What an event of the form changes. True: the machine's numbers are
    /// wanted again (`show_facts`).
    pub fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Chosen(id, place) if id == self.sidebar => {
                // Passwords typed do not stay behind in a hidden page.
                if place != USERS && self.changing.is_some() {
                    self.set_changing(None);
                }
                self.show_place(place);
                return true;
            }
            Event::Clicked(id) if id == self.set_clock => self.action = Some(Action::SetClock),
            Event::Submitted(id) if id == self.server => self.action = Some(Action::SetClock),
            Event::Clicked(id) if id == self.refresh => {
                self.form.notice("Read again");
                return true;
            }
            Event::Toggled(id, on) if id == self.tile => self.action = Some(Action::Tile(on)),
            Event::Chosen(id, n) if id == self.layout => self.action = Layout::ALL.get(n).copied().map(Action::Layout),
            Event::Chosen(id, n) if id == self.zone => self.action = self.zones.get(n).copied().map(Action::Zone),
            Event::Changed(id, value) if id == self.volume => {
                self.form.set_text(self.volume_text, &format!("{value} %"));
                self.action = Some(Action::Volume(value));
            }
            // Switching a service off is done at once. Switching one on
            // opens a door: first what that means (what the commands
            // `httpd on` and `fileserver on` print), and a question.
            Event::Toggled(id, false) if id == self.status_page => self.action = Some(Action::StatusPage(false)),
            Event::Toggled(id, false) if id == self.file_server => self.action = Some(Action::FileServer(false)),
            Event::Toggled(id, false) if id == self.remote_desktop => self.action = Some(Action::RemoteDesktop(false)),
            Event::Toggled(id, false) if id == self.auto_update => self.action = Some(Action::AutoUpdate(false)),
            // A new account: checked here first, as `useradd` checks.
            Event::Clicked(id) if id == self.add => {
                let names: Vec<&str> = self.names.iter().map(String::as_str).collect();
                let text = |id: usize| self.form.widget(id).map_or(String::new(), |w| w.text.clone());
                let own = self.changing.is_some() && self.changing == self.me;
                let checked = match &self.changing {
                    None => check_account(text(self.new_name).trim(), &text(self.new_password), &text(self.new_again), &names).map(|()| Action::AddUser),
                    Some(_) if own && text(self.new_name).is_empty() => Err("Type the current password first"),
                    Some(_) => check_password(&text(self.new_password), &text(self.new_again)).map(|()| Action::SetPassword),
                };
                match checked {
                    Ok(action) => self.action = Some(action),
                    Err(why) => self.form.notice(why),
                }
            }
            Event::Submitted(id) if id == self.new_again => return self.event(Event::Clicked(self.add)),
            // "Password": for the chosen account (an admin's choice, or
            // your own); "Cancel": back to a new account.
            Event::Clicked(id) if id == self.password => {
                if self.changing.is_some() {
                    self.set_changing(None);
                } else if let Some(name) = self.names.get(self.form.value(self.accounts_list) as usize).cloned() {
                    if self.locked && self.me.as_ref() != Some(&name) {
                        self.form.notice("Only an admin sets another's password: choose your own");
                    } else {
                        self.set_changing(Some(name));
                    }
                }
            }
            // The kill switch: off at once, on after a question; remote
            // control the same.
            Event::Toggled(id, false) if id == self.ai_switch => self.action = Some(Action::Ai(false)),
            Event::Toggled(id, false) if id == self.control => self.action = Some(Action::RemoteControl(false)),
            Event::Toggled(id, true) if id == self.ai_switch => {
                self.pending = Some(Action::Ai(true));
                let control = if self.form.value(self.control) != 0 { "Remote control is on: the host may run\ncommands here again." } else { "Remote control stays off." };
                self.form.ask("Switch the AI features on?", &format!("Questions go to the AI host again, and\nwhat it offers (kernels, apps) arrives.\n{control}"), &["Cancel", "Switch on"]);
            }
            Event::Toggled(id, true) if id == self.control => {
                self.pending = Some(Action::RemoteControl(true));
                self.form.ask("Allow remote control?", "The AI host may then run commands on\nthis machine, type in its windows and\nsee its screen, until this is off.", &["Cancel", "Allow"]);
            }
            Event::Clicked(id) if id == self.restart => {
                self.pending = Some(Action::Restart);
                self.form.ask("Restart this machine?", "What is not saved in open windows is lost.", &["Cancel", "Restart"]);
            }
            Event::Clicked(id) if id == self.shut_down => {
                self.pending = Some(Action::ShutDown);
                self.form.ask("Shut this machine down?", "What is not saved in open windows is lost;\nthe machine is switched off.", &["Cancel", "Shut down"]);
            }
            Event::Clicked(id) if id == self.remove => {
                let at = self.form.value(self.accounts_list) as usize;
                if let Some(name) = self.names.get(at) {
                    self.pending = Some(Action::RemoveUser(at));
                    self.form.ask(&format!("Remove the account {name}?"), "It can no longer log in. Its home folder\nand its files stay.", &["Cancel", "Remove"]);
                }
            }
            Event::Toggled(id, true) if id == self.auto_update => {
                self.pending = Some(Action::AutoUpdate(true));
                self.form.ask("Switch automatic updates on?", "The machine then takes the kernels the\nAI host offers, and restarts by itself\nto try each. One that fails its check\nis rolled back to the kernel before.", &["Cancel", "Switch on"]);
            }
            Event::Toggled(id, true) if id == self.status_page => {
                self.pending = Some(Action::StatusPage(true));
                self.form.ask("Switch the status page on?", "Anyone who can reach this machine can\nread it, and the files in /public,\nwithout a password.", &["Cancel", "Switch on"]);
            }
            Event::Toggled(id, true) if id == self.file_server => {
                self.pending = Some(Action::FileServer(true));
                self.form.ask("Switch the file server on?", "With its key, a program on the network\ncan read, write and delete the files in\nits folder. The link is not encrypted.\nThe command fileserver key shows the key.", &["Cancel", "Switch on"]);
            }
            Event::Toggled(id, true) if id == self.remote_desktop => {
                self.pending = Some(Action::RemoteDesktop(true));
                self.form.ask("Switch the remote desktop on?", "With its PIN, a VNC viewer on the network\nsees this screen and uses its mouse and\nkeyboard. The link is not encrypted:\nuse it on your own network only.", &["Cancel", "Switch on"]);
            }
            // Yes: do it. No (or Esc): the switch goes back.
            Event::Answered(button) => match self.pending.take() {
                Some(action @ Action::KeepResolution(..)) if button == 1 => {
                    self.trial = None;
                    self.action = Some(action);
                }
                // "Go back", Esc, or the time is up: the one before.
                Some(Action::KeepResolution(..)) => {
                    if let Some(((width, height), _)) = self.trial.take() {
                        self.action = Some(Action::Resolution(width, height, false));
                    }
                }
                Some(action) if button == 1 => self.action = Some(action),
                // Not changed: the selects show the screen as it is.
                Some(Action::Resolution(..) | Action::TextSize(_)) => return true,
                Some(Action::StatusPage(_)) => self.form.set_value(self.status_page, 0),
                Some(Action::FileServer(_)) => self.form.set_value(self.file_server, 0),
                Some(Action::RemoteDesktop(_)) => self.form.set_value(self.remote_desktop, 0),
                Some(Action::AutoUpdate(_)) => self.form.set_value(self.auto_update, 0),
                Some(Action::Ai(_)) => self.form.set_value(self.ai_switch, 0),
                Some(Action::RemoteControl(_)) => self.form.set_value(self.control, 0),
                _ => {}
            },
            Event::Chosen(id, n) if id == self.wallpaper && n <= self.papers.len() => self.action = Some(Action::Wallpaper(n)),
            // Either lays the screen out anew, which closes every window:
            // asked first.
            Event::Chosen(id, n) if id == self.resolution => {
                if let Some(&(width, height)) = self.modes.get(n) {
                    self.pending = Some(Action::Resolution(width, height, true));
                    self.form.ask(&format!("Change to {width} x {height}?"), LAID_OUT, &["Cancel", "Change"]);
                }
            }
            Event::Chosen(id, n) if id == self.text_size => {
                self.pending = Some(Action::TextSize(n));
                self.form.ask("Change the text size?", LAID_OUT, &["Cancel", "Change"]);
            }
            Event::Toggled(id, _) if id == self.dark => self.show_theme(),
            Event::Chosen(id, _) if id == self.accent => self.show_theme(),
            Event::Clicked(id) if id == self.site => self.form.notice("The web viewer opens it: browse os.beecoders.com"),
            _ => {}
        }
        false
    }
}

/// Carry out what the user chose, and save it where the command for it
/// does. Gives what to tell the user, if anything.
pub fn apply(action: Action) -> Result<Option<String>, String> {
    if let Action::StatusPage(_) | Action::FileServer(_) | Action::RemoteDesktop(_) = action {
        return serve(action);
    }
    // The look is the system's too; someone who is no admin has it for
    // this window, until it closes.
    if matches!(action, Action::Look(..)) && !may_change(storage::handle().as_mut()) {
        return Ok(Some(String::from("For this window: an admin chooses for all")));
    }
    // As the remote desktop: not switched on by keys from afar.
    if refused_afar(action, crate::session::current()) {
        return Err(String::from(if matches!(action, Action::AutoUpdate(_)) { FROM_HOST_UPDATES } else { FROM_HOST_AI }));
    }
    let file = match action {
        Action::StatusPage(_) | Action::FileServer(_) | Action::RemoteDesktop(_) => return Ok(None),
        Action::AutoUpdate(_) => UPDATE_FILE,
        Action::Ai(_) => AI_FILE,
        Action::RemoteControl(_) => CONTROL_FILE,
        // With what the form holds: `add_account`, `remove_account`.
        Action::AddUser | Action::RemoveUser(_) | Action::SetPassword => return Ok(None),
        Action::Restart | Action::ShutDown => return power(action),
        Action::Resolution(..) | Action::KeepResolution(..) | Action::TextSize(_) => return screen(action),
        // With the server in the form: `set_clock`.
        Action::SetClock => return Ok(None),
        Action::Look(..) => THEME_FILE,
        // With the picture's path: `set_wallpaper`.
        Action::Wallpaper(_) => return Ok(None),
        Action::Tile(_) => TILE_FILE,
        Action::Layout(_) => LAYOUT_FILE,
        Action::Zone(_) => TIMEZONE_FILE,
        // The volume is the sound card's, until the machine restarts;
        // everyone may set it, as with `sound volume`.
        Action::Volume(percent) => return crate::hda::set_volume(percent).map(|()| None).map_err(|why| format!("Sound: {why}")),
    };
    // The commands for these are for admins once the machine has accounts
    // (`users::needs_admin`); so is this window.
    let mut storage = storage::handle();
    if !may_change(storage.as_mut()) {
        return Err(String::from(ADMINS_ONLY));
    }
    let text = match action {
        Action::Tile(on) => {
            console::set_tiling(on);
            String::from(if on { "on" } else { "off" })
        }
        Action::Layout(layout) => {
            keyboard::set_layout(layout);
            format!("{}\n", layout.id())
        }
        Action::Zone(zone) => {
            time::set_zone(zone);
            crate::clock::refresh();
            format!("{}\n", time::zone_name(zone))
        }
        Action::Look(dark, accent) => {
            set_look((dark, accent));
            look_text((dark, accent))
        }
        Action::AutoUpdate(on) => {
            crate::update::set_auto(on);
            String::from(if on { "auto\n" } else { "off\n" })
        }
        // As `ai on|off`: the kill switch also closes (or allows) the link.
        Action::Ai(on) => {
            crate::aibridge::set_enabled(on);
            String::from(if on { "on\n" } else { "off\n" })
        }
        Action::RemoteControl(on) => {
            crate::aibridge::set_control(on);
            if on {
                crate::hivectl::start();
            }
            String::from(if on { "on\n" } else { "off\n" })
        }
        Action::Volume(_) | Action::StatusPage(_) | Action::FileServer(_) | Action::RemoteDesktop(_) | Action::Wallpaper(_) | Action::AddUser | Action::RemoveUser(_) | Action::SetPassword | Action::Restart | Action::ShutDown | Action::Resolution(..) | Action::KeepResolution(..) | Action::TextSize(_) | Action::SetClock => return Ok(None),
    };
    let Some(mut storage) = storage else { return Ok(Some(String::from("No disk to save it on"))) };
    let mut fs = storage.fs();
    let saved = fs.mkdir_all("/system").and_then(|_| fs.write_file(file, text.as_bytes()));
    drop(fs);
    Ok(Some(String::from(match (saved, storage.persistent) {
        (Ok(()), true) => "Saved",
        (Ok(()), false) => "Set until the machine restarts (RAM disk)",
        (Err(_), _) => "Set, but it could not be saved",
    })))
}

/// Switch the status page, the file server or the remote desktop on or
/// off, as `httpd on|off`, `fileserver on|off` and `vnc on|off` do (they
/// save it themselves): for admins once the machine has accounts, and each
/// on the port it had before (the remote desktop: on its usual one).
fn serve(action: Action) -> Result<Option<String>, String> {
    if !may_change(storage::handle().as_mut()) {
        return Err(String::from(ADMINS_ONLY));
    }
    if let Action::RemoteDesktop(on) = action {
        return remote_desktop(on);
    }
    let (what, on, port) = match action {
        Action::StatusPage(on) => ("Status page", on, crate::httpd::DEFAULT_PORT),
        Action::FileServer(on) => ("File server", on, crate::fileserver::setting().port.unwrap_or(crate::fileserver::DEFAULT_PORT)),
        _ => return Ok(None),
    };
    let port = on.then_some(port);
    match action {
        Action::StatusPage(_) => crate::httpd::set(port, true),
        _ => crate::fileserver::set(port),
    }
    .map_err(|why| format!("{what}: {why}"))?;
    Ok(Some(match port {
        Some(port) => format!("{what} on, port {port}"),
        None => format!("{what} off"),
    }))
}

/// The remote desktop on or off, as `vnc on|off`. The command takes only
/// the console's own window; this one is on the machine's own screen, used
/// with its mouse and keyboard, so it may too, unless keys from the host
/// went into it (remote control): then switching on is refused, as the
/// command is refused afar. A PIN made for it now is said once, in the
/// words given back (the window shows them in a dialog).
fn remote_desktop(on: bool) -> Result<Option<String>, String> {
    if refused_afar(Action::RemoteDesktop(on), crate::session::current()) {
        return Err(String::from(FROM_HOST));
    }
    let port = on.then_some(crate::vnc::DEFAULT_PORT);
    let fresh = crate::vnc::set(port).map_err(|why| format!("Remote desktop: {why}"))?;
    Ok(Some(match (port, fresh) {
        (None, _) => String::from("Remote desktop off"),
        (Some(port), Some(pin)) => pin_words(port, &pin),
        (Some(port), None) => format!("Remote desktop on, port {port}, with the PIN it had"),
    }))
}

/// Why a window the host typed in does not switch automatic updates on.
pub const FROM_HOST_UPDATES: &str = "Keys from afar went to this window: only the machine's own keyboard switches automatic updates on";

/// Why a window the host typed in does not switch the remote desktop on.
pub const FROM_HOST: &str = "Keys from afar went to this window: only the machine's own keyboard switches the remote desktop on";

/// What the dialog says of a new PIN: the first line is its title.
pub fn pin_words(port: u16, pin: &str) -> String {
    format!("Remote desktop on: PIN {pin}\nA VNC viewer reaches port {port} and asks\nfor this PIN as its password. It is shown\nonly now: typing vnc password in the\nconsole's own window makes a new one.")
}

/// The path in `WALLPAPER_FILE`, if a wallpaper is set.
fn saved_wallpaper() -> Option<String> {
    let data = storage::handle()?.fs().read_file(WALLPAPER_FILE).ok()?;
    let path = core::str::from_utf8(&data).ok()?.trim();
    (!path.is_empty()).then(|| String::from(path))
}

/// The paths of the pictures in the home folder (and in the own folder of
/// whoever is logged in at the console), each folder's in name order.
fn home_pictures() -> Vec<String> {
    let Some(mut storage) = storage::handle() else { return Vec::new() };
    let mut folders = alloc::vec![String::from(crate::desk::home())];
    if let Some(user) = crate::users::console_user() {
        folders.push(format!("/home/{}", user.name));
    }
    let mut paths = Vec::new();
    for folder in folders {
        let entries = storage.fs().read_dir(&folder).unwrap_or_default();
        let mut names: Vec<String> = entries.into_iter().map(|entry| entry.name).filter(|name| crate::filemgr::opener(name) == crate::filemgr::Opener::Picture).collect();
        names.sort();
        paths.extend(names.iter().map(|name| crate::filemgr::join(&folder, name)));
    }
    paths
}

/// Put the picture at `path` behind the windows (none: the plain color),
/// and save that as `desktop wallpaper` does: for admins once the machine
/// has accounts.
pub fn set_wallpaper(path: Option<&str>) -> Result<Option<String>, String> {
    let Some(mut storage) = storage::handle() else { return Err(String::from("No disk to read it from")) };
    if !may_change(Some(&mut storage)) {
        return Err(String::from(ADMINS_ONLY));
    }
    // Before a picture is read and unpacked for nothing.
    if crate::display::current().is_none() {
        return Err(String::from("Wallpaper: needs a graphics screen"));
    }
    let saved = match path {
        Some(path) => {
            let picture = crate::view::load(&mut storage, path).map_err(|why| format!("Wallpaper: {why}"))?;
            console::set_wallpaper(Some(picture)).map_err(|why| format!("Wallpaper: {why}"))?;
            let mut fs = storage.fs();
            fs.mkdir_all("/system").and_then(|_| fs.write_file(WALLPAPER_FILE, format!("{path}\n").as_bytes())).is_ok()
        }
        None => {
            console::set_wallpaper(None).map_err(|why| format!("Wallpaper: {why}"))?;
            // No saved wallpaper is fine too.
            let _ = storage.fs().remove(WALLPAPER_FILE);
            true
        }
    };
    Ok(Some(String::from(match (saved, storage.persistent) {
        (true, true) => "Saved",
        (true, false) => "Set until the machine restarts (RAM disk)",
        (false, _) => "Set, but it could not be saved",
    })))
}

/// Make an account, as `useradd` does: for admins once the machine has
/// accounts; the first one is an admin whatever was chosen, and whoever
/// made it at this machine is logged in as it (not keys from afar).
pub fn add_account(name: &str, password: &str, admin: bool) -> Result<Option<String>, String> {
    let Some(mut storage) = storage::handle() else { return Err(String::from("No disk to keep accounts on")) };
    if !may_change(Some(&mut storage)) {
        return Err(String::from(ADMINS_ONLY));
    }
    let mut accounts = crate::users::load(&mut storage);
    let names: Vec<&str> = accounts.iter().map(|user| user.name.as_str()).collect();
    check_account(name, password, password, &names).map_err(String::from)?;
    let first = accounts.is_empty();
    let groups: &[&str] = if admin || first { &[crate::users::ADMIN] } else { &[] };
    let user = crate::users::User::new(name, groups, &crate::users::new_salt(), password);
    accounts.push(user.clone());
    crate::users::save(&mut storage, &accounts)?;
    let _ = storage.fs().mkdir_all(&format!("/home/{name}"));
    drop(storage);
    if first && !crate::session::current().is_some_and(crate::session::from_host) {
        crate::users::set_console_user(Some(user));
        return Ok(Some(format!("Account {name} made, an admin: you are logged in as it")));
    }
    Ok(Some(format!("Account {name} made{}", if groups.is_empty() { "" } else { ", an admin" })))
}

/// Remove an account, as `userdel` does (its home folder stays): for
/// admins; not the last admin while others are left, and not the one
/// logged in here (that would lock this window out).
pub fn remove_account(name: &str) -> Result<Option<String>, String> {
    let Some(mut storage) = storage::handle() else { return Err(String::from("No disk with accounts")) };
    if !may_change(Some(&mut storage)) {
        return Err(String::from(ADMINS_ONLY));
    }
    if crate::users::console_user().is_some_and(|me| me.name == name) {
        return Err(String::from("You are logged in as it: another admin removes it"));
    }
    let mut accounts = crate::users::load(&mut storage);
    let at = accounts.iter().position(|user| user.name == name).ok_or("No such account")?;
    let removed = accounts.remove(at);
    if removed.is_admin() && !accounts.is_empty() && !accounts.iter().any(crate::users::User::is_admin) {
        return Err(String::from("That is the last admin: make another admin first"));
    }
    crate::users::save(&mut storage, &accounts)?;
    Ok(Some(format!("Account {name} removed; its home folder stays")))
}

/// The screen's settings, as `display mode` and `display font` set them:
/// for admins once there are accounts (`users::needs_admin`). A
/// resolution is saved only once kept.
fn screen(action: Action) -> Result<Option<String>, String> {
    let mut storage = storage::handle();
    // Back to the resolution before a trial: never refused.
    if !matches!(action, Action::Resolution(_, _, false)) && !may_change(storage.as_mut()) {
        return Err(String::from(ADMINS_ONLY));
    }
    let save = |storage: Option<&mut storage::Storage>, key: &str, value: &str| storage.map_or("not saved: no disk", |storage| save_display(storage, key, value));
    match action {
        Action::Resolution(width, height, _) => {
            drop(storage);
            console::set_display_mode(width, height).map(|()| None).map_err(|why| format!("{width} x {height}: {}", why.message()))
        }
        Action::KeepResolution(width, height) => {
            let note = save(storage.as_mut(), "mode", &format!("{width}x{height}"));
            Ok(Some(format!("Resolution {width} x {height} ({note})")))
        }
        Action::TextSize(size) => {
            console::set_font(size.min(2));
            let note = save(storage.as_mut(), "font", ["auto", "1", "2"][size.min(2)]);
            Ok(Some(format!("Text size: {} ({note})", TEXT_SIZES[size.min(2)])))
        }
        _ => Ok(None),
    }
}

/// Restart or switch off, as `reboot` and `shutdown` do (and noted in the
/// event log as they note it): for admins once the machine has accounts.
/// Gives back only when refused.
fn power(action: Action) -> Result<Option<String>, String> {
    if !may_change(storage::handle().as_mut()) {
        return Err(String::from("Only an admin may restart or switch off from here"));
    }
    let what = if action == Action::Restart { "reboot" } else { "shutdown" };
    if let Some(mut storage) = storage::handle() {
        crate::eventlog::write(&mut storage.fs(), crate::eventlog::event(what).finish());
    }
    match action {
        Action::Restart => crate::power::reboot(),
        _ => crate::power::shutdown(),
    }
}

/// What is said when someone who is no admin tries.
pub const ADMINS_ONLY: &str = "Only an admin may change this";

/// May whoever is logged in at the console change the system's settings?
/// (Everyone while the machine has no accounts; then the admins: the
/// settings are files in `/system`.)
fn may_change(storage: Option<&mut storage::Storage>) -> bool {
    storage.is_none_or(|storage| crate::users::console_may_change(storage, TILE_FILE).is_ok())
}

/// The thread of the control panel's window: until Esc or its close box.
pub fn run(window: usize) {
    let mut settings = Settings::new(&Facts::now(false, false, false, false));
    run_in(&mut settings, window);
    // However the window ended (its close box, Ctrl+Q, no new window after
    // the screen was laid out): a resolution nobody kept goes back.
    if let Some((width, height)) = settings.trial.take().map(|(before, _)| before) {
        let _ = console::set_display_mode(width, height);
    }
}

fn run_in(settings: &mut Settings, mut window: usize) {
    console::pane_pointer(window);
    // The sound card is asked when "Desktop" opens; one that did not
    // answer is not asked again (a start that fails takes a while).
    let mut silent = false;
    loop {
        let tip_due = settings.form.tick(time::uptime_ms());
        if settings.form.take_dirty() && !console::pane_draw(window, |canvas| settings.form.draw(canvas)) {
            return;
        }
        // A resolution on trial: its time up is waited for as a tip is.
        let trial_due = settings.trial_due();
        let up = |due: Option<u64>| due.is_some_and(|due| time::uptime_ms() >= due);
        // The clock's minute: read again then (only while Desktop is open).
        let clock_due = settings.clock_due(time::now_unix_ms(), time::uptime_ms());
        let due = [tip_due, trial_due, clock_due].into_iter().flatten().min();
        let mut minute = false;
        if let Some(due) = due.filter(|_| !input::pending() && !up(trial_due)) {
            crate::thread::pause(|| input::pending() || time::uptime_ms() >= due);
            minute = !input::pending() && up(clock_due);
            if !input::pending() && !up(trial_due) && !minute {
                continue;
            }
        }
        let mut resized = false;
        // Nobody said Keep in time: as if "Go back".
        let event = if up(trial_due) {
            settings.time_up();
            None
        } else if minute {
            None
        } else { match input::read_key() {
            Key::Ctrl('q') => return,
            Key::Escape if !settings.form.popup() => return,
            Key::Char('q') if !settings.form.typing() && !settings.form.popup() => return,
            Key::Ctrl('d') if session::current().is_none_or(session::is_closed) => return,
            Key::Pointer(x, y, down) => settings.form.pointer(x as usize, y as usize, down),
            Key::Resized => {
                if !console::pane_draw(window, |canvas| settings.form.draw(canvas)) {
                    return;
                }
                resized = true;
                None
            }
            key => settings.form.key(key),
        } };
        // A new size, or word that the system's look changed (another
        // control panel, perhaps): the machine is looked at again.
        // The minute: only the clock's row (the rest stays as it is).
        if minute {
            let now = time::now_unix().map(|unix| clock_text(time::zone(), unix));
            settings.form.set_text(settings.clock, now.as_deref().unwrap_or("No clock"));
        }
        let again = event.is_some_and(|event| settings.event(event)) || resized;
        let mut again = again;
        if let Some(action) = settings.take_action() {
            // Refused (no admin, or the sound card is playing): what was
            // chosen goes back to how the machine is.
            let said = match action {
                Action::Wallpaper(choice) => settings.paper(choice).map_or(Ok(None), set_wallpaper),
                // The network is asked: the window says so first.
                Action::SetClock => {
                    let server = settings.server_text();
                    settings.form.notice("Asking the time server... (Esc stops)");
                    if !console::pane_draw(window, |canvas| settings.form.draw(canvas)) {
                        return;
                    }
                    set_clock(&server).map(|(secs, offset, _)| Some(format!("Clock set: {} ({})", clock_text(time::zone(), secs), clock_was(offset))))
                }
                // The screen laid out anew: every window closed, this one
                // too; it goes on in a new one, on Appearance (asking to
                // keep a resolution on trial, the one before known).
                Action::Resolution(..) | Action::TextSize(_) => {
                    let before = crate::display::current().map(|(_, mode)| (mode.width, mode.height));
                    let said = apply(action);
                    if said.is_ok() {
                        let Ok(new) = crate::desk::reopen(window, "Settings") else {
                            // No window to ask in (too small for one?): the
                            // resolution tried goes back at once.
                            if let (Action::Resolution(_, _, true), Some((width, height))) = (action, before) {
                                let _ = console::set_display_mode(width, height);
                            }
                            return;
                        };
                        window = new;
                        console::pane_pointer(window);
                        settings.form.touch();
                        settings.open_appearance();
                        if let (Action::Resolution(width, height, true), Some(before)) = (action, before) {
                            settings.try_resolution(before, (width, height), time::uptime_ms());
                        }
                    }
                    said
                }
                Action::AddUser | Action::RemoveUser(_) | Action::SetPassword if refused_afar(action, crate::session::current()) => {
                    // A current password typed goes too.
                    settings.clear_account(false);
                    if action == Action::SetPassword {
                        settings.set_changing(None);
                    }
                    Err(String::from(FROM_HOST_USERS))
                }
                Action::SetPassword => match settings.new_password() {
                    Some((name, current, password)) => {
                        let changed = change_password(&name, current.as_deref(), &password);
                        if changed.is_ok() {
                            settings.set_changing(None);
                        } else {
                            // Not the current one: that field empties too.
                            settings.clear_account(false);
                            if current.is_some() {
                                settings.form.set_text(settings.new_name, "");
                                settings.form.set_focus(settings.new_name);
                            }
                        }
                        changed
                    }
                    None => Ok(None),
                },
                Action::AddUser => {
                    let (name, password, admin) = settings.new_account();
                    let made = add_account(&name, &password, admin);
                    // Made: the form is empty again; refused: at least
                    // the passwords do not stay behind.
                    settings.clear_account(made.is_ok());
                    made
                }
                Action::RemoveUser(at) => settings.account(at).map(String::from).map_or(Ok(None), |name| remove_account(&name)),
                _ => apply(action),
            };
            // A service: its port shows beside the switch.
            // The look: what the system's is now, is what this window knows.
            again |= said.is_err() || matches!(action, Action::StatusPage(_) | Action::FileServer(_) | Action::RemoteDesktop(_) | Action::AutoUpdate(_) | Action::Look(..) | Action::Wallpaper(_) | Action::AddUser | Action::RemoveUser(_) | Action::Ai(_) | Action::RemoteControl(_) | Action::Resolution(..) | Action::TextSize(_) | Action::SetClock);
            match said {
                // Words of more than one line (a new PIN): a dialog, to
                // be read before it goes.
                Ok(Some(words)) if words.contains('\n') => {
                    let (title, rest) = words.split_once('\n').unwrap_or((&words, ""));
                    settings.form.ask(title, rest, &["OK"]);
                }
                Ok(Some(words)) | Err(words) => settings.form.notice(&words),
                Ok(None) => {}
            }
        }
        if again {
            let sound = !silent && settings.form.value(settings.sidebar) as usize == DESKTOP;
            let place = settings.form.value(settings.sidebar) as usize;
            let facts = Facts::now(sound, place == APPEARANCE, place == UPDATES, place == STORAGE);
            silent |= sound && facts.volume.is_none();
            settings.show_facts(&facts);
        }
    }
}
