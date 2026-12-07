//! Part of a disk as memory ("swap"): memory that is larger than the RAM
//! it is given, because the pages that do not fit wait on a disk.
//!
//! The kernel's own memory (the heap, the stacks, every driver) stays in
//! RAM as before. What can live on a disk is a `Memory`: a piece of
//! address space far above the first 4 GiB that somebody asks for by name
//! (the language model's file is the first user). It has a fixed number of
//! RAM pages ("frames", taken from the heap). Touching a page that is not
//! in RAM is a page fault: `page_fault` takes a frame, fills it from the
//! disk (or with zeros when the page was never written) and lets the
//! processor try again. When no frame is free, pages that were not used
//! lately go to the disk first.
//!
//! The disk side is a partition of its own (`PARTITION_TYPE`), never a
//! file: a page fault can come at any moment, also while the file system
//! is in the middle of something, so the pager must not need it. Page N
//! of the partition is always at address `WINDOW + N * 4096`: one number
//! says where a page is in memory and where it is on the disk.
//!
//! Rules that keep this safe:
//! - Nothing here allocates while a page fault is served: the fault may
//!   have interrupted the heap itself. Tables, frames and lists are made
//!   when a `Memory` is made.
//! - A fault inside a disk command is not served (the drivers cannot
//!   start a command inside another): never hand a `Memory`'s bytes
//!   straight to a disk driver. Reading a file into one through BeeFS is
//!   fine, BeeFS copies between commands.
//! - Interrupt handlers do not touch a `Memory`.
//! - Other processors (smp.rs) may use a `Memory` in their pieces of a
//!   job. A processor remembers where a page was (its TLB), so before a
//!   frame gets another page every processor at work must have forgotten:
//!   `everyone_forgets` asks, and they answer between two pieces
//!   (`keep_up`) or while they wait for the pager themselves.
//!
//! What is on the swap partition means nothing after a restart, but it is
//! not wiped either: it is a plain copy of memory, like the data partition
//! is a plain copy of files.

use crate::disks::{self, DiskRef};
use crate::install::{self, Contents};
use crate::paging::{self, PAGE};
use crate::ring::Global;
use crate::smp;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use beefs::{mbr_partitions, Block, BlockDevice, FsError, BLOCK_SIZE};
use core::arch::asm;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};

/// MBR type of a swap partition of this OS (next to 0x7E data, 0x7F system).
pub const PARTITION_TYPE: u8 = 0x7D;
/// Where swap memory appears: the third entry of the top page table.
pub const WINDOW: u64 = 2 << 39;
/// The most one swap partition can hold as memory (one top-table entry).
const WINDOW_SIZE: u64 = 1 << 39;
const PAGE_BLOCKS: u64 = PAGE / BLOCK_SIZE as u64;
/// A `Memory` takes whole pieces of this many pages (2 MiB: one page table).
pub const PIECE_PAGES: usize = 512;
const MAX_MEMORIES: usize = 8;
/// A `Memory` has at least this many frames.
const MIN_FRAMES: usize = 4;
/// Pages sent to the disk in one go when frames run out.
const BATCH: usize = 32;
/// `swap create` without a size takes the free space up to this.
const DEFAULT_MAX_MIB: u64 = 16 * 1024;
const MIN_MIB: u64 = 4;
const MIB_SECTORS: u64 = 2048;

/// A page's copy on the disk is what the page holds.
const ON_DISK: u8 = 1;
const NOBODY: u32 = u32::MAX;

// --- the disk side -----------------------------------------------------------------------

struct Area {
    device: Box<dyn BlockDevice>,
    /// The device's block where page 0 starts.
    first: u64,
    /// Which pieces (of `PIECE_PAGES` pages) belong to a `Memory`.
    pieces: Vec<bool>,
}

