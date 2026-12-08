//! USB disks and sticks: mounted when they are plugged in, let go of when
//! they are pulled out, and the question what to do with a disk the system
//! does not know.
//!
//! A disk that holds BeeFS (on the whole disk, or in a BeeFS partition) is
//! mounted at `/disks/NAME`. The name is the one it got when it was
//! formatted here (kept on the disk, in the sector after the partition
//! table), otherwise `usbN` after its port.
//!
//! Any other disk is never written to on our own account. The first time it
//! is seen the user is asked whether it may be formatted, and under what
//! name: in a window on the desktop (diskui.rs), otherwise at the console's
//! next prompt. "No" is remembered (`/system/usbdisks`), so the same disk is
//! not asked about again; `usbdisk format` asks whenever the user wants.
//!
//! Formatting can make up to three partitions for files (`NAME`, `NAME-2`,
//! `NAME-3`) and one "memory extension": a swap partition (swap.rs) that
//! `swap on usbN`, or the switch in the disk's window, uses as memory.
//!
//! The usb thread calls `poll` every tick; the driver is in xhci.rs.

use crate::install::{self, Contents};
use crate::ring::Global;
use crate::storage::{self, Fs, Storage};
use crate::xhci::{self, DiskInfo, UsbBlock};
use crate::{console, swap, thread};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use beefs::{mbr_partitions, Block, BlockDevice, FileSystem, FsError, FsStats, Partition, BEEFS_PARTITION_TYPE, BLOCK_SIZE};

/// Where the one partition of a disk formatted here starts (1 MiB in, as
/// partitioning tools do).
pub const PART_START: u64 = 2048;
/// The disks the user said to leave alone, one per line.
const KNOWN_FILE: &str = "/system/usbdisks";
const KNOWN_MOST: usize = 64;
/// The label of a disk with one partition (b517), and of one with several.
const LABEL_ONE: &[u8; 8] = b"BEEDISK1";
const LABEL_MAGIC: &[u8; 8] = b"BEEDISK2";
/// Where the names start in the label, and the room each has.
const LABEL_NAMES: usize = 16;
const LABEL_SLOT: usize = 24;
/// The longest name a user gives; a partition's name may add "-2".
pub const NAME_MOST: usize = 16;
const PART_NAME_MOST: usize = NAME_MOST + 2;
/// The most partitions for files on one disk.
pub const MAX_FILE_PARTS: usize = 3;
const MIB: u64 = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Just plugged in: not looked at yet.
    Waiting,
    /// In use: each of its file partitions at `/disks/NAME`.
    Mounted(Vec<String>),
    /// Not a BeeFS disk, and the user was not asked yet: what is on it.
    New(String),
    /// Not a BeeFS disk, and the user said to leave it alone.
    Left(String),
    /// Let go of with `usbdisk eject`: safe to pull out.
    Ejected,
    /// Being formatted.
    Busy,
    Failed(String),
}

struct Disk {
    info: DiskInfo,
    state: State,
    /// Its memory extension (a swap partition): first sector, sectors.
    memory: Option<(u64, u64)>,
    /// Plugged in while the system ran (not there when it started).
    hot: bool,
}

static DISKS: Global<Vec<Disk>> = Global::new(Vec::new());
/// The driver's list as it was when we last looked.
static SEEN: Global<u64> = Global::new(u64::MAX);
/// For the console: (kind for the event log, text).
static NOTICES: Global<VecDeque<(&'static str, String)>> = Global::new(VecDeque::new());
/// New disks the console still has to ask about.
static QUESTIONS: Global<VecDeque<u32>> = Global::new(VecDeque::new());

// --- names, the label and the partition table -------------------------------------

/// What a disk is called on a command line before it has a name: its port.
pub fn handle(port: u8) -> String {
    format!("usb{port}")
}

fn name_ok(name: &str, most: usize) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=most).contains(&name.len()) && name.starts_with(plain) && name.chars().all(|c| plain(c) || c == '-' || c == '_')
}

/// A name for a disk: 1 to 16 of a-z, 0-9, `-` and `_`, starting with a
/// letter or digit (it becomes a folder name).
pub fn valid_name(name: &str) -> bool {
    name_ok(name, NAME_MOST)
}

