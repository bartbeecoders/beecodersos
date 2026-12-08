//! Boot-time storage: mount the first disk (IDE or SATA) that holds BeeFS,
//! otherwise fall back to a freshly formatted RAM disk. A disk that is not
//! BeeFS is only read, never written.
//!
//! An installed disk (install.rs) has two BeeFS partitions: "os", mounted as
//! `/`, and "data", mounted at `/data`. `Mounts` sends each path to the right
//! one; everything else in the kernel keeps using plain paths.
//!
//! More disks (USB disks, see usbdisk.rs) come and go while the system
//! runs: each is a BeeFS file system of its own, at `/disks/NAME`.

use crate::crash;
use crate::disks::{self, DiskRef};
use crate::ring::Global;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::Ordering;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use beefs::{mbr_partitions, Block, BlockDevice, DirEntry, FileSystem, FsError, FsStats, Metadata, Partition, RamDisk};

pub type Fs = FileSystem<Box<dyn BlockDevice>>;

const RAM_DISK_SIZE: usize = 4 * 1024 * 1024;

/// The mounted file system. Threads take turns: none switches while it
/// holds an `FsGuard` (see thread.rs).
static FS: Global<Option<Mounts>> = Global::new(None);

/// Where the data partition appears.
pub const DATA_DIR: &str = "/data";

/// The mounted file systems: `/` and, on an installed disk, `/data`.
/// File operations take a path and go to the file system it belongs to.
/// Used directly (`&mut Fs`), it is the root file system: that is where the
/// system's own files live (`/system`).
pub struct Mounts {
    root: Fs,
    data: Option<Fs>,
    /// Disks that were plugged in: (name, file system), at `/disks/NAME`.
    extra: Vec<(String, Fs)>,
}

/// Where disks that are plugged in appear, each in a folder with its name.
pub const DISKS_DIR: &str = "/disks";
/// At most this many at a time.
pub const MAX_EXTRA: usize = 8;

/// The path of the folder disk `name` appears in.
pub fn disk_dir(name: &str) -> String {
    format!("{DISKS_DIR}/{name}")
}

/// For a path under `/disks/NAME`: the name, and the path on that disk.
/// Paths are cleaned first.
pub fn disk_route(path: &str) -> Option<(String, String)> {
    let path = beefs::normalize(path);
    let rest = path.strip_prefix(DISKS_DIR)?.strip_prefix('/')?;
    let (name, inside) = match rest.split_once('/') {
        Some((name, inside)) => (name, format!("/{inside}")),
        None => (rest, String::from("/")),
    };
    (!name.is_empty()).then(|| (String::from(name), inside))
}

/// Which file system a path is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Root,
    Data,
    Extra(usize),
}

impl Deref for Mounts {
    type Target = Fs;
    fn deref(&self) -> &Fs {
        &self.root
    }
}

impl DerefMut for Mounts {
    fn deref_mut(&mut self) -> &mut Fs {
        &mut self.root
    }
}

/// Which file system a path is on, and its path there. `on_data`: is there
/// a data partition. Paths are cleaned first ("/data/../x" is on the root).
pub fn route(path: &str, has_data: bool) -> (bool, String) {
    let path = beefs::normalize(path);
    if has_data {
        if path == DATA_DIR {
            return (true, String::from("/"));
        }
        if let Some(rest) = path.strip_prefix(DATA_DIR).filter(|r| r.starts_with('/')) {
            return (true, String::from(rest));
        }
    }
    (false, path)
}

impl Mounts {
    fn new(root: Fs) -> Mounts {
        Mounts { root, data: None, extra: Vec::new() }
    }

    /// The file system a path is on, and the path there.
    fn place(&self, path: &str) -> (Place, String) {
        if let Some((name, inside)) = disk_route(path) {
            if let Some(index) = self.extra.iter().position(|(n, _)| *n == name) {
                return (Place::Extra(index), inside);
            }
        }
        match route(path, self.data.is_some()) {
            (true, path) => (Place::Data, path),
            (false, path) => (Place::Root, path),
        }
    }

