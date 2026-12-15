//! BeeCodersOs for the Raspberry Pi 3 Model B: the first step of
//! Docs/raspberry-pi-plan.html. It starts, says who it is on the serial
//! console and on HDMI, blinks the activity LED and takes a few commands.

#![no_std]
#![no_main]

mod board;
mod console;
mod fb;
#[path = "../../kernel/src/font.rs"]
mod font; // the same font as the PC kernel
mod gpio;
mod mailbox;
mod mmio;
mod shell;
mod timer;
mod uart;

core::arch::global_asm!(include_str!("boot.s"));

/// What start-up found out.
pub struct Boot {
    /// The exception level the firmware started us at (2 on the board).
    pub level: u64,
    pub screen: bool,
}

#[no_mangle]
extern "C" fn kmain(_device_tree: u64, level: u64) -> ! {
    uart::init();
    let screen = fb::init();
    let boot = Boot { level, screen };
    shell::banner(&boot);
    shell::run(&boot)
}

fn stop() -> ! {
    loop {
        // SAFETY: waiting; nothing wakes us for good, hence the loop.
        unsafe { core::arch::asm!("wfe", options(nomem, nostack)) };
    }
}

#[no_mangle]
extern "C" fn exception_report(entry: u64, syndrome: u64, address: u64, fault: u64) -> ! {
    fb::set_color(fb::HONEY);
    println!();
    println!("CPU exception (vector {}): the OS stopped.", entry);
    println!("  syndrome {:#x}, at {:#x}, fault address {:#x}", syndrome, address, fault);
    stop()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    fb::set_color(fb::HONEY);
    println!();
    println!("KERNEL PANIC: {}", info);
    stop()
}