/// The names of a disk's file partitions: `name`, `name-2`, `name-3`.
pub fn part_names(name: &str, files: usize) -> Vec<String> {
    (1..=files).map(|n| if n == 1 { String::from(name) } else { format!("{name}-{n}") }).collect()
}

/// What to make of a disk: its partitions as (type, first sector,
/// sectors), the ones for files first, then the memory extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub parts: Vec<(u8, u64, u64)>,
}

impl Layout {
    pub fn files(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.parts.iter().filter(|p| p.0 == BEEFS_PARTITION_TYPE).map(|p| (p.1, p.2))
    }
}

/// Divide a disk of `sectors` sectors: `files` partitions of the same size
/// for files (1 to 3) and, if `memory_mib` is not 0, that much at the end
/// as memory extension. Everything in whole MiB, from 1 MiB on, within the
/// 2 TiB a partition table can say. `None`: it does not fit.
pub fn layout(sectors: u64, files: usize, memory_mib: u64) -> Option<Layout> {
    if !(1..=MAX_FILE_PARTS).contains(&files) || (1..4).contains(&memory_mib) {
        return None;
    }
    let end = sectors.min(u32::MAX as u64) / MIB * MIB;
    let memory = memory_mib.checked_mul(MIB)?;
    let each = end.checked_sub(PART_START)?.checked_sub(memory)? / files as u64 / MIB * MIB;
    if each < MIB {
        return None;
    }
    let mut parts: Vec<(u8, u64, u64)> = (0..files as u64).map(|n| (BEEFS_PARTITION_TYPE, PART_START + n * each, each)).collect();
    if memory > 0 {
        parts.push((swap::PARTITION_TYPE, end - memory, memory));
    }
    Some(Layout { parts })
}

/// The sector that keeps the names of a disk's partitions (sector 1,
/// between the partition table and the first partition): name N belongs
/// to entry N of the table.
pub fn label_encode(names: &[String]) -> Block {
    let mut block = [0u8; BLOCK_SIZE];
    block[..8].copy_from_slice(LABEL_MAGIC);
    for (n, name) in names.iter().take(4).enumerate() {
        let name = &name.as_bytes()[..name.len().min(PART_NAME_MOST)];
        let at = LABEL_NAMES + n * LABEL_SLOT;
        block[at] = name.len() as u8;
        block[at + 1..at + 1 + name.len()].copy_from_slice(name);
    }
    block
}

/// The names in such a sector: for each entry of the partition table, if
/// it has a valid one. Anything else there gives no names.
pub fn label_decode(block: &Block) -> [Option<String>; 4] {
    let mut names = [None, None, None, None];
    let name_at = |at: usize, most: usize| {
        let len = block[at] as usize;
        let name = core::str::from_utf8(block.get(at + 1..at + 1 + len.min(most))?).ok()?;
        (len <= most && name_ok(name, most)).then(|| String::from(name))
    };
    if &block[..8] == LABEL_ONE {
        names[0] = name_at(8, NAME_MOST);
    } else if &block[..8] == LABEL_MAGIC {
        for (n, name) in names.iter_mut().enumerate() {
            *name = name_at(LABEL_NAMES + n * LABEL_SLOT, PART_NAME_MOST);
        }
    }
    names
}

/// The partition table for a layout.
pub fn table(layout: &Layout) -> Block {
    let mut block = [0u8; BLOCK_SIZE];
    for (n, &(kind, first, sectors)) in layout.parts.iter().take(4).enumerate() {
        let entry = &mut block[446 + n * 16..462 + n * 16];
        // Start and end as "too large to say in cylinders": the sector numbers count.
        entry[1..4].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
        entry[4] = kind;
        entry[5..8].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
        entry[8..12].copy_from_slice(&(first as u32).to_le_bytes());
        entry[12..16].copy_from_slice(&(sectors as u32).to_le_bytes());
    }
    block[510] = 0x55;
    block[511] = 0xAA;
    block
}

/// `name`, or `name-2` ... `name-9` if it is taken.
pub fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    if !taken(name) {
        return Some(String::from(name));
    }
    (2..10).map(|n| format!("{name}-{n}")).find(|n| !taken(n))
}

// --- the disks the user said to leave alone ---------------------------------------