    fn fs_at(&mut self, place: Place) -> &mut Fs {
        match (place, self.data.as_mut()) {
            (Place::Data, Some(data)) => data,
            (Place::Extra(index), _) if index < self.extra.len() => &mut self.extra[index].1,
            _ => &mut self.root,
        }
    }

    fn at(&mut self, path: &str) -> (&mut Fs, String) {
        let (place, path) = self.place(path);
        (self.fs_at(place), path)
    }

    /// Is this path the folder a file system of its own appears in?
    fn is_mount_point(&self, path: &str) -> bool {
        let (place, inside) = self.place(path);
        place != Place::Root && inside == "/"
    }

    /// Make a disk's file system appear at `/disks/NAME`.
    pub fn mount_extra(&mut self, name: &str, fs: Fs) -> Result<(), FsError> {
        if self.extra.len() >= MAX_EXTRA {
            return Err(FsError::NoSpace);
        }
        if name.is_empty() || name.contains('/') || name.len() > beefs::MAX_NAME_LEN || self.extra.iter().any(|(n, _)| n == name) {
            return Err(FsError::AlreadyExists);
        }
        // The folder it appears in, for `ls /disks`. A read-only or full
        // system disk has none: the disk works all the same.
        let _ = self.root.mkdir_all(&disk_dir(name));
        self.extra.push((String::from(name), fs));
        Ok(())
    }

    /// Take a disk's file system away again; its (empty) folder goes too.
    pub fn unmount_extra(&mut self, name: &str) -> Option<Fs> {
        let index = self.extra.iter().position(|(n, _)| n == name)?;
        let (_, fs) = self.extra.remove(index);
        let _ = self.root.remove(&disk_dir(name));
        Some(fs)
    }

    pub fn has_extra(&self, name: &str) -> bool {
        self.extra.iter().any(|(n, _)| n == name)
    }

    /// Space on the disks that were plugged in: (name, numbers).
    pub fn extra_stats(&self) -> Vec<(String, FsStats)> {
        self.extra.iter().map(|(name, fs)| (name.clone(), fs.stats())).collect()
    }

    /// Folders in `/disks` that no disk appears in: left over when a disk
    /// was pulled out as the machine went down. Only empty ones go.
    fn clear_disk_dirs(&mut self) {
        for entry in self.root.read_dir(DISKS_DIR).unwrap_or_default() {
            if entry.kind == beefs::FileKind::Directory && !self.has_extra(&entry.name) {
                let _ = self.root.remove(&disk_dir(&entry.name));
            }
        }
    }

    pub fn has_data(&self) -> bool {
        self.data.is_some()
    }

    /// Space on the data partition, if there is one (`stats` is the root's).
    pub fn data_stats(&self) -> Option<FsStats> {
        self.data.as_ref().map(|fs| fs.stats())
    }

    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        let (fs, path) = self.at(path);
        fs.read_file(&path)
    }

    /// Read up to `buf.len()` bytes of a file from `offset` on: how a file
    /// too large for memory is read. Returns how many were read.
    pub fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, FsError> {
        let (fs, path) = self.at(path);
        fs.read_at(&path, offset, buf)
    }

    pub fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), FsError> {
        let (fs, path) = self.at(path);
        fs.write_file(&path, data)
    }

    pub fn append(&mut self, path: &str, data: &[u8]) -> Result<(), FsError> {
        let (fs, path) = self.at(path);
        fs.append(&path, data)
    }

    pub fn create(&mut self, path: &str) -> Result<(), FsError> {
        let (fs, path) = self.at(path);
        fs.create(&path)
    }

    pub fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        let (fs, path) = self.at(path);
        fs.mkdir_all(&path)
    }

    pub fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        let (fs, path) = self.at(path);
        fs.read_dir(&path)
    }

    pub fn metadata(&mut self, path: &str) -> Result<Metadata, FsError> {
        let (fs, path) = self.at(path);
        fs.metadata(&path)
    }

    pub fn exists(&mut self, path: &str) -> bool {
        let (fs, path) = self.at(path);
        fs.exists(&path)
    }

    pub fn is_dir(&mut self, path: &str) -> bool {
        let (fs, path) = self.at(path);
        fs.is_dir(&path)
    }

    /// The place where the data partition or a disk is mounted cannot be removed.
    pub fn remove(&mut self, path: &str) -> Result<(), FsError> {
        if self.is_mount_point(path) {
            return Err(FsError::DirectoryNotEmpty);
        }
        let (fs, path) = self.at(path);
        fs.remove(&path)
    }

    /// Within one file system: a rename. From one to the other a file is
    /// copied and then removed; directories cannot cross.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let ((from_place, from_path), (to_place, to_path)) = (self.place(from), self.place(to));
        if self.is_mount_point(from) {
            return Err(FsError::InvalidPath);
        }
        if from_place == to_place {
            return self.fs_at(from_place).rename(&from_path, &to_path);
        }
        if self.fs_at(from_place).is_dir(&from_path) {
            return Err(FsError::IsADirectory);
        }
        if self.fs_at(to_place).exists(&to_path) {
            return Err(FsError::AlreadyExists);
        }
        let content = self.fs_at(from_place).read_file(&from_path)?;
        self.fs_at(to_place).write_file(&to_path, &content)?;
        self.fs_at(from_place).remove(&from_path)
    }
}
static HANDLE: Global<Option<Storage>> = Global::new(None);
/// Which disk (disks.rs) the file system is on; `None` on the RAM disk.
static MOUNTED: Global<Option<usize>> = Global::new(None);