impl Area {
    fn blocks(memory: *mut u8) -> &'static mut [Block] {
        // SAFETY: a frame is one page of kernel memory, and a block is bytes.
        unsafe { core::slice::from_raw_parts_mut(memory as *mut Block, PAGE_BLOCKS as usize) }
    }

    fn read(&mut self, page: usize, memory: *mut u8) -> Result<(), FsError> {
        self.device.read_blocks(self.first + page as u64 * PAGE_BLOCKS, Self::blocks(memory))
    }

    fn write(&mut self, page: usize, memory: *mut u8) -> Result<(), FsError> {
        self.device.write_blocks(self.first + page as u64 * PAGE_BLOCKS, Self::blocks(memory))
    }
}

/// Where the swap partition is, by a disk's first sector: (first sector,
/// sectors). None: no table, no such partition, or one that does not lie
/// on the disk (the table is read from a disk, so it is not trusted).
pub fn find_partition(sector0: &Block, disk_sectors: u64) -> Option<(u64, u64)> {
    let (_, first, sectors) = mbr_partitions(sector0)?.into_iter().find(|p| p.0 == PARTITION_TYPE)?;
    (first > 0 && sectors >= MIN_MIB * MIB_SECTORS && first.checked_add(sectors)? <= disk_sectors).then_some((first, sectors))
}

/// Where `swap create` would put a swap partition on a disk: (entry in
/// the table, first sector, sectors). Only space nobody uses is taken: an
/// empty disk, or what lies behind the partitions of a BeeCodersOs install.
pub fn plan(contents: &Contents, sector0: &Block, disk_sectors: u64, want_mib: Option<u64>) -> Result<(usize, u64, u64), String> {
    let parts = mbr_partitions(sector0).unwrap_or([(0, 0, 0); 4]);
    if parts.iter().any(|p| p.0 == PARTITION_TYPE) {
        return Err(String::from("the disk has a swap partition already ('swap on' uses it)"));
    }
    // An MBR counts sectors in 32 bits; whole MiB only.
    let end = disk_sectors.min(u32::MAX as u64) / MIB_SECTORS * MIB_SECTORS;
    let (entry, first) = match contents {
        Contents::Empty => (0, MIB_SECTORS),
        Contents::Installed { .. } => {
            let entry = parts.iter().position(|p| p.0 == 0).ok_or("the partition table is full")?;
            let used = parts.iter().filter(|p| p.0 != 0).map(|p| p.1.saturating_add(p.2)).max().unwrap_or(0);
            (entry, used.div_ceil(MIB_SECTORS) * MIB_SECTORS)
        }
        _ => return Err(String::from("the disk holds something else: swap goes on an empty disk, or behind an installed BeeCodersOs")),
    };
    let free = end.saturating_sub(first) / MIB_SECTORS;
    let mib = want_mib.unwrap_or(free.min(DEFAULT_MAX_MIB));
    if free < MIN_MIB {
        return Err(String::from("no free space on the disk"));
    }
    if mib < MIN_MIB {
        return Err(format!("too small: at least {MIN_MIB} MiB"));
    }
    if mib > free {
        return Err(format!("too large: {free} MiB is free on the disk"));
    }
    Ok((entry, first, mib * MIB_SECTORS))
}

/// The disk's first sector with a swap partition in entry `entry`. The
/// boot code and the other entries stay as they are.
pub fn with_partition(sector0: &Block, entry: usize, first: u64, sectors: u64) -> Block {
    let mut sector = *sector0;
    let e = &mut sector[446 + entry * 16..462 + entry * 16];
    e[0] = 0;
    e[1..4].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    e[4] = PARTITION_TYPE;
    e[5..8].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    e[8..12].copy_from_slice(&(first as u32).to_le_bytes());
    e[12..16].copy_from_slice(&(sectors as u32).to_le_bytes());
    sector[510] = 0x55;
    sector[511] = 0xAA;
    sector
}

/// Make a swap partition on a disk (`swap create`): MiB it got.
pub fn create(disk: usize, want_mib: Option<u64>) -> Result<u64, String> {
    let sectors = disks::get(disk).ok_or("no such disk")?.sectors;
    let mut device = DiskRef(disk);
    let mut sector0: Block = [0; BLOCK_SIZE];
    device.read_block(0, &mut sector0).map_err(|e| format!("reading the disk: {e}"))?;
    let contents = install::inspect(&mut device).map_err(|e| format!("reading the disk: {e}"))?;
    let (entry, first, count) = plan(&contents, &sector0, sectors, want_mib)?;
    let sector = with_partition(&sector0, entry, first, count);
    device.write_block(0, &sector).and_then(|_| device.flush()).map_err(|e| format!("writing the partition table: {e}"))?;
    Ok(count / MIB_SECTORS)
}