pub fn known_has(list: &str, id: &str) -> bool {
    !id.is_empty() && list.lines().any(|line| line == id)
}

/// The list with `id` added at the end; the oldest go when it gets long.
pub fn known_add(list: &str, id: &str) -> String {
    let mut ids: Vec<&str> = list.lines().filter(|line| !line.is_empty() && *line != id).collect();
    if !id.is_empty() && !id.contains('\n') {
        ids.push(id);
    }
    let skip = ids.len().saturating_sub(KNOWN_MOST);
    ids[skip..].iter().map(|id| format!("{id}\n")).collect()
}

pub fn known_remove(list: &str, id: &str) -> String {
    list.lines().filter(|line| !line.is_empty() && *line != id).map(|id| format!("{id}\n")).collect()
}

fn known_list(storage: &mut Storage) -> String {
    storage.fs().read_file(KNOWN_FILE).ok().and_then(|d| String::from_utf8(d).ok()).unwrap_or_default()
}

fn known_save(storage: &mut Storage, list: &str) {
    let mut fs = storage.fs();
    let _ = fs.mkdir_all("/system");
    let _ = fs.write_file(KNOWN_FILE, list.as_bytes());
}

// --- what is plugged in ------------------------------------------------------------

fn position(uid: u32) -> Option<usize> {
    DISKS.get().iter().position(|d| d.info.uid == uid)
}

fn set_state(uid: u32, state: State) {
    if let Some(at) = position(uid) {
        DISKS.get()[at].state = state;
    }
}

fn notice(kind: &'static str, text: String) {
    let notices = NOTICES.get();
    if notices.len() >= 16 {
        notices.pop_front();
    }
    notices.push_back((kind, text));
}

/// The next thing that happened, for the console to show.
pub fn take_notice() -> Option<(&'static str, String)> {
    NOTICES.get().pop_front()
}

/// The next new disk the console should ask about.
pub fn take_question() -> Option<u32> {
    QUESTIONS.get().pop_front()
}

/// Is there something the console has not shown yet?
pub fn news() -> bool {
    !NOTICES.get().is_empty() || !QUESTIONS.get().is_empty()
}

fn describe(info: &DiskInfo) -> String {
    format!("\"{}\", {}", info.model, install::size_text(info.sectors))
}

/// What is on a disk that is not BeeFS, in words; and whether that is nothing.
fn contents(uid: u32) -> Result<(String, bool), FsError> {
    Ok(match install::inspect(&mut UsbBlock(uid))? {
        Contents::Empty => (String::from("nothing (it is empty)"), true),
        Contents::Unfinished => (String::from("an install that was not finished"), false),
        Contents::Installed { .. } => (String::from("BeeCodersOs with its boot partition"), false),
        Contents::BeeFsDisk => (String::from("a BeeFS disk"), false),
        Contents::Other(what) => (what, false),
    })
}

/// Mount one BeeFS partition under the name wanted (or the next free one like it).
fn mount_part(part: Partition<UsbBlock>, wanted: &str, storage: &mut Storage) -> Result<String, FsError> {
    let fs: Fs = FileSystem::mount(Box::new(part) as Box<dyn BlockDevice>)?;
    let mut mounts = storage.fs();
    let name = free_name(wanted, |n| mounts.has_extra(n)).ok_or(FsError::AlreadyExists)?;
    mounts.mount_extra(&name, fs)?;
    Ok(name)
}

