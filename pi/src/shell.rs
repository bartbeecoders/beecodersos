//! The command line, typed on a USB keyboard or on the serial console: a
//! few commands to see that the board is alive.

extern crate alloc;

use crate::layouts::Layout;
use crate::{board, console, fb, heap, hive, irq, keys, net, print, println, selftest, timer, uart, usbhost, Boot};
use alloc::format;
use alloc::string::String;

const PROMPT: &str = "bee:pi$ ";
const COMMANDS: &[(&str, &str)] = &[
    ("help", "this list"),
    ("info", "the board, memory, CPU and screen"),
    ("uptime", "time since the OS started"),
    ("usb", "what is plugged in (as found at start-up)"),
    ("layout", "the keyboard layout: layout us, layout be"),
    ("net", "the network card, cable and address"),
    ("ping", "ping ADDRESS: is that machine there? (ping ADDRESS sizes: every size)"),
    ("beehive", "the link to the PC: beehive, beehive control on|off"),
    ("selftest", "run the kernel's self-tests"),
    ("crash", "cause a CPU exception (to test the report)"),
    ("reboot", "restart the board"),
];

pub fn banner(boot: &Boot) {
    fb::set_honey(true);
    println!(
        "BeeCodersOs {} for Raspberry Pi (pi build {})",
        env!("BEECODERS_VERSION"),
        env!("BEECODERS_PI_BUILD")
    );
    fb::set_honey(false);
    info(boot);
    println!("{}", usbhost::describe());
    let (passed, failed) = selftest::run(false);
    println!("self-tests: {} passed, {} failed", passed, failed);
    if !hive::summary().is_empty() {
        println!("{}", hive::describe());
    }
    println!("Type help: on a USB keyboard (layout {}), or on the serial console.", keys::layout().id());
}

fn info(boot: &Boot) {
    match board::revision() {
        Some(revision) => println!("board:  {} (revision {:x})", board::model_name(revision), revision),
        None => println!("board:  the firmware does not answer"),
    }
    let (used, size) = heap::usage();
    println!(
        "memory: {} MiB for the OS; heap {} KiB used of {} MiB",
        boot.memory >> 20,
        used >> 10,
        size >> 20
    );
    println!("cpu:    {}, started at EL{}, running at EL1, MMU and caches on", board::cpu_name(), boot.level);
    if boot.screen {
        let start = timer::micros();
        let cells = fb::redraw();
        let micros = timer::micros() - start;
        println!(
            "screen: {}x{}, {} columns x {} rows, {} cells drawn in {} ms",
            fb::WIDTH,
            fb::HEIGHT,
            fb::COLUMNS,
            fb::ROWS,
            cells,
            micros / 1000
        );
    } else {
        println!("screen: none (serial console only)");
    }
}

fn ping(argument: Option<&str>, sizes: bool) {
    let Some(to) = argument.and_then(beenet::Ipv4::parse) else {
        println!("ping ADDRESS, for example: ping 192.168.1.1");
        return;
    };
    if sizes {
        // One ping of every size from 0 to 186 bytes (frames of 42 to 228
        // bytes): a check of the card's driver.
        let replies = (0..187).filter(|size| matches!(net::ping(to, *size as u16, *size), net::Ping::Reply { .. })).count();
        println!("{} of 187 answered", replies);
        return;
    }
    let mut replies = 0;
    for sequence in 1..=4 {
        match net::ping(to, sequence, 32) {
            net::Ping::Reply { micros, ttl } => {
                replies += 1;
                println!("reply from {}: {}.{} ms, ttl {}", to, micros / 1000, micros % 1000 / 100, ttl);
            }
            net::Ping::Timeout => println!("no reply from {}", to),
            net::Ping::Failed(why) => {
                println!("ping: {}", why);
                return;
            }
        }
        if sequence < 4 {
            net::sleep(500);
        }
    }
    println!("{} of 4 answered", replies);
}

/// (minutes, seconds) since interrupts started, counted by the timer tick.
fn up() -> (u64, u64) {
    let seconds = irq::ticks() / irq::TICKS_PER_SECOND;
    (seconds / 60, seconds % 60)
}

/// The status row: a clock driven by the timer interrupt. A clock that
/// stands still means the OS (or its interrupts) stopped.
fn show_status() {
    let (minutes, seconds) = up();
    fb::status(&format!(
        " BeeCodersOs {} pi build {}   up {}:{:02}   {}   {}",
        env!("BEECODERS_VERSION"),
        env!("BEECODERS_PI_BUILD"),
        minutes,
        seconds,
        net::summary(),
        hive::summary()
    ));
}