// --- the memory side ---------------------------------------------------------------------

struct Region {
    /// The first page, counted in the swap area.
    first_page: usize,
    pages: usize,
    /// The frames: one block of the heap.
    frames: *mut u8,
    frame_count: usize,
    /// Per page: `ON_DISK`.
    kept: Vec<u8>,
    /// Per frame: the page (counted in the region) it holds, or `NOBODY`.
    owner: Vec<u32>,
    /// Frames that hold nothing: the first `free_count` entries.
    free: Vec<u32>,
    free_count: usize,
    /// Where the search for a page to send away goes on.
    hand: usize,
}

impl Region {
    fn frame_layout(frame_count: usize) -> Option<core::alloc::Layout> {
        core::alloc::Layout::from_size_align(frame_count.checked_mul(PAGE as usize)?, PAGE as usize).ok()
    }

    /// Everything a region needs, made now (a page fault cannot allocate).
    fn new(first_page: usize, pages: usize, frame_count: usize) -> Option<Region> {
        let mut kept = Vec::new();
        kept.try_reserve_exact(pages).ok()?;
        kept.resize(pages, 0);
        let (mut owner, mut free) = (Vec::new(), Vec::new());
        owner.try_reserve_exact(frame_count).ok()?;
        owner.resize(frame_count, NOBODY);
        free.try_reserve_exact(frame_count).ok()?;
        free.extend((0..frame_count as u32).rev());
        // The page tables: one per piece, with no page in them yet.
        for piece in 0..pages.div_ceil(PIECE_PAGES) {
            paging::entry(address(first_page + piece * PIECE_PAGES), true)?;
        }
        // SAFETY: the size is not zero (`MIN_FRAMES`).
        let frames = unsafe { alloc::alloc::alloc(Self::frame_layout(frame_count)?) };
        if frames.is_null() {
            return None;
        }
        Some(Region { first_page, pages, frames, frame_count, kept, owner, free, free_count: frame_count, hand: 0 })
    }

    fn frame(&self, frame: u32) -> *mut u8 {
        // SAFETY: `frame < frame_count`.
        unsafe { self.frames.add(frame as usize * PAGE as usize) }
    }

    fn take_frame(&mut self) -> Option<u32> {
        self.free_count = self.free_count.checked_sub(1)?;
        Some(self.free[self.free_count])
    }

    fn give_frame(&mut self, frame: u32) {
        self.free[self.free_count] = frame;
        self.free_count += 1;
    }