/// Look at a disk and mount what it holds of BeeFS. Also gives where its
/// memory extension is, if it has one.
fn open(info: &DiskInfo, storage: &mut Storage) -> Result<(State, Option<(u64, u64)>), FsError> {
    let mut sector0 = [0u8; BLOCK_SIZE];
    UsbBlock(info.uid).read_block(0, &mut sector0)?;
    let memory = swap::find_partition(&sector0, info.sectors);
    // Our own partitions, each with its place in the table (the label has a name for it).
    let ours: Vec<(usize, u64, u64)> = mbr_partitions(&sector0)
        .map(|parts| parts.into_iter().enumerate().filter(|(_, p)| p.0 == BEEFS_PARTITION_TYPE && p.1 > 0 && p.2 > 0).map(|(n, p)| (n, p.1, p.2)).collect())
        .unwrap_or_default();
    let mut mounted = Vec::new();
    if ours.is_empty() {
        // BeeFS over the whole disk, or in a partition of a GPT.
        let (mut part, _) = Partition::beefs_or_whole(UsbBlock(info.uid))?;
        if FileSystem::probe(&mut part)? {
            mounted.push(mount_part(part, &handle(info.port), storage)?);
        }
    } else {
        let mut label = [0u8; BLOCK_SIZE];
        UsbBlock(info.uid).read_block(1, &mut label)?;
        let names = label_decode(&label);
        for (n, first, sectors) in ours {
            let Ok(mut part) = Partition::new(UsbBlock(info.uid), first, sectors) else { continue };
            if !FileSystem::probe(&mut part)? {
                continue;
            }
            let wanted = names[n].clone().unwrap_or_else(|| part_names(&handle(info.port), n + 1).pop().unwrap_or_default());
            mounted.push(mount_part(part, &wanted, storage)?);
        }
    }
    if !mounted.is_empty() {
        return Ok((State::Mounted(mounted), memory));
    }
    let (what, _) = contents(info.uid)?;
    let state = if known_has(&known_list(storage), &info.id) { State::Left(what) } else { State::New(what) };
    Ok((state, memory))
}

/// `disk "a"` or `disks "a", "a-2"`.
fn quoted(names: &[String]) -> String {
    let all: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    format!("disk{} {}", if names.len() == 1 { "" } else { "s" }, all.join(", "))
}

/// `/disks/a` or `/disks/a, /disks/a-2`.
fn places(names: &[String]) -> String {
    names.iter().map(|n| storage::disk_dir(n)).collect::<Vec<_>>().join(", ")
}

/// Look at a disk that was plugged in (or let go of): mount it, or find out
/// what it is. `quiet`: whoever asked tells the user themselves.
fn look(uid: u32, quiet: bool) {
    let Some(mut storage) = storage::handle() else { return };
    let Some(at) = position(uid) else { return };
    let (info, hot) = (DISKS.get()[at].info.clone(), DISKS.get()[at].hot);
    let (state, memory) = match open(&info, &mut storage) {
        Ok(found) => found,
        Err(e) => (State::Failed(format!("{e}")), None),
    };
    if let Some(at) = position(uid) {
        (DISKS.get()[at].state, DISKS.get()[at].memory) = (state.clone(), memory);
    }
    if quiet {
        return;
    }
    let (name, what) = (handle(info.port), describe(&info));
    match state {
        State::Mounted(names) => {
            let are = if names.len() == 1 { "is" } else { "are" };
            notice("connected", format!("{} ({what}) {are} at {}", quoted(&names), places(&names)));
            // Plugged in while somebody is there: show it. (At boot it is simply there.)
            if hot && console::desktop_on() {
                let _ = crate::desk::open_disk_dialog(uid);
            }
        }
        State::New(on_it) => {
            notice("new", format!("new USB disk {name} ({what}); on it now: {on_it}"));
            // On the desktop a window asks; otherwise the console does, at its next prompt.
            if !console::desktop_on() || crate::desk::open_disk_dialog(uid).is_err() {
                QUESTIONS.get().push_back(uid);
            }
        }
        State::Left(_) => {
            notice("left", format!("USB disk {name} ({what}) is not a BeeCodersOs disk and is left alone ('usbdisk format {name}' asks again)"));
            // Plugged in by somebody at the desktop: its window shows it all the
            // same (at boot, and at the console, a disk left alone stays quiet).
            if hot && console::desktop_on() {
                let _ = crate::desk::open_disk_dialog(uid);
            }
        }
        State::Failed(why) => notice("failed", format!("USB disk {name} ({what}) cannot be used: {why}")),
        _ => {}
    }
}

/// Is the swap memory that is on now this disk's?
fn memory_in_use(port: u8) -> bool {
    swap::status().is_some_and(|status| status.name == handle(port))
}

