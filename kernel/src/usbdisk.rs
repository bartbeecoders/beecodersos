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
//! name: in a window on the desktop, otherwise at the console's next prompt.
//! "No" is remembered (`/system/usbdisks`), so the same disk is not asked
//! about again; `usbdisk format` asks whenever the user wants.
//!
//! The usb thread calls `poll` every tick; the driver is in xhci.rs.

use crate::install::{self, Contents};
use crate::ring::Global;
use crate::storage::{self, Fs, Storage};
use crate::xhci::{self, DiskInfo, UsbBlock};
use crate::{console, thread};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use beefs::{Block, BlockDevice, FileSystem, FsError, Partition, BEEFS_PARTITION_TYPE, BLOCK_SIZE};

/// Where the one partition of a disk formatted here starts (1 MiB in, as
/// partitioning tools do).
pub const PART_START: u64 = 2048;
/// The disks the user said to leave alone, one per line.
const KNOWN_FILE: &str = "/system/usbdisks";
const KNOWN_MOST: usize = 64;
const LABEL_MAGIC: &[u8; 8] = b"BEEDISK1";
pub const NAME_MOST: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Just plugged in: not looked at yet.
    Waiting,
    /// In use, at `/disks/NAME`.
    Mounted(String),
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

/// A name for a disk: 1 to 16 of a-z, 0-9, `-` and `_`, starting with a
/// letter or digit (it becomes a folder name).
pub fn valid_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=NAME_MOST).contains(&name.len()) && name.starts_with(plain) && name.chars().all(|c| plain(c) || c == '-' || c == '_')
}

/// The sector that keeps a disk's name (sector 1, between the partition
/// table and the partition).
pub fn label_encode(name: &str) -> Block {
    let mut block = [0u8; BLOCK_SIZE];
    block[..8].copy_from_slice(LABEL_MAGIC);
    let name = &name.as_bytes()[..name.len().min(NAME_MOST)];
    block[8] = name.len() as u8;
    block[9..9 + name.len()].copy_from_slice(name);
    block
}

/// The name in such a sector, if it is one and the name is a valid one.
pub fn label_decode(block: &Block) -> Option<String> {
    let len = block[8] as usize;
    if &block[..8] != LABEL_MAGIC || len > NAME_MOST {
        return None;
    }
    let name = core::str::from_utf8(&block[9..9 + len]).ok()?;
    valid_name(name).then(|| String::from(name))
}

/// A partition table with one BeeFS partition of `len` sectors.
pub fn table(len: u32) -> Block {
    let mut block = [0u8; BLOCK_SIZE];
    let entry = &mut block[446..462];
    // Start and end as "too large to say in cylinders": the sector numbers count.
    entry[1..4].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    entry[4] = BEEFS_PARTITION_TYPE;
    entry[5..8].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    entry[8..12].copy_from_slice(&(PART_START as u32).to_le_bytes());
    entry[12..16].copy_from_slice(&len.to_le_bytes());
    block[510] = 0x55;
    block[511] = 0xAA;
    block
}