    fn entry(&self, page: u32) -> Option<&'static AtomicU64> {
        let entry = paging::entry(address(self.first_page + page as usize), false)?;
        // SAFETY: a table entry is eight bytes that processors change too
        // (the "used" and "written" marks), so it is read and written as one.
        Some(unsafe { &*(entry as *const AtomicU64) })
    }

    /// Send pages that were not used lately to the disk, so that frames
    /// come free. False: none came free (the disk failed).
    fn make_room(&mut self, area: &mut Area, counts: &mut Counts) -> bool {
        let want = BATCH.min(self.frame_count / 4).max(1);
        let mut chosen = [(0u32, 0u32, false); BATCH];
        let (mut count, mut steps) = (0, 0);
        while count < want && steps < 2 * self.frame_count {
            let frame = self.hand as u32;
            self.hand = (self.hand + 1) % self.frame_count;
            steps += 1;
            let page = self.owner[frame as usize];
            if page == NOBODY {
                continue;
            }
            let Some(entry) = self.entry(page) else { continue };
            // Used since the last look? Then it stays for one more round.
            if entry.fetch_and(!paging::ACCESSED, SeqCst) & paging::ACCESSED != 0 && steps <= self.frame_count {
                continue;
            }
            let old = entry.swap(0, SeqCst);
            // (nobody's from now on, so the search does not pick it twice)
            self.owner[frame as usize] = NOBODY;
            chosen[count] = (frame, page, old & paging::DIRTY != 0);
            count += 1;
        }
        // Nobody may still write to these frames when they are copied out.
        everyone_forgets();
        let mut freed = false;
        for &(frame, page, written) in &chosen[..count] {
            if written {
                if area.write(self.first_page + page as usize, self.frame(frame)).is_err() {
                    // The page stays in memory: its only copy is here.
                    self.owner[frame as usize] = page;
                    if let Some(entry) = self.entry(page) {
                        entry.store(self.frame(frame) as u64 | paging::PAGE_PRESENT | paging::WRITABLE | paging::ACCESSED | paging::DIRTY, SeqCst);
                    }
                    continue;
                }
                self.kept[page as usize] |= ON_DISK;
                counts.written += 1;
                crate::thread::still_working();
            }
            self.give_frame(frame);
            freed = true;
        }
        freed
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        if let Some(layout) = Self::frame_layout(self.frame_count) {
            // SAFETY: allocated in `new` with this layout.
            unsafe { alloc::alloc::dealloc(self.frames, layout) };
        }
    }
}

/// What the pager did since swap was switched on.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Counts {
    /// Page faults served.
    pub faults: u64,
    /// Pages read back from the disk.
    pub read: u64,
    /// Pages written to the disk.
    pub written: u64,
}

struct Pager {
    area: Option<Area>,
    regions: [Option<Region>; MAX_MEMORIES],
    counts: Counts,
}

static PAGER: Global<Pager> = Global::new(Pager { area: None, regions: [const { None }; MAX_MEMORIES], counts: Counts { faults: 0, read: 0, written: 0 } });
/// What the swap area is called ("sata0"), for messages.
static NAME: Global<String> = Global::new(String::new());

fn address(page: usize) -> u64 {
    WINDOW + page as u64 * PAGE
}

impl Pager {
    /// Put the page at `addr` into memory. False: the address is nobody's,
    /// or the page could not be brought in.
    fn bring(&mut self, addr: u64) -> bool {
        let page = ((addr - WINDOW) / PAGE) as usize;
        let Some(area) = self.area.as_mut() else { return false };
        let Some(region) = self.regions.iter_mut().flatten().find(|r| (r.first_page..r.first_page + r.pages).contains(&page)) else {
            return false;
        };
        let local = (page - region.first_page) as u32;
        let Some(entry) = region.entry(local) else { return false };
        if entry.load(SeqCst) & paging::PAGE_PRESENT != 0 {
            return true; // another processor brought it in meanwhile
        }
        self.counts.faults += 1;
        let frame = match region.take_frame() {
            Some(frame) => frame,
            None => {
                if !region.make_room(area, &mut self.counts) {
                    return false;
                }
                match region.take_frame() {
                    Some(frame) => frame,
                    None => return false,
                }
            }
        };
        let memory = region.frame(frame);
        if region.kept[local as usize] & ON_DISK != 0 {
            if area.read(page, memory).is_err() {
                region.give_frame(frame);
                return false;
            }
            self.counts.read += 1;
            // Slow, not stuck: a thread whose pages come from the disk one
            // by one must not look like a hang to the watchdog (thread.rs).
            crate::thread::still_working();
        } else {
            // SAFETY: the frame is one page, and nobody's until the entry is written.
            unsafe { core::ptr::write_bytes(memory, 0, PAGE as usize) };
        }
        region.owner[frame as usize] = local;
        entry.store(memory as u64 | paging::PAGE_PRESENT | paging::WRITABLE | paging::ACCESSED, SeqCst);
        true
    }
}

// --- one at a time -----------------------------------------------------------------------

/// Who is in the pager: 0 nobody, else a processor's number + 1.
static HOLDER: AtomicUsize = AtomicUsize::new(0);

