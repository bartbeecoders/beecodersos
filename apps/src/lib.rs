//! What an app may ask BeeCodersOs for.
//!
//! An app is a `no_std` Rust program compiled to WebAssembly
//! (`tools/build-apps.sh`). It runs in the kernel's sandbox
//! (`beenet/src/wasm.rs`, `kernel/src/apps.rs`): it has its own memory and
//! these functions, nothing else. A file `NAME.wasm` in `/apps` on the OS is
//! the command `NAME`.
//!
//! ```ignore
//! #![no_std]
//! #![no_main]
//! use bee::println;
//!
//! #[no_mangle]
//! pub extern "C" fn main() {
//!     println!("Hello, {}!", bee::args());
//! }
//! ```

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::fmt;

mod sys {
    #[link(wasm_import_module = "bee")]
    extern "C" {
        pub fn print(text: *const u8, len: usize);
        pub fn read_line(buffer: *mut u8, size: usize) -> i32;
        pub fn args(buffer: *mut u8, size: usize) -> i32;
        pub fn time_ms() -> i64;
        pub fn exit(code: i32) -> !;
        pub fn file_read(name: *const u8, name_len: usize, buffer: *mut u8, size: usize) -> i32;
        pub fn file_write(name: *const u8, name_len: usize, data: *const u8, size: usize) -> i32;
        pub fn file_remove(name: *const u8, name_len: usize) -> i32;
        pub fn show(pixels: *const u32, width: usize, height: usize) -> i32;
        pub fn key(wait_ms: u32) -> i32;
    }
}

/// Prints text where the command's output goes (the screen, a pipe, a file).
pub fn print(text: &str) {
    unsafe { sys::print(text.as_ptr(), text.len()) }
}

/// A line typed by the user (or the next line piped in), without its end.
/// `None`: there is no more (Ctrl+D, or the end of the pipe).
pub fn read_line() -> Option<String> {
    let mut buffer = [0u8; 1024];
    let n = unsafe { sys::read_line(buffer.as_mut_ptr(), buffer.len()) };
    let n = usize::try_from(n).ok()?;
    Some(String::from_utf8_lossy(&buffer[..n.min(buffer.len())]).into_owned())
}

/// What was typed after the command's name.
pub fn args() -> String {
    let mut buffer = [0u8; 1024];
    let n = unsafe { sys::args(buffer.as_mut_ptr(), buffer.len()) };
    let n = usize::try_from(n).unwrap_or(0).min(buffer.len());
    String::from_utf8_lossy(&buffer[..n]).into_owned()
}

/// The words typed after the command's name.
pub fn words() -> Vec<String> {
    args().split_whitespace().map(String::from).collect()
}

/// Milliseconds since the machine started.
pub fn time_ms() -> u64 {
    unsafe { sys::time_ms() as u64 }
}

/// Ends the app; a code other than 0 means it failed.
pub fn exit(code: i32) -> ! {
    unsafe { sys::exit(code) }
}

/// One of the app's own files (in `/apps/data/APP` on the OS): a plain
/// name like "list.txt", no folders. `None`: there is no such file.
pub fn read_file(name: &str) -> Option<Vec<u8>> {
    let size = unsafe { sys::file_read(name.as_ptr(), name.len(), core::ptr::null_mut(), 0) };
    let mut data = alloc::vec![0u8; usize::try_from(size).ok()?];
    let again = unsafe { sys::file_read(name.as_ptr(), name.len(), data.as_mut_ptr(), data.len()) };
    (again == size).then_some(data)
}

/// Writes one of the app's own files (1 MiB at most, 32 files); `false`:
/// the OS refused (no room, no folder for this app, not a plain name).
pub fn write_file(name: &str, data: &[u8]) -> bool {
    unsafe { sys::file_write(name.as_ptr(), name.len(), data.as_ptr(), data.len()) == 0 }
}

pub fn remove_file(name: &str) -> bool {
    unsafe { sys::file_remove(name.as_ptr(), name.len()) == 0 }
}

/// Shows a picture in the app's window: `width` x `height` pixels of
/// 0xRRGGBB, line by line, scaled to the window. An app that uses this
/// runs in a window of its own (and cannot print). `false`: the window was
/// closed, so the app should end.
pub fn show(pixels: &[u32], width: usize, height: usize) -> bool {
    pixels.len() >= width * height && unsafe { sys::show(pixels.as_ptr(), width, height) == 0 }
}