/// How many sectors of a disk the partition gets; `None`: too small to be of use.
pub fn partition_len(sectors: u64) -> Option<u32> {
    let len = sectors.checked_sub(PART_START)?.min(u32::MAX as u64) as u32;
    (len >= 2048).then_some(len)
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

/// Look at a disk and mount it if it holds BeeFS.
fn open(info: &DiskInfo, storage: &mut Storage) -> Result<State, FsError> {
    let (mut part, partitioned) = Partition::beefs_or_whole(UsbBlock(info.uid))?;
    if !FileSystem::probe(&mut part)? {
        let (what, _) = contents(info.uid)?;
        return Ok(if known_has(&known_list(storage), &info.id) { State::Left(what) } else { State::New(what) });
    }
    let mut label = [0u8; BLOCK_SIZE];
    if partitioned {
        UsbBlock(info.uid).read_block(1, &mut label)?;
    }
    let fs: Fs = FileSystem::mount(Box::new(part) as Box<dyn BlockDevice>)?;
    let mut mounts = storage.fs();
    let wanted = label_decode(&label).unwrap_or_else(|| handle(info.port));
    let name = free_name(&wanted, |n| mounts.has_extra(n)).ok_or(FsError::AlreadyExists)?;
    mounts.mount_extra(&name, fs)?;
    Ok(State::Mounted(name))
}

/// Look at a disk that was plugged in (or let go of): mount it, or find out
/// what it is. `quiet`: whoever asked tells the user themselves.
fn look(uid: u32, quiet: bool) {
    let Some(mut storage) = storage::handle() else { return };
    let Some(at) = position(uid) else { return };
    let info = DISKS.get()[at].info.clone();
    let state = open(&info, &mut storage).unwrap_or_else(|e| State::Failed(format!("{e}")));
    set_state(uid, state.clone());
    if quiet {
        return;
    }
    let (name, what) = (handle(info.port), describe(&info));
    match state {
        State::Mounted(disk) => notice("connected", format!("disk \"{disk}\" ({what}) is at {}", storage::disk_dir(&disk))),
        State::New(on_it) => {
            notice("new", format!("new USB disk {name} ({what}); on it now: {on_it}"));
            // On the desktop a window asks; otherwise the console does, at its next prompt.
            if !console::desktop_on() || crate::desk::open_disk_question(uid).is_err() {
                QUESTIONS.get().push_back(uid);
            }
        }
        State::Left(_) => notice("left", format!("USB disk {name} ({what}) is not a BeeCodersOs disk and is left alone ('usbdisk format {name}' asks again)")),
        State::Failed(why) => notice("failed", format!("USB disk {name} ({what}) cannot be used: {why}")),
        _ => {}
    }
}

/// A disk is gone: let go of its file system.
fn removed(disk: Disk) {
    QUESTIONS.get().retain(|uid| *uid != disk.info.uid);
    match disk.state {
        State::Mounted(name) => {
            if let Some(mut storage) = storage::handle() {
                drop(storage.fs().unmount_extra(&name));
            }
            notice("removed", format!("disk \"{name}\" was unplugged"));
        }
        State::Ejected | State::Waiting => {}
        _ => notice("removed", format!("USB disk {} was unplugged", handle(disk.info.port))),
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
    for info in now {
        if position(info.uid).is_none() {
            DISKS.get().push(Disk { info, state: State::Waiting });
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

/// The disk a word on a command line means: `usbN`, or the name it is mounted under.
pub fn find(word: &str) -> Option<u32> {
    let disks = DISKS.get();
    let by_name = disks.iter().find(|d| matches!(&d.state, State::Mounted(name) if name == word));
    by_name.or_else(|| disks.iter().find(|d| handle(d.info.port) == word)).map(|d| d.info.uid)
}

/// What `usbdisk` shows: a line for each disk.
pub fn list() -> Vec<String> {
    let lines: Vec<String> = DISKS
        .get()
        .iter()
        .map(|d| {
            let name = handle(d.info.port);
            let state = match &d.state {
                State::Waiting => String::from("just plugged in"),
                State::Mounted(disk) => format!("disk \"{disk}\" at {}", storage::disk_dir(disk)),
                State::New(what) => format!("new, holds {what}: 'usbdisk format {name}' makes it a BeeCodersOs disk"),
                State::Left(what) => format!("left alone, holds {what} ('usbdisk format {name}' makes it a BeeCodersOs disk)"),
                State::Ejected => format!("ejected: safe to unplug ('usbdisk mount {name}' brings it back)"),
                State::Busy => String::from("being formatted"),
                State::Failed(why) => format!("not usable: {why}"),
            };
            format!("{name}: {}: {state}", describe(&d.info))
        })
        .collect();
    if lines.is_empty() {
        return alloc::vec![String::from("no USB disk is plugged in ('lsusb' lists all USB devices)")];
    }
    lines
}

/// Let go of a mounted disk so that it can be pulled out: what the disk
/// still holds in memory goes to it first. Returns its name.
pub fn eject(word: &str) -> Result<String, String> {
    let uid = find(word).ok_or_else(|| format!("no USB disk called {word} ('usbdisk' lists them)"))?;
    let at = position(uid).ok_or("the disk is gone")?;
    let State::Mounted(name) = DISKS.get()[at].state.clone() else {
        return Err(format!("{word} is not mounted"));
    };
    let mut storage = storage::handle().ok_or("no file system is mounted")?;
    let fs = storage.fs().unmount_extra(&name);
    let flushed = fs.map(|mut fs| fs.device().flush());
    set_state(uid, State::Ejected);
    match flushed {
        Some(Err(e)) => Err(format!("disk \"{name}\" was let go of, but it did not confirm its last writes: {e}")),
        _ => Ok(name),
    }
}

/// Look again at a disk that was ejected (or could not be used): mount it
/// if it holds BeeFS. Returns what became of it.
pub fn mount(word: &str) -> Result<String, String> {
    let uid = find(word).ok_or_else(|| format!("no USB disk called {word} ('usbdisk' lists them)"))?;
    let at = position(uid).ok_or("the disk is gone")?;
    match &DISKS.get()[at].state {
        State::Mounted(name) => return Err(format!("it is mounted already, at {}", storage::disk_dir(name))),
        State::Busy => return Err(String::from("it is being formatted")),
        _ => {}
    }
    look(uid, true);
    let at = position(uid).ok_or("the disk is gone")?;
    match &DISKS.get()[at].state {
        State::Mounted(name) => Ok(format!("disk \"{name}\" is at {}", storage::disk_dir(name))),
        State::Failed(why) => Err(format!("it cannot be used: {why}")),
        _ => Err(format!("it is not a BeeCodersOs disk ('usbdisk format {word}' makes it one)")),
    }
}

// --- formatting --------------------------------------------------------------------

/// Formatting writes its tables one block at a time, millions of them on a
/// large disk: this hands them to the disk in runs, lets the other threads
/// have a turn after each run, and tells how far it is.
struct Gather<D: BlockDevice, F: FnMut(u32)> {
    dev: D,
    first: u64,
    run: Vec<Block>,
    written: u64,
    total: u64,
    shown: u32,
    progress: F,
}

const GATHER_RUN: usize = 128;

impl<D: BlockDevice, F: FnMut(u32)> Gather<D, F> {
    fn send(&mut self) -> Result<(), FsError> {
        if self.run.is_empty() {
            return Ok(());
        }
        self.dev.write_blocks(self.first, &self.run)?;
        self.written += self.run.len() as u64;
        self.run.clear();
        let percent = (self.written * 100 / self.total.max(1)).min(100) as u32;
        if percent >= self.shown + 10 {
            self.shown = percent / 10 * 10;
            (self.progress)(self.shown);
        }
        thread::still_working();
        thread::yield_now();
        Ok(())
    }
}

impl<D: BlockDevice, F: FnMut(u32)> BlockDevice for Gather<D, F> {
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

/// Make `dev` a BeeCodersOs disk called `name`: one BeeFS partition over all
/// of it. The partition table is taken away first and written last, so a
/// disk pulled out halfway is a disk without a table, not half a disk.
pub fn format_device<D: BlockDevice + Clone>(mut dev: D, name: &str, progress: impl FnMut(u32)) -> Result<(), FsError> {
    let len = partition_len(dev.block_count()).ok_or(FsError::DeviceTooSmall)?;
    let zero = [0u8; BLOCK_SIZE];
    dev.write_block(0, &zero)?;
    dev.write_block(1, &zero)?;
    let part = Partition::new(dev.clone(), PART_START, len as u64)?;
    let gather = Gather { dev: part, first: 0, run: Vec::new(), written: 0, total: format_blocks(len as u64), shown: 0, progress };
    let mut gather = FileSystem::format(gather)?.into_device();
    gather.flush()?;
    dev.write_block(1, &label_encode(name))?;
    dev.write_block(0, &table(len))?;
    dev.flush()
}

fn yes(answer: Option<String>) -> bool {
    answer.is_some_and(|t| t.trim().eq_ignore_ascii_case("yes"))
}

/// Ask whether a disk may be formatted and what to call it, and do it.
/// Talks through `print!` and the keyboard: for a shell or a window of its own.
pub fn ask(uid: u32) {
    use crate::shell::Shell;
    let Some(at) = position(uid) else { return println!("The disk is gone.") };
    let (info, state) = (DISKS.get()[at].info.clone(), DISKS.get()[at].state.clone());
    let name = handle(info.port);
    match &state {
        State::Mounted(disk) => return println!("Disk \"{disk}\" is in use: 'usbdisk eject {disk}' first."),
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
    // Short lines: the window that asks is 78 characters wide.
    println!("BeeCodersOs can use it once it is formatted.");
    println!("Formatting ERASES EVERYTHING on it: there is no undo.");
    let agreed = if empty {
        yes(Shell::question("Format it? Type yes to go on:"))
    } else {
        let sentence = install::erase_sentence(info.sectors, &info.model);
        Shell::question(&format!("To format it, type exactly:  {sentence}\n>")).is_some_and(|t| install::sentence_matches(&t, &sentence))
    };
    let mut storage = storage::handle();
    if !agreed {
        if matches!(state, State::New(_)) {
            set_state(uid, State::Left(what));
            if let Some(storage) = storage.as_mut() {
                let list = known_add(&known_list(storage), &info.id);
                known_save(storage, &list);
            }
        }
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
    // The questions took a while: is the disk still there, and still not in use?
    match position(uid).map(|at| DISKS.get()[at].state.clone()) {
        Some(State::New(_) | State::Left(_) | State::Ejected | State::Failed(_)) => {}
        _ => return println!("The disk is gone: nothing was changed."),
    }
    set_state(uid, State::Busy);
    print!("Formatting:");
    let done = format_device(UsbBlock(uid), &wanted, |percent| print!(" {percent}%"));
    println!();
    if position(uid).is_none() {
        return println!("The disk was unplugged while it was formatted.");
    }
    if let Err(e) = done {
        set_state(uid, State::Failed(format!("formatting failed: {e}")));
        return println!("Formatting failed: {e}. The disk has no partition table now.");
    }
    if let Some(storage) = storage.as_mut() {
        let list = known_list(storage);
        if known_has(&list, &info.id) {
            known_save(storage, &known_remove(&list, &info.id));
        }
    }
    look(uid, true);
    match position(uid).map(|at| DISKS.get()[at].state.clone()) {
        Some(State::Mounted(disk)) => println!("Disk \"{disk}\" is ready: {}", storage::disk_dir(&disk)),
        Some(State::Failed(why)) => println!("The disk was formatted, but cannot be used: {why}"),
        _ => println!("The disk was formatted, but is gone now."),
    }
}