/// Wait for the pager. False: this processor is in it already (a page
/// fault inside the pager, which cannot be served).
fn take() -> bool {
    let me = smp::slot();
    loop {
        match HOLDER.compare_exchange(0, me + 1, SeqCst, SeqCst) {
            Ok(_) => return true,
            Err(holder) if holder == me + 1 => return false,
            // Whoever is in there may be waiting for us to forget.
            Err(_) => keep_up(me),
        }
        core::hint::spin_loop();
    }
}

fn give() {
    HOLDER.store(0, SeqCst);
}

/// Run something in the pager, with interrupts off. Nothing in `run` may
/// allocate (see the rules at the top).
fn locked<T>(run: impl FnOnce(&mut Pager) -> T) -> T {
    let flags: u64;
    // SAFETY: saving the interrupt flag and switching interrupts off.
    unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags, options(nomem)) };
    assert!(take(), "the pager called itself");
    let result = run(PAGER.get());
    give();
    if flags & 1 << 9 != 0 {
        unsafe { asm!("sti", options(nomem, nostack)) };
    }
    result
}

// --- forgetting addresses on every processor ---------------------------------------------

/// Counts the times pages were taken out of memory.
static ROUND: AtomicU64 = AtomicU64::new(1);
/// Not at work: forgets everything before it touches a `Memory` again.
const ASLEEP: u64 = u64::MAX;
/// Per processor: the round it has forgotten up to.
static SEEN: [AtomicU64; smp::MAX_PROCESSORS] = [const { AtomicU64::new(ASLEEP) }; smp::MAX_PROCESSORS];

/// Called by processor `slot` where it holds no address of a `Memory`
/// (between two pieces of a job, while waiting): forget the addresses
/// looked up so far, if pages were taken out of memory since.
pub fn keep_up(slot: usize) {
    let round = ROUND.load(SeqCst);
    if SEEN[slot % smp::MAX_PROCESSORS].swap(round, SeqCst) != round {
        paging::forget_all();
    }
}

/// Processor `slot` has no work: it need not be waited for, and forgets
/// everything at its next `keep_up`.
pub fn asleep(slot: usize) {
    SEEN[slot % smp::MAX_PROCESSORS].store(ASLEEP, SeqCst);
}

/// Pages were just taken out of the tables: wait until no processor
/// remembers where they were. Called in the pager.
fn everyone_forgets() {
    let round = ROUND.fetch_add(1, SeqCst) + 1;
    let me = smp::slot();
    SEEN[me].store(round, SeqCst);
    paging::forget_all();
    for other in (0..smp::running().min(smp::MAX_PROCESSORS)).filter(|other| *other != me) {
        loop {
            let seen = SEEN[other].load(SeqCst);
            if seen == ASLEEP || seen >= round {
                break;
            }
            core::hint::spin_loop();
        }
    }
}

// --- for the rest of the kernel ----------------------------------------------------------

/// A page fault at `addr` (interrupts.rs asks before it calls it a
/// crash). True: the page is there now, the processor can try again.
pub fn page_fault(addr: u64) -> bool {
    if !(WINDOW..WINDOW + WINDOW_SIZE).contains(&addr) {
        return false;
    }
    if !take() {
        return false;
    }
    // In the pager no disk command is ours: a busy disk means the fault
    // interrupted a driver, and a second command would break the first.
    let done = !disks::busy() && PAGER.get().bring(addr);
    give();
    done
}

/// Use `blocks` blocks of a device from block `first` on as the swap
/// area. Returns its size in MiB.
pub fn on_device(device: Box<dyn BlockDevice>, first: u64, blocks: u64, name: &str) -> Result<u64, &'static str> {
    if is_on() {
        return Err("swap is on already");
    }
    let pages = (blocks / PAGE_BLOCKS).min(WINDOW_SIZE / PAGE) as usize;
    let mut pieces = Vec::new();
    pieces.try_reserve_exact(pages / PIECE_PAGES).map_err(|_| "not enough memory")?;
    pieces.resize(pages / PIECE_PAGES, false);
    if pieces.is_empty() {
        return Err("the swap area is too small");
    }
    let mib = (pieces.len() * PIECE_PAGES * PAGE as usize) as u64 >> 20;
    *NAME.get() = String::from(name);
    let area = Area { device, first, pieces };
    locked(|pager| {
        pager.area = Some(area);
        pager.counts = Counts::default();
    });
    Ok(mib)
}

