//! BeeCodersOs for the Raspberry Pi 3 Model B (Docs/raspberry-pi-plan.html).
//! It starts, switches memory management and interrupts on, says who it is
//! on the serial console and on HDMI, and takes a few commands.

#![no_std]
#![no_main]

mod board;
mod dtb;
mod dwc2;
mod ethernet;
mod console;
mod fb;
#[path = "../../kernel/src/font.rs"]
mod font; // the same font as the PC kernel
mod gpio;
extern crate alloc;

mod heap;
mod hive;
mod irq;
#[allow(dead_code)]
#[path = "../../kernel/src/json.rs"]
mod json; // the PC kernel's JSON
mod keys;
#[allow(dead_code)]
#[path = "../../kernel/src/layouts.rs"]
mod layouts; // the PC kernel's keyboard layouts
mod mailbox;
mod mmio;
mod mmu;
mod net;
mod selftest;
mod shell;
mod timer;
mod uart;
#[allow(dead_code)]
#[path = "../../kernel/src/usb.rs"]
mod usb; // the PC kernel's USB code that does not depend on a controller
mod usbhost;

/// What the shared PC code expects to find in its crate.
mod ring {
    pub use crate::mmio::Global;
}
mod time {
    pub fn uptime_ms() -> u64 {
        crate::timer::micros() / 1000
    }
}

core::arch::global_asm!(include_str!("boot.s"));

/// What start-up found out.
pub struct Boot {
    /// The exception level the firmware started us at (2 on the board).
    pub level: u64,
    pub screen: bool,
    /// Bytes of memory the firmware leaves to the OS.
    pub memory: usize,
}

#[no_mangle]
extern "C" fn kmain(device_tree: u64, level: u64) -> ! {
    uart::init();
    // If the firmware does not say, 256 MiB is a size every Pi 3 has.
    let memory = board::memory_bytes().map_or(256 << 20, |bytes| bytes as usize);
    // Before memory is handed out or page 0 goes away: the command line.
    keep_command_line(device_tree as usize, memory);
    mmu::init(memory);
    heap::init();
    let screen = fb::init();
    irq::init();
    usbhost::scan();
    hive::init(command_line());
    net::init();
    let boot = Boot { level, screen, memory };
    shell::banner(&boot);
    shell::run(&boot)
}

/// The kernel command line (the card's cmdline.txt, after what the
/// firmware puts before it), copied out of the device tree at start-up.
static COMMAND_LINE: mmio::Global<([u8; 2048], usize)> = mmio::Global::new(([0; 2048], 0));

fn keep_command_line(device_tree: usize, memory: usize) {
    if device_tree == 0 || device_tree % 4 != 0 || device_tree >= memory - 40 {
        return;
    }
    // SAFETY: inside memory (checked); the size the header claims is
    // checked against the end of memory before more is read.
    let header = unsafe { core::slice::from_raw_parts(device_tree as *const u8, 40) };
    let Some(size) = dtb::total_size(header).filter(|size| *size <= memory - device_tree) else { return };
    // SAFETY: as above.
    let blob = unsafe { core::slice::from_raw_parts(device_tree as *const u8, size) };
    if let Some(line) = dtb::bootargs(blob) {
        let kept = COMMAND_LINE.get();
        // Our settings are at the end: keep the tail if it is too long.
        let bytes = line.as_bytes();
        let bytes = &bytes[bytes.len().saturating_sub(kept.0.len())..];
        kept.0[..bytes.len()].copy_from_slice(bytes);
        kept.1 = bytes.len();
    }
}

pub fn command_line() -> &'static str {
    let kept = COMMAND_LINE.get();
    // A cut in the middle of a character loses the line's first word only.
    match core::str::from_utf8(&kept.0[..kept.1]) {
        Ok(line) => line,
        Err(_) => "",
    }
}

fn stop() -> ! {
    // SAFETY: no more interrupts: what is on the screen stays.
    unsafe { core::arch::asm!("msr daifset, #0xf", options(nomem, nostack)) };
    loop {
        // SAFETY: waiting; nothing wakes us for good, hence the loop.
        unsafe { core::arch::asm!("wfe", options(nomem, nostack)) };
    }
}

/// What kind of exception a syndrome (ESR_EL1) describes.
fn exception_class(syndrome: u64) -> &'static str {
    match syndrome >> 26 {
        0x00 => "unknown instruction",
        0x07 => "floating point not allowed",
        0x15 => "system call",
        0x20 | 0x21 => "instruction abort (a jump to where no memory is)",
        0x22 => "misaligned program counter",
        0x24 | 0x25 => "data abort (access to where no memory is)",
        0x26 => "misaligned stack pointer",
        0x2C => "floating point exception",
        0x3C => "breakpoint",
        _ => "other",
    }
}

#[no_mangle]
extern "C" fn exception_report(entry: u64, frame: &irq::Frame) -> ! {
    let (syndrome, fault): (u64, u64);
    // SAFETY: reading the registers that describe the exception.
    unsafe {
        core::arch::asm!("mrs {}, esr_el1", out(reg) syndrome, options(nomem, nostack));
        core::arch::asm!("mrs {}, far_el1", out(reg) fault, options(nomem, nostack));
    }
    fb::set_honey(true);
    println!();
    println!("CPU exception: {}", exception_class(syndrome));
    println!(
        "The OS stopped. Vector {}, syndrome {:#x}, at {:#x}, fault address {:#x}",
        entry, syndrome, frame.elr, fault
    );
    fb::set_honey(false);
    for (i, value) in frame.x.iter().enumerate() {
        print!("  x{:<2} {:016x}", i, value);
        if i % 3 == 2 {
            println!();
        }
    }
    println!("  sp  {:016x}", frame as *const irq::Frame as u64 + 800);
    stop()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    fb::set_honey(true);
    println!();
    println!("KERNEL PANIC: {}", info);
    stop()
}