/// A disk is gone: let go of its file systems.
fn removed(disk: Disk) {
    QUESTIONS.get().retain(|uid| *uid != disk.info.uid);
    let name = handle(disk.info.port);
    if memory_in_use(disk.info.port) {
        match swap::off() {
            Ok(()) => notice("memory", format!("the memory extension on {name} is off: its disk was unplugged")),
            Err(_) => notice("memory", format!("{name} was unplugged while its memory extension was in use: what used it will fail")),
        }
    }
    match disk.state {
        State::Mounted(names) => {
            if let Some(mut storage) = storage::handle() {
                for name in &names {
                    drop(storage.fs().unmount_extra(name));
                }
            }
            notice("removed", format!("{} {} unplugged", quoted(&names), if names.len() == 1 { "was" } else { "were" }));
        }
        State::Ejected | State::Waiting => {}
        _ => notice("removed", format!("USB disk {name} was unplugged")),
    }
}

/// Bring our list in line with the driver's: called by the usb thread,
/// every tick. Does nothing when nothing changed.
pub fn poll() {
    let version = xhci::disks_version();
    let waiting = DISKS.get().iter().any(|d| d.state == State::Waiting);
    if version == *SEEN.get() && !waiting {
        return;
    }
    *SEEN.get() = version;
    let now = xhci::disks();
    let mut at = 0;
    while at < DISKS.get().len() {
        if now.iter().any(|d| d.uid == DISKS.get()[at].info.uid) {
            at += 1;
        } else {
            removed(DISKS.get().remove(at));
        }
    }
    // After the first look at the ports, a new disk was plugged in by somebody.
    let hot = *crate::usb::READY.get();
    for info in now {
        if position(info.uid).is_none() {
            DISKS.get().push(Disk { info, state: State::Waiting, memory: None, hot });
        }
    }
    if storage::handle().is_none() {
        return; // the system's own disk first
    }
    let fresh: Vec<u32> = DISKS.get().iter().filter(|d| d.state == State::Waiting).map(|d| d.info.uid).collect();
    for uid in fresh {
        look(uid, false);
    }
}

/// The disk a word on a command line means: `usbN`, or a name it is mounted under.
pub fn find(word: &str) -> Option<u32> {
    let disks = DISKS.get();
    let by_name = disks.iter().find(|d| matches!(&d.state, State::Mounted(names) if names.iter().any(|n| n == word)));
    by_name.or_else(|| disks.iter().find(|d| handle(d.info.port) == word)).map(|d| d.info.uid)
}

/// What `usbdisk` shows: a line for each disk.
pub fn list() -> Vec<String> {
    let lines: Vec<String> = DISKS
        .get()
        .iter()
        .map(|d| {
            let name = handle(d.info.port);
            let mut state = match &d.state {
                State::Waiting => String::from("just plugged in"),
                State::Mounted(names) => format!("{} at {}", quoted(names), places(names)),
                State::New(what) => format!("new, holds {what}: 'usbdisk format {name}' makes it a BeeCodersOs disk"),
                State::Left(what) => format!("left alone, holds {what} ('usbdisk format {name}' makes it a BeeCodersOs disk)"),
                State::Ejected => format!("ejected: safe to unplug ('usbdisk mount {name}' brings it back)"),
                State::Busy => String::from("being formatted"),
                State::Failed(why) => format!("not usable: {why}"),
            };
            if let Some((_, sectors)) = d.memory {
                let used = if memory_in_use(d.info.port) { "in use" } else { "not in use: 'swap on " };
                let hint = if memory_in_use(d.info.port) { String::new() } else { format!("{name}'") };
                state += &format!("; memory extension of {} ({used}{hint})", install::size_text(sectors));
            }
            format!("{name}: {}: {state}", describe(&d.info))
        })
        .collect();
    if lines.is_empty() {
        return alloc::vec![String::from("no USB disk is plugged in ('lsusb' lists all USB devices)")];
    }
    lines
}

/// What a window shows of a disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub uid: u32,
    pub port: u8,
    pub model: String,
    pub sectors: u64,
    pub state: State,
    /// Its mounted partitions: name, and how full.
    pub parts: Vec<(String, FsStats)>,
    /// Its memory extension in MiB, and whether it is in use.
    pub memory_mib: Option<u64>,
    pub memory_on: bool,
    /// Swap memory is on, on another disk: this one cannot be used too.
    pub memory_elsewhere: bool,
    /// Is there nothing on it? (Only asked for a disk that is not ours.)
    pub empty: bool,
}