/// Use a disk's swap partition. Returns its size in MiB.
pub fn on_disk(disk: usize) -> Result<u64, String> {
    let (name, sectors) = disks::get(disk).map(|d| (d.name.clone(), d.sectors)).ok_or("no such disk")?;
    let mut sector0: Block = [0; BLOCK_SIZE];
    DiskRef(disk).read_block(0, &mut sector0).map_err(|e| format!("reading {name}: {e}"))?;
    let (first, count) = find_partition(&sector0, sectors).ok_or_else(|| format!("{name} has no swap partition ('swap create {name}' makes one)"))?;
    Ok(on_device(Box::new(DiskRef(disk)), first, count, &name)?)
}

/// The first disk that has a swap partition.
pub fn find_disk() -> Option<usize> {
    (0..disks::count()).find(|&disk| {
        let mut sector0: Block = [0; BLOCK_SIZE];
        DiskRef(disk).read_block(0, &mut sector0).is_ok() && find_partition(&sector0, disks::get(disk).map_or(0, |d| d.sectors)).is_some()
    })
}

pub fn is_on() -> bool {
    PAGER.get().area.is_some()
}

/// Stop using the swap area. Refused while a `Memory` exists.
pub fn off() -> Result<(), &'static str> {
    if !is_on() {
        return Err("swap is off");
    }
    let area = locked(|pager| if pager.regions.iter().any(Option::is_some) { None } else { pager.area.take() });
    match area {
        Some(area) => {
            drop(area);
            NAME.get().clear();
            Ok(())
        }
        None => Err("swap memory is in use"),
    }
}

/// How things stand, for `swap` and `mem`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// What the area is on ("sata0").
    pub name: String,
    /// Bytes the area can hold, and how many belong to a `Memory`.
    pub size: u64,
    pub taken: u64,
    /// Bytes of RAM that hold pages of a `Memory` now.
    pub in_ram: u64,
    pub memories: usize,
    pub counts: Counts,
}

pub fn status() -> Option<Status> {
    let mut status = locked(|pager| {
        let area = pager.area.as_ref()?;
        let piece = (PIECE_PAGES * PAGE as usize) as u64;
        let regions = || pager.regions.iter().flatten();
        Some(Status {
            name: String::new(),
            size: area.pieces.len() as u64 * piece,
            taken: area.pieces.iter().filter(|taken| **taken).count() as u64 * piece,
            in_ram: regions().map(|r| (r.frame_count - r.free_count) as u64 * PAGE).sum(),
            memories: regions().count(),
            counts: pager.counts,
        })
    })?;
    status.name = NAME.get().clone();
    Some(status)
}

/// Bytes of the swap area that no `Memory` has, in one run at most.
pub fn largest_free() -> u64 {
    locked(|pager| {
        let Some(area) = pager.area.as_ref() else { return 0 };
        let (mut best, mut run) = (0u64, 0u64);
        for taken in &area.pieces {
            run = if *taken { 0 } else { run + 1 };
            best = best.max(run);
        }
        best * (PIECE_PAGES * PAGE as usize) as u64
    })
}

/// Memory that lives on the swap disk, with a fixed share in RAM. It
/// starts as zeros. See the rules at the top of this file for what may be
/// done with its bytes.
pub struct Memory {
    addr: *mut u8,
    len: usize,
    first_page: usize,
}