/// A handle to the mounted file system; every shell has one.
#[derive(Clone)]
pub struct Storage {
    /// True when backed by a disk (changes survive a reboot).
    pub persistent: bool,
    /// Boot number from /system/boot_count (0 on a RAM disk).
    pub boot: u32,
}

impl Storage {
    /// Borrow the filesystem. While the guard lives, a crash won't write its
    /// report to disk (see `crash::record`).
    pub fn fs(&mut self) -> FsGuard<'_> {
        crash::FS_BUSY.fetch_add(1, Ordering::SeqCst);
        FsGuard(FS.get().as_mut().expect("no file system is mounted"))
    }
}

pub struct FsGuard<'a>(&'a mut Mounts);

impl Drop for FsGuard<'_> {
    fn drop(&mut self) {
        crash::FS_BUSY.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Deref for FsGuard<'_> {
    type Target = Mounts;
    fn deref(&self) -> &Mounts {
        self.0
    }
}

impl DerefMut for FsGuard<'_> {
    fn deref_mut(&mut self) -> &mut Mounts {
        self.0
    }
}

/// A handle to the mounted file system, once `mount` has run.
pub fn handle() -> Option<Storage> {
    HANDLE.get().clone()
}

pub fn mount() -> Storage {
    let storage = mount_any();
    if let Some(mounts) = FS.get().as_mut() {
        mounts.clear_disk_dirs();
    }
    *HANDLE.get() = Some(storage.clone());
    storage
}

fn mount_any() -> Storage {
    // Every disk we have a driver for (disks.rs). The first one that holds
    // BeeFS is mounted. The others are only read.
    if disks::count() == 0 {
        println!("[disk] no disk found (IDE or SATA)");
    }
    for index in 0..disks::count() {
        let mut desc = disks::get(index).map(|d| d.description.clone()).unwrap_or_default();
        let dev = match open_beefs_device(DiskRef(index)) {
            Ok((dev, true)) => {
                desc.push_str(", partition");
                dev
            }
            Ok((dev, false)) => dev,
            Err(e) => {
                println!("[disk] {desc}: error: {e}");
                continue;
            }
        };
        match mount_disk(dev) {
            Ok(Some((fs, boot))) => {
                println!("[disk] {desc}: BeeFS mounted (boot #{boot})");
                crash::PERSISTENT.store(true, Ordering::SeqCst);
                let mut mounts = Mounts::new(fs);
                match mount_data(index, &mut mounts) {
                    Ok(Some(mib)) => println!("[disk] data partition, {mib} MiB: mounted at {DATA_DIR}"),
                    Ok(None) => {}
                    Err(e) => println!("[disk] the data partition could not be mounted: {e}"),
                }
                *FS.get() = Some(mounts);
                *MOUNTED.get() = Some(index);
                return Storage { persistent: true, boot };
            }
            Ok(None) => println!("[disk] {desc}: not BeeFS, left untouched ('install' can put the OS on it)"),
            Err(e) => println!("[disk] {desc}: error: {e}"),
        }
    }
    ram_disk()
}