pub fn view(uid: u32) -> Option<View> {
    let at = position(uid)?;
    let d = &DISKS.get()[at];
    let (info, state, memory) = (d.info.clone(), d.state.clone(), d.memory);
    let mut parts = Vec::new();
    if let (State::Mounted(names), Some(mut storage)) = (&state, storage::handle()) {
        let stats = storage.fs().extra_stats();
        parts = stats.into_iter().filter(|(name, _)| names.contains(name)).collect();
    }
    let empty = matches!(state, State::New(_) | State::Left(_)) && contents(uid).is_ok_and(|(_, empty)| empty);
    let memory_on = memory_in_use(info.port);
    Some(View {
        uid,
        port: info.port,
        model: info.model,
        sectors: info.sectors,
        state,
        parts,
        memory_mib: memory.map(|(_, sectors)| sectors / MIB),
        memory_on,
        memory_elsewhere: swap::is_on() && !memory_on,
        empty,
    })
}

/// Use a disk's memory extension as memory (swap.rs). Returns its size in MiB.
pub fn memory_on(uid: u32) -> Result<u64, String> {
    let at = position(uid).ok_or("the disk is gone")?;
    let (port, memory) = (DISKS.get()[at].info.port, DISKS.get()[at].memory);
    let name = handle(port);
    let (first, sectors) = memory.ok_or_else(|| format!("{name} has no memory extension (formatting it can make one)"))?;
    Ok(swap::on_device(Box::new(UsbBlock(uid)), first, sectors, &name)?)
}

/// Stop using a disk's memory extension. Refused while something uses that memory.
pub fn memory_off(uid: u32) -> Result<(), String> {
    let at = position(uid).ok_or("the disk is gone")?;
    if !memory_in_use(DISKS.get()[at].info.port) {
        return Ok(());
    }
    swap::off().map_err(String::from)
}

/// Let go of a mounted disk so that it can be pulled out: what the disk
/// still holds in memory goes to it first. Returns its names.
pub fn eject(word: &str) -> Result<Vec<String>, String> {
    let uid = find(word).ok_or_else(|| format!("no USB disk called {word} ('usbdisk' lists them)"))?;
    let at = position(uid).ok_or("the disk is gone")?;
    let State::Mounted(names) = DISKS.get()[at].state.clone() else {
        return Err(format!("{word} is not mounted"));
    };
    memory_off(uid).map_err(|why| format!("its memory extension cannot be switched off: {why}"))?;
    let mut storage = storage::handle().ok_or("no file system is mounted")?;
    let mut flushed = Ok(());
    for name in &names {
        if let Some(mut fs) = storage.fs().unmount_extra(name) {
            flushed = flushed.and(fs.device().flush());
        }
    }
    set_state(uid, State::Ejected);
    match flushed {
        Err(e) => Err(format!("{} let go of, but the disk did not confirm its last writes: {e}", quoted(&names))),
        Ok(()) => Ok(names),
    }
}

/// Look again at a disk that was ejected (or could not be used): mount it
/// if it holds BeeFS. Returns what became of it.
pub fn mount(word: &str) -> Result<String, String> {
    let uid = find(word).ok_or_else(|| format!("no USB disk called {word} ('usbdisk' lists them)"))?;
    let at = position(uid).ok_or("the disk is gone")?;
    match &DISKS.get()[at].state {
        State::Mounted(names) => return Err(format!("it is mounted already, at {}", places(names))),
        State::Busy => return Err(String::from("it is being formatted")),
        _ => {}
    }
    look(uid, true);
    let at = position(uid).ok_or("the disk is gone")?;
    match &DISKS.get()[at].state {
        State::Mounted(names) => Ok(format!("{} {} at {}", quoted(names), if names.len() == 1 { "is" } else { "are" }, places(names))),
        State::Failed(why) => Err(format!("it cannot be used: {why}")),
        _ => Err(format!("it is not a BeeCodersOs disk ('usbdisk format {word}' makes it one)")),
    }
}

/// The user said no: leave the disk alone, and do not ask about it again.
pub fn leave(uid: u32) {
    let Some(at) = position(uid) else { return };
    let (id, state) = (DISKS.get()[at].info.id.clone(), DISKS.get()[at].state.clone());
    let State::New(what) = state else { return };
    set_state(uid, State::Left(what));
    if let Some(mut storage) = storage::handle() {
        let list = known_add(&known_list(&mut storage), &id);
        known_save(&mut storage, &list);
    }
}