impl Memory {
    /// `len` bytes, of which at most `in_ram` bytes are in RAM at a time
    /// (that much is taken from the heap now).
    pub fn new(len: usize, in_ram: usize) -> Result<Memory, &'static str> {
        let pages = len.div_ceil(PAGE as usize).max(1);
        let pieces = pages.div_ceil(PIECE_PAGES);
        let frame_count = (in_ram / PAGE as usize).clamp(MIN_FRAMES, pages.max(MIN_FRAMES));
        // A place in the area.
        let first_piece = locked(|pager| {
            let area = pager.area.as_mut().ok_or("swap is off")?;
            if pager.regions.iter().all(Option::is_some) {
                return Err("too many pieces of swap memory in use");
            }
            let first = (0..area.pieces.len().saturating_sub(pieces - 1))
                .find(|&first| area.pieces[first..first + pieces].iter().all(|taken| !taken))
                .ok_or("not enough free swap space")?;
            area.pieces[first..first + pieces].fill(true);
            Ok(first)
        })?;
        let first_page = first_piece * PIECE_PAGES;
        let Some(region) = Region::new(first_page, pages, frame_count) else {
            locked(|pager| {
                if let Some(area) = pager.area.as_mut() {
                    area.pieces[first_piece..first_piece + pieces].fill(false);
                }
            });
            return Err("not enough memory");
        };
        locked(|pager| {
            let slot = pager.regions.iter_mut().find(|slot| slot.is_none()).expect("a free slot was seen above");
            *slot = Some(region);
        });
        Ok(Memory { addr: address(first_page) as *mut u8, len, first_page })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: the pages belong to this `Memory` until it is dropped;
        // the pager makes each one appear when it is touched.
        unsafe { core::slice::from_raw_parts(self.addr, self.len) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: as above, and `&mut self` makes it the only reference.
        unsafe { core::slice::from_raw_parts_mut(self.addr, self.len) }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        let region = locked(|pager| {
            let slot = pager.regions.iter_mut().find(|slot| slot.as_ref().is_some_and(|r| r.first_page == self.first_page))?;
            let region = slot.take()?;
            // Out of the tables, and out of every processor's memory of them.
            for page in region.owner.iter().filter(|page| **page != NOBODY) {
                if let Some(entry) = region.entry(*page) {
                    entry.store(0, SeqCst);
                }
            }
            everyone_forgets();
            if let Some(area) = pager.area.as_mut() {
                let first = region.first_page / PIECE_PAGES;
                area.pieces[first..first + region.pages.div_ceil(PIECE_PAGES)].fill(false);
            }
            Some(region)
        });
        drop(region); // frees the frames, outside the pager
    }
}

/// Try the whole path (`swap test`): `len` bytes of swap memory with a
/// quarter of it in RAM, a number written in every 8 bytes, then read back
/// twice: by this processor, and by all of them together. Returns what the
/// pager did for it, or what was wrong.
pub fn test(len: usize) -> Result<Counts, String> {
    let before = status().ok_or("swap is off")?.counts;
    let mut memory = Memory::new(len, len / 4)?;
    let value = |index: usize| (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xBEE;
    let words = len / 8;
    let at = memory.as_mut_slice().as_mut_ptr() as *mut u64;
    for index in 0..words {
        // SAFETY: inside the memory; a `Memory` starts on a page boundary.
        unsafe { at.add(index).write(value(index)) };
        if index % (1 << 17) == 0 {
            crate::thread::still_working();
        }
    }
    let wrong = |from: usize, to: usize| (from..to).find(|&index| unsafe { at.add(index).read() } != value(index));
    if let Some(index) = wrong(0, words) {
        return Err(format!("byte {} came back changed", index * 8));
    }
    crate::thread::still_working();
    // All processors at once: each checks runs of pages of its own.
    const RUN: usize = 4096;
    let bad = AtomicUsize::new(usize::MAX);
    let at = smp::Disjoint(at as usize);
    smp::run(words.div_ceil(RUN), &|piece| {
        let at = at.get() as *const u64;
        let (from, to) = (piece * RUN, ((piece + 1) * RUN).min(words));
        if let Some(index) = (from..to).find(|&index| unsafe { at.add(index).read() } != value(index)) {
            bad.fetch_min(index, SeqCst);
        }
    });
    if bad.load(SeqCst) != usize::MAX {
        return Err(format!("byte {} came back changed on another processor", bad.load(SeqCst) * 8));
    }
    drop(memory);
    let after = status().ok_or("swap is off")?.counts;
    Ok(Counts { faults: after.faults - before.faults, read: after.read - before.read, written: after.written - before.written })
}