/// Wait for a line (at most `line.len()` bytes), asleep between interrupts.
/// Meanwhile the activity LED blinks once a second and the status row's
/// clock runs: the signs of life without any cable.
fn read_line(line: &mut [u8], boot: &Boot) -> usize {
    let mut len = 0;
    let mut shown = u64::MAX;
    let mut asked = irq::ticks();
    loop {
        let half_seconds = irq::ticks() / (irq::TICKS_PER_SECOND / 2);
        if half_seconds != shown {
            shown = half_seconds;
            board::activity_led(half_seconds % 2 == 0);
            show_status();
        }
        let Some(byte) = uart::read_byte().or_else(keys::read_byte) else {
            irq::wait();
            // After every timer tick: has the keyboard news?
            let now = irq::ticks();
            if now != asked {
                asked = now;
                keys::poll();
                net::poll();
                if serve(boot) {
                    // The line being typed, again.
                    print!("{}{}", PROMPT, core::str::from_utf8(&line[..len]).unwrap_or(""));
                }
            }
            continue;
        };
        match byte {
            b'\r' | b'\n' => {
                println!();
                return len;
            }
            8 | 0x7F => {
                if len > 0 {
                    len -= 1;
                    console::erase();
                }
            }
            0x20..=0x7E if len < line.len() => {
                line[len] = byte;
                len += 1;
                print!("{}", byte as char);
            }
            _ => {}
        }
    }
}

pub fn run(boot: &Boot) -> ! {
    let mut line = [0u8; 120];
    loop {
        print!("{}", PROMPT);
        let len = read_line(&mut line, boot);
        // Only printable ASCII was stored.
        execute(core::str::from_utf8(&line[..len]).unwrap_or("").trim(), boot, false);
    }
}

/// A request from the PC (over the beehive link), if one waits. True: it
/// printed on the screen.
fn serve(boot: &Boot) -> bool {
    let Some(request) = hive::take_request() else { return false };
    let rid = String::from(request.str("rid").unwrap_or(""));
    match request.str("type") {
        Some("run") => {
            let mut output = String::new();
            println!();
            for command in request.str("cmd").unwrap_or("").lines().map(str::trim).filter(|c| !c.is_empty()).take(16) {
                fb::set_honey(true);
                println!("[from the PC] {}", command);
                fb::set_honey(false);
                console::capture();
                if command.split_whitespace().next() == Some("reboot") {
                    // The answer first: afterwards nobody is here to give it.
                    console::captured();
                    hive::send(hive::reply("ran", &rid).str("text", "restarting\n").finish());
                    hive::send(hive::reply("ran", &rid).bool("done", true).finish());
                    net::deliver(3000);
                    net::sleep(300); // and a moment for whatever passes it on
                }
                execute(command, boot, true);
                output += &console::captured();
            }
            for piece in hive::pieces(&output) {
                hive::send(hive::reply("ran", &rid).str("text", piece).finish());
            }
            hive::send(hive::reply("ran", &rid).bool("done", true).finish());
            true
        }
        Some("screenshot") if request.num("scale").unwrap_or(0) <= 0 => {
            let text = fb::text();
            for piece in hive::pieces(&text) {
                hive::send(hive::reply("shot", &rid).str("text", piece).finish());
            }
            hive::send(hive::reply("shot", &rid).bool("done", true).finish());
            false
        }
        Some("screenshot") => {
            let why = "this machine shows a text screen: ask for its text";
            hive::send(hive::reply("shot", &rid).bool("done", true).str("error", why).finish());
            false
        }
        _ => {
            hive::send(hive::reply("ran", &rid).bool("done", true).str("error", "the Pi cannot do that yet").finish());
            false
        }
    }
}

/// Carry out one command line. `remote`: it came from the PC.
fn execute(text: &str, boot: &Boot, remote: bool) {
    let command = text.split_whitespace().next().unwrap_or("");
    let argument = text.split_whitespace().nth(1);
    match command {
        "" => {}
        "help" => {
            for (name, what) in COMMANDS {
                println!("  {:<8} {}", name, what);
            }
        }
        "info" => info(boot),
        "usb" => println!("{}", usbhost::describe()),
        "net" => println!("{}", net::describe()),
        "ping" => ping(argument, text.split_whitespace().nth(2) == Some("sizes")),
        "beehive" => match (argument, text.split_whitespace().nth(2)) {
            (None, _) => println!("{}", hive::describe()),
            (Some("control"), Some(switch @ ("on" | "off"))) if !remote => {
                if hive::set_control(switch == "on") {
                    println!("remote control: {} (until the next start; to keep it: bee.control in cmdline.txt)", switch);
                } else {
                    println!("{}", hive::describe());
                }
            }
            (Some("control"), Some("on" | "off")) => println!("beehive control: only at the Pi itself"),
            _ => println!("beehive, beehive control on, beehive control off"),
        },
        "layout" => {
            match argument.map(Layout::from_id) {
                Some(Some(layout)) => keys::set_layout(layout),
                Some(None) => println!("layouts: us, be"),
                None => {}
            }
            println!("keyboard layout: {} ({})", keys::layout().id(), keys::layout().name());
        }
        "uptime" => {
            let (minutes, seconds) = up();
            println!("up {} min {} s", minutes, seconds);
        }
        "selftest" => {
            let (passed, failed) = selftest::run(true);
            println!("self-tests: {} passed, {} failed", passed, failed);
        }
        "crash" if remote => println!("crash: only at the Pi itself (the OS stops until its power is switched off and on)"),
        "crash" => {
            println!("reading address 0");
            // SAFETY: none, on purpose: page 0 is not mapped, so this
            // read is a data abort and ends in `exception_report`.
            let value = unsafe { core::ptr::read_volatile(core::ptr::null::<u64>()) };
            println!("no exception: read {:#x}", value);
        }
        "reboot" => {
            println!("restarting");
            board::reboot();
        }
        other => println!("{}: no such command (try help)", other),
    }
}