// --- formatting --------------------------------------------------------------------

/// Formatting writes its tables one block at a time, millions of them on a
/// large disk: this hands them to the disk in runs, lets the other threads
/// have a turn after each run, and tells how many blocks went.
struct Gather<'a, D: BlockDevice> {
    dev: D,
    first: u64,
    run: Vec<Block>,
    wrote: &'a mut dyn FnMut(u64),
}

const GATHER_RUN: usize = 128;

impl<D: BlockDevice> Gather<'_, D> {
    fn send(&mut self) -> Result<(), FsError> {
        if self.run.is_empty() {
            return Ok(());
        }
        self.dev.write_blocks(self.first, &self.run)?;
        (self.wrote)(self.run.len() as u64);
        self.run.clear();
        thread::still_working();
        thread::yield_now();
        Ok(())
    }
}

impl<D: BlockDevice> BlockDevice for Gather<'_, D> {
    fn block_count(&self) -> u64 {
        self.dev.block_count()
    }

    fn read_block(&mut self, index: u64, buf: &mut Block) -> Result<(), FsError> {
        self.send()?;
        self.dev.read_block(index, buf)
    }

    fn write_block(&mut self, index: u64, buf: &Block) -> Result<(), FsError> {
        if !self.run.is_empty() && index != self.first + self.run.len() as u64 {
            self.send()?;
        }
        if self.run.is_empty() {
            self.first = index;
        }
        self.run.push(*buf);
        if self.run.len() >= GATHER_RUN {
            self.send()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), FsError> {
        self.send()?;
        self.dev.flush()
    }
}

/// How many blocks formatting a partition of `len` blocks writes, about:
/// a bit for every block, an inode for every eight.
pub fn format_blocks(len: u64) -> u64 {
    len.div_ceil(4096) + (len / 8).div_ceil(8).max(1) + 2
}

/// Make `dev` a BeeCodersOs disk with this layout: BeeFS in every
/// partition for files, `names` kept for them. The partition table is
/// taken away first and written last, so a disk pulled out halfway is a
/// disk without a table, not half a disk. `progress` hears 10, 20, ... 100.
pub fn format_device<D: BlockDevice + Clone>(mut dev: D, names: &[String], layout: &Layout, mut progress: impl FnMut(u32)) -> Result<(), FsError> {
    if layout.parts.last().is_none_or(|p| p.1 + p.2 > dev.block_count()) || layout.files().count() != names.len() {
        return Err(FsError::DeviceTooSmall);
    }
    let zero = [0u8; BLOCK_SIZE];
    dev.write_block(0, &zero)?;
    dev.write_block(1, &zero)?;
    let total: u64 = layout.files().map(|(_, sectors)| format_blocks(sectors)).sum();
    let (mut written, mut shown) = (0u64, 0u32);
    let mut wrote = |blocks: u64| {
        written += blocks;
        let percent = (written * 100 / total.max(1)).min(100) as u32 / 10 * 10;
        if percent > shown {
            shown = percent;
            progress(percent);
        }
    };
    for (first, sectors) in layout.files() {
        let part = Partition::new(dev.clone(), first, sectors)?;
        let gather = Gather { dev: part, first: 0, run: Vec::new(), wrote: &mut wrote };
        FileSystem::format(gather)?.into_device().flush()?;
    }
    dev.write_block(1, &label_encode(names))?;
    dev.write_block(0, &table(layout))?;
    dev.flush()
}