/// The data partition of an installed disk (install.rs), if this disk has
/// one: mount it at /data. Returns its size in MiB.
fn mount_data(index: usize, mounts: &mut Mounts) -> Result<Option<u64>, FsError> {
    let mut disk = DiskRef(index);
    let mut sector: Block = [0; 512];
    disk.read_block(0, &mut sector)?;
    let found = mbr_partitions(&sector).and_then(|p| p.into_iter().find(|p| p.0 == crate::install::DATA_PARTITION_TYPE && p.1 > 0));
    let Some((_, start, len)) = found else { return Ok(None) };
    let mut part: Box<dyn BlockDevice> = Box::new(Partition::new(disk, start, len)?);
    if !FileSystem::probe(&mut part)? {
        return Err(FsError::BadMagic);
    }
    let data: Fs = FileSystem::mount(part)?;
    mounts.root.mkdir_all(DATA_DIR)?; // the place it appears in `ls /`
    mounts.data = Some(data);
    Ok(Some(len / 2048))
}

/// Is a data partition mounted at /data?
pub fn has_data() -> bool {
    FS.get().as_ref().is_some_and(|m| m.has_data())
}

/// The disk (number in disks.rs) the mounted file system is on, if any.
pub fn mounted_disk() -> Option<usize> {
    *MOUNTED.get()
}

/// Let go of the disk and go on with an empty RAM disk: `install` does this
/// before it rewrites the disk the system was running from. Open files do
/// not exist in this kernel, so nothing is left hanging.
pub fn detach() -> Storage {
    crash::PERSISTENT.store(false, Ordering::SeqCst);
    *MOUNTED.get() = None;
    // Disks that were plugged in stay where they are.
    let extra = FS.get().as_mut().map(|m| core::mem::take(&mut m.extra)).unwrap_or_default();
    let storage = ram_disk();
    if let Some(mounts) = FS.get().as_mut() {
        for (name, fs) in extra {
            let _ = mounts.mount_extra(&name, fs);
        }
    }
    *HANDLE.get() = Some(storage.clone());
    storage
}

/// The device BeeFS lives on: the BeeFS partition of a boot disk
/// (tools/bootdisk.py), or the whole disk. True when partitioned.
pub fn open_beefs_device<D: BlockDevice + 'static>(disk: D) -> Result<(Box<dyn BlockDevice>, bool), FsError> {
    let (part, partitioned) = Partition::beefs_or_whole(disk)?;
    Ok((Box::new(part), partitioned))
}

fn ram_disk() -> Storage {
    let mut fs: Fs = FileSystem::format(Box::new(RamDisk::new(RAM_DISK_SIZE)) as Box<dyn BlockDevice>)
        .expect("RAM disk format");
    let _ = fs.write_file("/welcome.txt", b"This is a RAM disk: changes are lost when you reboot.\n");
    println!("[ram]  using a {} MiB RAM disk (not persistent)", RAM_DISK_SIZE >> 20);
    *FS.get() = Some(Mounts::new(fs));
    Storage { persistent: false, boot: 0 }
}

fn mount_disk(mut disk: Box<dyn BlockDevice>) -> Result<Option<(Fs, u32)>, FsError> {
    // Never format an unknown disk automatically: it could hold someone's data.
    if !FileSystem::probe(&mut disk)? {
        return Ok(None);
    }
    let mut fs: Fs = FileSystem::mount(disk)?;
    let boot = match fs.read_file("/system/boot_count") {
        Ok(d) => core::str::from_utf8(&d).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0),
        Err(FsError::NotFound) => 0u32,
        Err(e) => return Err(e),
    } + 1;
    fs.mkdir_all("/system")?;
    fs.write_file("/system/boot_count", format!("{boot}\n").as_bytes())?;
    fs.append("/system/boot.log", format!("boot #{boot}\n").as_bytes())?;
    Ok(Some((fs, boot)))
}