/// A key typed in the app's window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    /// Another key, by its code.
    Other(u32),
    /// Nothing was typed in that time.
    None,
    /// The window was closed: the app should end.
    Closed,
}

/// Waits `wait_ms` at most for a key in the app's window. Between two
/// pictures of something that moves, this is also the pause.
pub fn key(wait_ms: u32) -> Key {
    match unsafe { sys::key(wait_ms) } {
        0 => Key::None,
        10 => Key::Enter,
        8 => Key::Backspace,
        9 => Key::Tab,
        27 => Key::Escape,
        0x11_0001 => Key::Left,
        0x11_0002 => Key::Right,
        0x11_0003 => Key::Up,
        0x11_0004 => Key::Down,
        code if code < 0 => Key::Closed,
        code => match char::from_u32(code as u32).filter(|c| !c.is_control()) {
            Some(c) => Key::Char(c),
            None => Key::Other(code as u32),
        },
    }
}

pub struct Out;

impl fmt::Write for Out {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        print(text);
        Ok(())
    }
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{
        let _ = core::fmt::Write::write_fmt(&mut $crate::Out, format_args!($($arg)*));
    }};
}

#[macro_export]
macro_rules! println {
    () => { $crate::print("\n") };
    ($($arg:tt)*) => {{
        $crate::print!($($arg)*);
        $crate::print("\n");
    }};
}

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("app panic: {}", info.message());
    exit(101)
}

/// Memory for `alloc`: handed out from the end of the app's memory, which
/// grows as needed. Freed blocks up to 32 KiB are kept in lists by size
/// (powers of two) and used again; a larger one is given back only when it
/// is the last one handed out.
struct Heap {
    next: UnsafeCell<usize>,
    end: UnsafeCell<usize>,
    free: UnsafeCell<[usize; 16]>,
}

// An app has one thread.
unsafe impl Sync for Heap {}

#[cfg_attr(target_arch = "wasm32", global_allocator)]
#[allow(dead_code)]
static HEAP: Heap = Heap { next: UnsafeCell::new(0), end: UnsafeCell::new(0), free: UnsafeCell::new([0; 16]) };

const PAGE: usize = 65536;

/// How large a block for this is, and which list it belongs to: 16, 32, ...
/// 32768 bytes (lists 4 to 15), or whole pages (no list).
fn block(layout: Layout) -> (usize, Option<usize>) {
    let size = layout.size().max(layout.align()).max(16);
    if size <= PAGE / 2 {
        let size = size.next_power_of_two();
        (size, Some(size.trailing_zeros() as usize))
    } else {
        (size.saturating_add(PAGE - 1) & !(PAGE - 1), None)
    }
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let (size, list) = block(layout);
        let free = &mut *self.free.get();
        if let Some(list) = list {
            if free[list] != 0 {
                let block = free[list] as *mut usize;
                free[list] = *block;
                return block as *mut u8;
            }
        }
        let next = &mut *self.next.get();
        let end = &mut *self.end.get();
        if *end == 0 {
            // The first time: the heap starts where the memory ends now.
            *next = memory_bytes();
            *end = *next;
        }
        // A block of 2^n bytes starts at a multiple of 2^n (a page at most).
        let align = size.min(PAGE);
        let start = (*next + align - 1) & !(align - 1);
        let Some(after) = start.checked_add(size).filter(|&after| after < 1 << 31) else { return core::ptr::null_mut() };
        if after > *end {
            if grow((after - *end).div_ceil(PAGE)) == usize::MAX {
                return core::ptr::null_mut();
            }
            *end = memory_bytes();
        }
        *next = after;
        start as *mut u8
    }

    unsafe fn dealloc(&self, block_start: *mut u8, layout: Layout) {
        let (size, list) = block(layout);
        match list {
            Some(list) => {
                let free = &mut *self.free.get();
                *(block_start as *mut usize) = free[list];
                free[list] = block_start as usize;
            }
            None => {
                let next = &mut *self.next.get();
                if block_start as usize + size == *next {
                    *next = block_start as usize;
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn grow(pages: usize) -> usize {
    core::arch::wasm32::memory_grow(0, pages)
}
#[cfg(target_arch = "wasm32")]
fn memory_bytes() -> usize {
    core::arch::wasm32::memory_size(0) * 65536
}
#[cfg(not(target_arch = "wasm32"))]
fn grow(_pages: usize) -> usize {
    usize::MAX
}
#[cfg(not(target_arch = "wasm32"))]
fn memory_bytes() -> usize {
    0
}