/// Format a disk that is plugged in: `files` partitions for files called
/// `name`, `name-2`, ..., and `memory_mib` MiB of memory extension (0:
/// none). Then mount it. Whoever calls has asked the user. Returns the
/// names it is mounted under.
pub fn format(uid: u32, name: &str, files: usize, memory_mib: u64, progress: impl FnMut(u32)) -> Result<Vec<String>, String> {
    let at = position(uid).ok_or("the disk is gone")?;
    let (info, state) = (DISKS.get()[at].info.clone(), DISKS.get()[at].state.clone());
    match state {
        State::New(_) | State::Left(_) | State::Ejected | State::Failed(_) => {}
        State::Mounted(names) => return Err(format!("{} in use: eject first", quoted(&names))),
        _ => return Err(String::from("the disk is busy")),
    }
    if !valid_name(name) {
        return Err(format!("a name is 1 to {NAME_MOST} of a-z, 0-9, - and _, starting with a letter or digit"));
    }
    if memory_in_use(info.port) {
        return Err(String::from("its memory extension is in use: 'swap off' first"));
    }
    let layout = layout(info.sectors, files, memory_mib).ok_or("the disk is too small for that")?;
    set_state(uid, State::Busy);
    let done = format_device(UsbBlock(uid), &part_names(name, files), &layout, progress);
    if position(uid).is_none() {
        return Err(String::from("the disk was unplugged while it was formatted"));
    }
    if let Err(e) = done {
        set_state(uid, State::Failed(format!("formatting failed: {e}")));
        return Err(format!("formatting failed: {e}; the disk has no partition table now"));
    }
    if let Some(mut storage) = storage::handle() {
        let list = known_list(&mut storage);
        if known_has(&list, &info.id) {
            known_save(&mut storage, &known_remove(&list, &info.id));
        }
    }
    look(uid, true);
    match position(uid).map(|at| DISKS.get()[at].state.clone()) {
        Some(State::Mounted(names)) => Ok(names),
        Some(State::Failed(why)) => Err(format!("the disk was formatted, but cannot be used: {why}")),
        _ => Err(String::from("the disk was formatted, but is gone now")),
    }
}

fn yes(answer: Option<String>) -> bool {
    answer.is_some_and(|t| t.trim().eq_ignore_ascii_case("yes"))
}

/// Ask whether a disk may be formatted and what to call it, and do it:
/// one partition for files over all of it. Talks through `print!` and the
/// keyboard, for the console (the desktop has a window: diskui.rs).
pub fn ask(uid: u32) {
    use crate::shell::Shell;
    let Some(at) = position(uid) else { return println!("The disk is gone.") };
    let (info, state) = (DISKS.get()[at].info.clone(), DISKS.get()[at].state.clone());
    let name = handle(info.port);
    match &state {
        State::Mounted(names) => return println!("Disk \"{0}\" is in use: 'usbdisk eject {0}' first.", names[0]),
        State::Busy | State::Waiting => return println!("The disk is busy: try again in a moment."),
        _ => {}
    }
    let (what, empty) = match (&state, contents(uid)) {
        (State::Ejected, Ok(_)) => (String::from("a BeeCodersOs disk, maybe with files"), false),
        (_, Ok(found)) => found,
        (_, Err(e)) => return println!("The disk cannot be read: {e}"),
    };
    println!("USB disk {name}: {}", describe(&info));
    println!("  on it now: {what}");
    println!("BeeCodersOs can use it once it is formatted.");
    println!("Formatting ERASES EVERYTHING on it: there is no undo.");
    let agreed = if empty {
        yes(Shell::question("Format it? Type yes to go on:"))
    } else {
        let sentence = install::erase_sentence(info.sectors, &info.model);
        Shell::question(&format!("To format it, type exactly:  {sentence}\n>")).is_some_and(|t| install::sentence_matches(&t, &sentence))
    };
    if !agreed {
        leave(uid);
        println!("Nothing was changed: the disk is left alone.");
        return println!("'usbdisk format {name}' asks again.");
    }
    let mut wanted = None;
    for _ in 0..3 {
        let Some(typed) = Shell::question(&format!("A name for the disk (a-z, 0-9, - and _; Enter: {name}):")) else { break };
        let typed = typed.trim().to_ascii_lowercase();
        let typed = if typed.is_empty() { name.clone() } else { typed };
        if valid_name(&typed) {
            wanted = Some(typed);
            break;
        }
        println!("  That cannot be a name: 1 to {NAME_MOST} of a-z, 0-9, - and _,");
        println!("  starting with a letter or digit.");
    }
    let Some(wanted) = wanted else { return println!("Nothing was changed.") };
    print!("Formatting:");
    let done = format(uid, &wanted, 1, 0, |percent| print!(" {percent}%"));
    println!();
    match done {
        Ok(names) => println!("Disk \"{}\" is ready: {}", names[0], places(&names)),
        Err(why) => println!("The disk is not ready: {why}."),
    }
}
