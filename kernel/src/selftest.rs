//! In-kernel self-tests: check kernel code that only runs inside the OS
//! (heap, queues, input decoders, shell parsing, BeeFS in the kernel).
//!
//! Run them with the `selftest` shell command, or at boot with `selftest` on
//! the kernel command line (`make check` does this in QEMU).
//!
//! Add a test: write `fn name() -> TestResult` below and list it in `TESTS`.
//! Tests must not touch hardware or the mounted disk.

use crate::input::Key;
use crate::layouts::{compose, Layout};
use crate::ring::Ring;
use crate::vga::Color;
use crate::json::{self, Obj, Value};
use crate::bootslots::{self, Phase};
use crate::pci::{self, Bar};
use crate::{allocator, console, e1000, keyboard, net, rand, serial, shell, time};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use beefs::{BlockDevice, FileKind, FileSystem, FsError, RamDisk};

type TestResult = Result<(), String>;

macro_rules! check {
    ($cond:expr) => {
        if !$cond {
            return Err(format!("line {}: check failed: {}", line!(), stringify!($cond)));
        }
    };
}

macro_rules! check_eq {
    ($left:expr, $right:expr) => {
        // `match` keeps temporaries alive for the comparison.
        match (&$left, &$right) {
            (l, r) => {
                if l != r {
                    return Err(format!("line {}: {} == {}\n      left:  {:?}\n      right: {:?}",
                        line!(), stringify!($left), stringify!($right), l, r));
                }
            }
        }
    };
}

const TESTS: &[(&str, fn() -> TestResult)] = &[
    ("swap: where a page is in the tables, and where a swap partition may go", swap_plan),
    ("swap: memory four times its RAM keeps what was written", swap_pager),
    ("llm: the tiny model computes what the reference does, in every kind of arithmetic", llm_engine),
    ("llm: model names, addresses, and what a processor can do", llm_names),
    ("llm: an answer's words stay whole at the edge of the terminal", llm_wrap),
    ("event log: repeated commands are folded", eventlog_repeats),
    ("windows: resized with the grip, in whole characters", wm_resize),
    ("timers: durations and what is left", timer_durations),
    ("launcher: finding programs by name", launcher_search),
    ("widgets: clicks, drags and keys become events, and what is drawn", ui_widgets),
    ("widgets: the gallery does what its widgets say", ui_gallery),
    ("widgets: a sidebar, the places of a program at the left", ui_sidebar),
    ("widgets: large letters are smoothed, not only doubled", ui_large_letters),
    ("widgets: a line around what has the keys, after a key only", ui_focus_ring),
    ("widgets: a card, a surface for what belongs together", ui_card),
    ("widgets: the control panel shows its places and the machine's numbers", ui_settings),
    ("widgets: typing in a text field, choosing and scrolling in a list", ui_field_list),
    ("widgets: tabs, hidden widgets, symbols and buttons with one", ui_tabs_symbols),
    ("widgets: a select's menu and a question lie over the rest", ui_popups),
    ("widgets for apps: numbers in, numbers out, limits on all of it", ui_for_apps),
    ("widgets: in a larger window they follow its edges or grow, as anchored", ui_anchors),
    ("widgets: a picture of the program's pixels, and the pointer on it", ui_picture),
    ("widgets: a text area of many lines, its rows and its cursor", ui_area),
    ("widgets: a tip shows when the pointer has rested, and goes again", ui_tips),
    ("widgets: a menu bar, its menus by the pointer and by the keys", ui_menus),
    ("widgets: radio buttons, one of a group on; the gallery's last page", ui_radio),
    ("widgets: a stepper, one less and one more", ui_stepper),
    ("widgets: a table is a list with columns, whose names can be clicked", ui_table),
    ("widgets: swatches, colors to choose one from", ui_swatches),
    ("widgets: a panel around others and a line between them take no clicks", ui_panel),
    ("widgets: a notice shows for a moment and goes by itself", ui_notice),
    ("widgets: a chart, numbers as bars", ui_chart),
    ("widgets: a link, words to click", ui_link),
    ("widgets: a badge, a number in a pill", ui_badge),
    ("widgets: segments, choices side by side", ui_segments),
    ("widgets: a secret field shows stars", ui_secret),
    ("widgets: a hint in a field while it is empty", ui_hint),
    ("widgets: a busy sign, a light going round", ui_busy),
    ("widgets: a label at the left, in the middle or at the right", ui_align),
    ("widgets: a paragraph goes on in the next row", ui_paragraph),
    ("widgets: a double click on a line of a list", ui_double_click),
    ("widgets: a button that warns is red", ui_danger),
    ("widgets: a rating, stars to light", ui_rating),
    ("widgets: a toggle, a button that stays down", ui_toggle),
    ("widgets: words that are pale, in the accent color or red", ui_ink),
    ("widgets: a trend, numbers as a line", ui_trend),
    ("widgets: crumbs, the way back", ui_crumbs),
    ("widgets: an avatar, a disc with letters", ui_avatar),
    ("widgets: a meter, how full", ui_meter),
    ("widgets: keys, each a cap", ui_keys),
    ("widgets: a note, words in a box", ui_note),
    ("sizes for people (du)", human_sizes),
    ("apps: the sandbox runs the programs that come with the OS", apps_sandbox),
    ("Tab completion: what it adds", tab_completion),
    ("crash: restart or halt afterwards", crash_then),
    ("gfx: the fast drawing paths give the same picture", gfx_fast_paths),
    ("screen in memory: changed parts are copied, in batches", screen_in_memory),
    ("windows: order, focus by click, close box, contents", wm_windows),
    ("text editor: typing, moving, lines, what the window shows", text_editor),
    ("remote control: the keys a text stands for", remote_keys),
    ("file manager: order, choosing, questions, what the window shows", file_manager),
    ("mouse: clicks inside windows, desktop buttons", mouse_clicks),
    ("cpu: name, features, the list of processors", cpu_facts),
    ("processors: every piece of a job runs exactly once, also nested", smp_jobs),
    ("processors: started at boot or not", smp_choice),
    ("web viewer: links, scrolling, back, addresses", web_viewer),
    ("web start page: written once, old unchanged ones brought up to date", web_start_page),
    ("text tools: head, tail, wc, grep", text_tools),
    ("do: the plan in an answer, commands it may not run", do_plan),
    ("monitor: bars, sizes, what the window shows", monitor_render),
    ("time zones: UTC, offsets, CET with summer time, the desktop clock", time_zones),
    ("pictures: BMP and PPM in and out, damaged files, fitting", pictures),
    ("wallpaper: covering the screen, behind the windows", wallpaper),
    ("sound: WAV files, tones, notes", sound_files),
    ("sound: the way from a speaker to a converter", sound_routes),
    ("file manager icons: grid, moving, clicks, thumbnails", file_icons),
    ("crypto for TLS: X25519, HKDF, AES-128-GCM (published vectors)", tls_crypto),
    ("certificates: real RSA and ECDSA chains to trusted roots, wrong names and dates refused", certificates),
    ("web pictures: lines kept for them, where they are drawn", web_pictures),
    ("remote desktop: a viewer's keys, the tiles that changed", vnc_parts),
    ("remote desktop: the PIN, and the door closing after wrong ones", vnc_pin),
    ("accounts: the file, passwords, what needs an admin", accounts),
    ("heap: alloc and free", heap_alloc_free),
    ("heap: 1 MiB buffer", heap_large_buffer),
    ("ring: order and overflow", ring_buffer),
    ("serial port: missing or stuck hardware never hangs", uart_limits),
    ("sata: command bytes and what a disk says about itself", sata_formats),
    ("serial: text and control keys", serial_decoder),
    ("serial: escape sequences and UTF-8", serial_escapes),
    ("keyboard: US layout", keyboard_us),
    ("keyboard: Belgian layout and dead keys", keyboard_be),
    ("keyboard: navigation and Ctrl", keyboard_nav),
    ("layouts: compose accents", layouts_compose),
    ("shell: tokenize", shell_tokenize),
    ("fileserver: settings and folders", fileserver_settings),
    ("shell: pipes are cut outside quotes", shell_split_pipes),
    ("console: collected output stops at its limit, on a whole character", capture_limit),
    ("shell: a script's lines and words", shell_script_lines),
    ("beefs: files and directories in RAM", beefs_ramdisk),
    ("json: build and escape", json_build),
    ("json: parse", json_parse),
    ("time: calendar conversion", time_calendar),
    ("shell: did-you-mean distance", shell_edit_distance),
    ("shell: calc expressions", shell_calc),
    ("slots: parse and patch limine.conf", slots_state),
    ("pci: config address and BAR decoding", pci_decoding),
    ("display: sizes, boot flags, pixel formats, framebuffer checks", display_basics),
    ("display: the bootloader's framebuffer, also wrong and cut short", bootfb_parsing),
    ("display: text drawn as pixels in every pixel format", fbcon_drawing),
    ("display: wrap, scroll, clear and cursor on a framebuffer", fbcon_screen),
    ("display: odd framebuffer sizes never write outside", fbcon_bounds),
    ("display: double-size font, saved settings, write-combining pages", display_g3),
    ("beehive link: saved settings, the hash the proof is built on", hive_link),
    ("install: partition layout, first sector, the sentence to erase a disk", install_layout),
    ("install: what is on a disk (empty, ours, unfinished, another system)", install_inspect),
    ("install: files in the boot partition, also damaged ones", install_fat),
    ("install: memory kept for the bootloader's files; paths on / and /data", install_memory_and_paths),
    ("remote work: which kernel to fetch, where a command's output ends, reading the screen", remote_work),
    ("usb: what devices say about themselves, also cut short", usb_descriptors),
    ("camera: pictures to pixels, the mirror, saved JPEGs", camera_pictures),
    ("usb: keyboard reports become key presses, mouse reports movement", usb_reports),
    ("usb disks: names, the label, the partition table, the list of disks left alone", usbdisk_parts),
    ("usb disks: formatting gives a named disk; paths under /disks find it", usbdisk_format_and_paths),
    ("usb disks: the window's pages ask before they format, and say what they make", diskui_pages),
    ("usb: xHCI rings and requests", xhci_rings),
    ("desktop: mouse pointer, dragging a window, repairing the screen", wm_mouse),
    ("desktop: rectangles and drawing stay inside the screen", gfx_canvas),
    ("desktop: on by default, boot flag before saved choice", desktop_setting),
    ("desktop: where the terminal window goes", wm_layout),
    ("desktop: background, window frames, terminal inside its window", wm_drawing),
    ("pci: capability lists, also broken ones", pci_capability_lists),
    ("interrupts: a device line that keeps firing is switched off", interrupt_storm_guard),
    ("net: frames, MAC text, descriptor rings", net_basics),
    ("rand: generator", rand_generator),
    ("net: address settings", net_config),
    ("net: two stacks ping each other (beenet in the kernel)", net_stack_ping),
    ("net: TCP connection between two stacks", net_stack_tcp),
    ("net: web addresses, time replies, host:port (phase N5)", net_clients),
    ("httpd: saved setting", httpd_setting),
    ("remote shell: setting and password check", remote_shell_guard),
    ("threads: take turns, sleep, end", threads_take_turns),
    ("threads: no switch while the file system is in use", threads_respect_the_file_system),
    ("threads: a second shell runs in its own session", second_shell_session),
];

/// Run every test silently (the health check of a trial kernel).
pub fn passes() -> bool {
    TESTS.iter().all(|(_, test)| test().is_ok())
}

/// Run every test and print the results. Returns true when all passed.
pub fn run() -> bool {
    println!("[test] running {} self-tests", TESTS.len());
    let mut failed = 0;
    for (name, test) in TESTS {
        match test() {
            Ok(()) => {
                console::set_color(Color::LightGreen, Color::Black);
                print!("  ok    ");
                console::set_color(Color::LightGray, Color::Black);
                println!("{name}");
            }
            Err(msg) => {
                failed += 1;
                console::set_color(Color::LightRed, Color::Black);
                print!("  FAIL  ");
                console::set_color(Color::LightGray, Color::Black);
                println!("{name}\n      {msg}");
            }
        }
    }
    println!("selftest: {} passed, {} failed", TESTS.len() - failed, failed);
    failed == 0
}

// --- tests ---------------------------------------------------------------------

fn heap_alloc_free() -> TestResult {
    let before = allocator::used();
    {
        let v: Vec<u64> = (0..4096).collect();
        let b = Box::new([7u8; 512]);
        check!(allocator::used() >= before + 4096 * 8 + 512);
        check_eq!(v[4095], 4095);
        check_eq!(b[511], 7);
    }
    check_eq!(allocator::used(), before);
    Ok(())
}

fn heap_large_buffer() -> TestResult {
    let mut buf = vec![0u8; 1 << 20];
    for (i, b) in buf.iter_mut().enumerate() {
        *b = (i % 251) as u8;
    }
    check!(buf.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
    Ok(())
}

fn ring_buffer() -> TestResult {
    let r: Ring<4> = Ring::new(); // holds N-1 = 3 bytes
    check!(r.is_empty());
    for b in 1..=4 {
        r.push(b); // the 4th byte is dropped: queue full
    }
    check_eq!(r.pop(), Some(1));
    r.push(5);
    check_eq!([r.pop(), r.pop(), r.pop(), r.pop()], [Some(2), Some(3), Some(5), None]);
    check!(r.is_empty());
    Ok(())
}

fn sata_formats() -> TestResult {
    use crate::ahci::{command_fis, parse_identity, Identity};
    // Runs of sectors: all on the disk, in memory the controller can use.
    use crate::ahci::run_fits;
    check!(run_fits(0, 2048, 4096, 0x10_0000));
    check!(run_fits(4095, 1, 4096, 0x10_0000));
    check!(!run_fits(4095, 2, 4096, 0x10_0000)); // past the end of the disk
    check!(!run_fits(u64::MAX, 2, 4096, 0x10_0000)); // no wrapping round
    check!(!run_fits(0, 0, 4096, 0x10_0000));
    check!(!run_fits(0, 8, 4096, 0x10_0001)); // an odd address
    check!(!run_fits(0, 8, 4096, 0xFFFF_F800)); // would reach past 4 GiB
    check!(run_fits(0, 4, 4096, 0xFFFF_F800));
    // The number of sectors goes into bytes 12 and 13 of the command.
    check_eq!(command_fis(0x25, 0, 2048)[12..14], [0x00, 0x08]);
    // Read one sector at a 48-bit address.
    let fis = command_fis(0x25, 0x1122_3344_5566, 1);
    check_eq!(fis[..4], [0x27, 0x80, 0x25, 0]);
    check_eq!(fis[4..7], [0x66, 0x55, 0x44]); // low half of the address
    check_eq!(fis[7], 0x40);
    check_eq!(fis[8..11], [0x33, 0x22, 0x11]); // high half
    check_eq!(fis[12..14], [1, 0]);
    check!(fis[14..].iter().all(|b| *b == 0));
    // A command without data (flush): no sector count.
    check_eq!(command_fis(0xEA, 0, 0)[12..14], [0, 0]);

    // What a disk answers to IDENTIFY: 256 words, text with swapped bytes.
    let mut id = [0u8; 512];
    let mut set = |word: usize, value: u16| id[word * 2..word * 2 + 2].copy_from_slice(&value.to_le_bytes());
    set(83, 1 << 10); // 48-bit addresses
    set(100, 0x5678);
    set(101, 0x1234);
    set(102, 0x0001);
    for (i, pair) in b"BeeDisk 3000    ".chunks(2).enumerate() {
        set(27 + i, (pair[0] as u16) << 8 | pair[1] as u16);
    }
    check_eq!(parse_identity(&id), Some(Identity { sectors: 0x1_1234_5678, model: String::from("BeeDisk 3000") }));
    // Not usable: no 48-bit addresses, no size, not a disk, all zeros, all ones.
    let mut bad = id;
    bad[83 * 2..83 * 2 + 2].fill(0);
    check_eq!(parse_identity(&bad), None);
    let mut bad = id;
    bad[100 * 2..104 * 2].fill(0);
    check_eq!(parse_identity(&bad), None);
    let mut bad = id;
    bad[1] = 0x80;
    check_eq!(parse_identity(&bad), None);
    check_eq!(parse_identity(&[0u8; 512]), None);
    check_eq!(parse_identity(&[0xFFu8; 512]), None);
    // Odd bytes in the model text never get through.
    let mut odd = id;
    odd[27 * 2..47 * 2].fill(0x07);
    check_eq!(parse_identity(&odd).map(|i| i.model), Some(String::new()));
    Ok(())
}

/// A made-up serial port at COM1 for `uart_limits`.
struct FakePort {
    /// Is there a chip at all? Without one every read gives 0xFF.
    there: bool,
    scratch: u8,
    /// What the line status register says.
    status: u8,
    reads: usize,
    sent: Vec<u8>,
}

impl crate::uart::Ports for FakePort {
    fn read(&mut self, port: u16) -> u8 {
        self.reads += 1;
        match port - crate::uart::COM1 {
            _ if !self.there => 0xFF,
            5 => self.status,
            7 => self.scratch,
            _ => b'x',
        }
    }
    fn write(&mut self, port: u16, value: u8) {
        match port - crate::uart::COM1 {
            0 if self.there => self.sent.push(value),
            7 => self.scratch = value,
            _ => {}
        }
    }
}

fn uart_limits() -> TestResult {
    use crate::uart::{Uart, COM1, RECEIVE_LIMIT, SEND_SPINS};
    let fake = |there, status| FakePort { there, scratch: 0, status, reads: 0, sent: Vec::new() };

    // No port: found missing, and after that it costs nothing at all.
    let (mut port, mut io) = (Uart::new(COM1), fake(false, 0));
    check!(!port.init(&mut io));
    io.reads = 0;
    check!(!port.send(&mut io, b'a'));
    port.receive(&mut io, |_| {});
    port.enable_rx_interrupt(&mut io);
    check_eq!(io.reads, 0);

    // A working port: found, set up (the divisor is not data), bytes go out.
    let (mut port, mut io) = (Uart::new(COM1), fake(true, 0x60));
    check!(port.init(&mut io));
    io.sent.clear();
    check!(port.send(&mut io, b'a') && port.send(&mut io, b'b'));
    check_eq!(io.sent.as_slice(), b"ab");

    // A port that never becomes ready: one bounded wait, then no waiting...
    io.status = 0x00;
    io.reads = 0;
    check!(!port.send(&mut io, b'c'));
    check_eq!(io.reads, SEND_SPINS);
    check!(!port.send(&mut io, b'd') && !port.send(&mut io, b'e'));
    check_eq!(io.reads, SEND_SPINS + 2);
    // ...until it works again by itself.
    io.status = 0x20;
    check!(port.send(&mut io, b'f'));
    check_eq!(io.sent.as_slice(), b"abf");

    // A port that claims to have data forever: reading stops.
    io.status = 0x01;
    let mut taken = 0;
    port.receive(&mut io, |_| taken += 1);
    check_eq!(taken, RECEIVE_LIMIT);

    // The scratch register answers but the status reads as 0xFF, as empty
    // port addresses do: not treated as a port.
    let (mut port, mut io) = (Uart::new(COM1), fake(true, 0xFF));
    check!(!port.init(&mut io));
    Ok(())
}

fn serial_decoder() -> TestResult {
    use Key::*;
    check_eq!(serial::decode_for_test(b"ls\r\n"), vec![Char('l'), Char('s'), Enter]);
    check_eq!(serial::decode_for_test(b"a\nb"), vec![Char('a'), Enter, Char('b')]);
    check_eq!(serial::decode_for_test(&[0x7F, 0x08, 0x03, 0x01, b'\t']),
        vec![Backspace, Backspace, Ctrl('c'), Ctrl('a'), Tab]);
    Ok(())
}

fn serial_escapes() -> TestResult {
    use Key::*;
    check_eq!(serial::decode_for_test(b"\x1b[A\x1b[B\x1b[C\x1b[D"), vec![Up, Down, Right, Left]);
    check_eq!(serial::decode_for_test(b"\x1b[3~\x1b[1~\x1b[4~\x1bOH"), vec![Delete, Home, End, Home]);
    check_eq!(serial::decode_for_test("é€x".as_bytes()), vec![Char('é'), Char('€'), Char('x')]);
    check_eq!(serial::decode_for_test(b"\x1b[99~z"), vec![Char('z')]); // unknown sequence ignored
    Ok(())
}

fn keyboard_us() -> TestResult {
    use Key::*;
    // a, Shift+a, 1, Shift+1, space (with key releases in between).
    let codes = [0x1E, 0x9E, 0x2A, 0x1E, 0x9E, 0xAA, 0x02, 0x82, 0x36, 0x02, 0x82, 0xB6, 0x39, 0xB9];
    check_eq!(keyboard::decode_for_test(Layout::Us, &codes), vec![Char('a'), Char('A'), Char('1'), Char('!'), Char(' ')]);
    check_eq!(keyboard::decode_for_test(Layout::Us, &[0x1C, 0x0E, 0x0F, 0x01]), vec![Enter, Backspace, Tab, Escape]);
    // Super (E0 5B) with a key: for the desktop. Shift counts; let go, keys are normal again.
    use crate::input::SuperKey;
    let codes = [0xE0, 0x5B, 0x1C, 0xE0, 0x4B, 0x2A, 0xE0, 0x4D, 0xAA, 0x11, 0xE0, 0xDB, 0x11];
    check_eq!(
        keyboard::decode_for_test(Layout::Us, &codes),
        vec![Super(SuperKey::Enter, false), Super(SuperKey::Left, false), Super(SuperKey::Right, true), Super(SuperKey::Char('w'), false), Char('w')]
    );
    Ok(())
}

fn keyboard_be() -> TestResult {
    use Key::*;
    // AZERTY: the key where US has 'q' types 'a'; the US '1' key types '&'.
    check_eq!(keyboard::decode_for_test(Layout::BelgianPeriod, &[0x10, 0x02]), vec![Char('a'), Char('&')]);
    // AltGr (E0 38) + the '2' key = '@'.
    check_eq!(keyboard::decode_for_test(Layout::BelgianPeriod, &[0xE0, 0x38, 0x03, 0x83, 0xE0, 0xB8]), vec![Char('@')]);
    // Dead key '^' then 'e' = 'ê'; '^' then 'x' = '^', 'x'; '^' then space = '^'.
    check_eq!(keyboard::decode_for_test(Layout::BelgianPeriod, &[0x1A, 0x12]), vec![Char('ê')]);
    check_eq!(keyboard::decode_for_test(Layout::BelgianPeriod, &[0x1A, 0x2D]), vec![Char('^'), Char('x')]);
    check_eq!(keyboard::decode_for_test(Layout::BelgianPeriod, &[0x1A, 0x39]), vec![Char('^')]);
    Ok(())
}

fn keyboard_nav() -> TestResult {
    use Key::*;
    // Arrow keys (E0 prefix), Ctrl+C, keypad digits with Num Lock on.
    let codes = [0xE0, 0x48, 0xE0, 0x50, 0xE0, 0x4B, 0xE0, 0x4D, 0x1D, 0x2E, 0x9D, 0x4F, 0x53];
    check_eq!(keyboard::decode_for_test(Layout::Us, &codes), vec![Up, Down, Left, Right, Ctrl('c'), Char('1'), Char('.')]);
    Ok(())
}

fn layouts_compose() -> TestResult {
    check_eq!(compose('^', 'e'), Some('ê'));
    check_eq!(compose('¨', 'U'), Some('Ü'));
    check_eq!(compose('´', 'y'), Some('ý'));
    check_eq!(compose('~', 'n'), Some('ñ'));
    check_eq!(compose('^', 'x'), None);
    Ok(())
}

fn shell_script_lines() -> TestResult {
    use crate::textops::script_lines;
    let text = "# make a hive\n\n  mkdir $1\necho $2 $3 > $1/queen.txt\necho all: $* costs $0 or $\n";
    let lines = script_lines(text, &["/hive", "Maja"]);
    check_eq!(lines.len(), 3);
    check_eq!(lines[0], (3, String::from("mkdir /hive")));
    check_eq!(lines[1], (4, String::from("echo Maja  > /hive/queen.txt")));
    check_eq!(lines[2], (5, String::from("echo all: /hive Maja costs $0 or $")));
    check!(script_lines("# nothing\n\n", &[]).is_empty());
    Ok(())
}

fn fileserver_settings() -> TestResult {
    use crate::fileserver::{folder_problem, Setting, DEFAULT_FOLDER, DEFAULT_PORT};
    let key = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopq";
    let s = Setting::parse(&format!("on 9100\nfolder /data/share\nkey {key}\n"));
    check_eq!(s.port, Some(9100));
    check_eq!(s.folder.as_str(), "/data/share");
    check_eq!(s.key.as_str(), key);
    check_eq!(Setting::parse(&s.text()), s);
    // Off unless the file says on; a broken line keeps the safe default.
    check_eq!(Setting::parse("").port, None);
    check_eq!(Setting::parse("on").port, Some(DEFAULT_PORT));
    check_eq!(Setting::parse("on 0").port, None);
    check_eq!(Setting::parse("on lots").port, None);
    check_eq!(Setting::parse("on 9000\noff").port, None);
    check_eq!(Setting::parse("folder /system").folder.as_str(), DEFAULT_FOLDER);
    check_eq!(Setting::parse("folder /").folder.as_str(), DEFAULT_FOLDER);
    check_eq!(Setting::parse("key short").key.as_str(), "");
    check_eq!(Setting::parse("key has/slash/and/more/chars").key.as_str(), "");
    // Never the whole disk or the settings.
    for bad in ["/", "//", "/system", "/system/", "/system/log", "share", "/a/../system", "/a/./b", ""] {
        check!(folder_problem(bad).is_some());
    }
    for good in ["/share", "/data/share/", "/systems", "/home/maja"] {
        check!(folder_problem(good).is_none());
    }
    Ok(())
}

fn capture_limit() -> TestResult {
    use crate::console::capture_fit;
    check_eq!(capture_fit(0, "honey", 10), "honey");
    check_eq!(capture_fit(7, "honey", 10), "hon");
    check_eq!(capture_fit(10, "honey", 10), "");
    check_eq!(capture_fit(12, "honey", 10), "");
    // Never half a character: "é" takes two bytes.
    check_eq!(capture_fit(0, "bée", 2), "b");
    check_eq!(capture_fit(0, "bée", 3), "bé");
    check_eq!(capture_fit(0, "", 3), "");
    Ok(())
}

fn shell_split_pipes() -> TestResult {
    check_eq!(shell::split_pipes("ls /home"), alloc::vec!["ls /home"]);
    check_eq!(shell::split_pipes("ls | grep txt|sort -r"), alloc::vec!["ls ", " grep txt", "sort -r"]);
    check_eq!(shell::split_pipes(r#"grep "a|b" notes.txt | wc"#), alloc::vec![r#"grep "a|b" notes.txt "#, " wc"]);
    check_eq!(shell::split_pipes("ls |"), alloc::vec!["ls ", ""]);
    // A question for the AI is text, whatever is in it.
    check_eq!(shell::split_pipes("ask what does ls | sort do"), alloc::vec!["ask what does ls | sort do"]);
    Ok(())
}

fn shell_tokenize() -> TestResult {
    let words = |w: &[&str]| -> Result<Vec<String>, &'static str> { Ok(w.iter().map(|s| String::from(*s)).collect()) };
    check_eq!(shell::tokenize("  ls   /home  "), words(&["ls", "/home"]));
    check_eq!(shell::tokenize(r#"echo "a  b" c"#), words(&["echo", "a  b", "c"]));
    check_eq!(shell::tokenize(r#"touch """#), words(&["touch", ""]));
    check_eq!(shell::tokenize(""), words(&[]));
    check_eq!(shell::tokenize(r#"echo "open"#), Err("missing closing quote"));
    Ok(())
}

fn beefs_ramdisk() -> TestResult {
    let dev = Box::new(RamDisk::new(1024 * 1024)) as Box<dyn BlockDevice>;
    let mut fs = FileSystem::format(dev).map_err(|e| format!("format: {e}"))?;
    let e = |e: FsError| format!("{e}");
    fs.mkdir_all("/a/b").map_err(e)?;
    fs.write_file("/a/b/f.txt", b"hello").map_err(e)?;
    fs.append("/a/b/f.txt", b" bee").map_err(e)?;
    check_eq!(fs.read_file("/a/b/f.txt").map_err(e)?, b"hello bee".to_vec());

    // A file larger than the 10 direct blocks (uses the indirect block).
    let big: Vec<u8> = (0..20_000u32).map(|i| (i % 253) as u8).collect();
    fs.write_file("/a/big", &big).map_err(e)?;
    check_eq!(fs.metadata("/a/big").map_err(e)?.size, big.len() as u64);
    check!(fs.read_file("/a/big").map_err(e)? == big);

    fs.rename("/a/b/f.txt", "/a/g.txt").map_err(e)?;
    check!(!fs.exists("/a/b/f.txt"));
    let mut names: Vec<_> = fs.read_dir("/a").map_err(e)?.into_iter().map(|d| (d.name, d.kind)).collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    check_eq!(names, vec![
        (String::from("b"), FileKind::Directory),
        (String::from("big"), FileKind::File),
        (String::from("g.txt"), FileKind::File),
    ]);
    check_eq!(fs.remove("/a"), Err(FsError::DirectoryNotEmpty));
    check_eq!(fs.read_file("/nope"), Err(FsError::NotFound));
    let free_before = fs.stats().free_blocks;
    fs.remove("/a/big").map_err(e)?;
    check!(fs.stats().free_blocks > free_before);
    Ok(())
}

fn json_build() -> TestResult {
    let line = Obj::new().str("type", "ask").num("id", -7).bool("ok", true).str("text", "a \"q\"\n\\ é\u{1}").finish();
    check_eq!(line.as_str(), r#"{"type":"ask","id":-7,"ok":true,"text":"a \"q\"\n\\ é\u0001"}"#);
    check_eq!(Obj::new().finish().as_str(), "{}");
    Ok(())
}

fn json_parse() -> TestResult {
    let o = json::parse(r#" {"type":"line","id":12,"text":"caf\u00e9 \"x\"\n\ud83d\ude00 ok","f":false,"n":null,"x":1.5e3} "#)
        .ok_or("parse failed")?;
    check_eq!(o.str("type"), Some("line"));
    check_eq!(o.num("id"), Some(12));
    check_eq!(o.str("text"), Some("café \"x\"\n😀 ok"));
    check_eq!(o.get("f"), Some(&Value::Bool(false)));
    check_eq!(o.get("n"), Some(&Value::Null));
    check_eq!(o.num("x"), Some(1));
    check!(json::parse("{}").is_some());
    check!(json::parse("é{\"a\":1}").is_none());
    for bad in [r#"{"a":1"#, r#"{"a":[1]}"#, r#"{"a":{"b":1}}"#, r#"{"a" 1}"#, r#"{"a":1} x"#, r#"{"a":"\q"}"#] {
        check!(json::parse(bad).is_none());
    }
    // Round trip of the builder's own output.
    let line = Obj::new().str("k", "tab\tquote\" end").finish();
    check_eq!(json::parse(&line).ok_or("round trip")?.str("k"), Some("tab\tquote\" end"));
    Ok(())
}

fn time_calendar() -> TestResult {
    check_eq!(time::days_from_civil(1970, 1, 1), 0);
    check_eq!(time::days_from_civil(2000, 3, 1), 11017);
    check_eq!(time::civil_from_days(11016), (2000, 2, 29)); // leap day
    check_eq!(time::iso8601(1_794_668_645), "2026-11-14T15:04:05Z");
    for days in [-1000i64, 0, 59, 10957, 20000, 40000] {
        let (y, m, d) = time::civil_from_days(days);
        check_eq!(time::days_from_civil(y, m, d), days);
    }
    check_eq!(time::format_duration(65_000), "1m 05s");
    check_eq!(time::format_duration(90_061_000), "1d 1h 01m 01s");
    Ok(())
}

fn shell_calc() -> TestResult {
    use shell::calc;
    // precedence and parentheses; spacing does not matter
    check_eq!(calc("2 + 3"), Ok(5));
    check_eq!(calc("2+3*4"), Ok(14));
    check_eq!(calc("(2 + 3) * 4"), Ok(20));
    check_eq!(calc("10 - 4 - 3"), Ok(3));
    check_eq!(calc("100 / 10 / 5"), Ok(2));
    check_eq!(calc(" ((7)) "), Ok(7));
    // unary minus; / and % truncate toward zero
    check_eq!(calc("-7 / 2"), Ok(-3));
    check_eq!(calc("7 % 3"), Ok(1));
    check_eq!(calc("-7 % 3"), Ok(-1));
    check_eq!(calc("2 * -3"), Ok(-6));
    check_eq!(calc("-(2 + 3)"), Ok(-5));
    check_eq!(calc("--4"), Ok(4));
    check_eq!(calc("-9223372036854775808"), Ok(i64::MIN));
    // errors, never panics
    check_eq!(calc("1 / 0"), Err("division by zero"));
    check_eq!(calc("1 % 0"), Err("division by zero"));
    check_eq!(calc("9223372036854775807 + 1"), Err("overflow"));
    check_eq!(calc("99999999999999999999"), Err("overflow"));
    check_eq!(calc("-9223372036854775808 / -1"), Err("overflow"));
    check_eq!(calc("-9223372036854775808 % -1"), Err("overflow"));
    check_eq!(calc("-(-9223372036854775808)"), Err("overflow"));
    check_eq!(calc("4294967296 * 4294967296"), Err("overflow"));
    check_eq!(calc("2 +"), Err("parse error"));
    check_eq!(calc("abc"), Err("parse error"));
    check_eq!(calc(""), Err("parse error"));
    check_eq!(calc("2 3"), Err("parse error"));
    check_eq!(calc("(2 + 3"), Err("missing ')'"));
    check!(calc(&"(".repeat(1000)).is_err());
    check!(calc(&"-".repeat(1000)).is_err());
    Ok(())
}

fn shell_edit_distance() -> TestResult {
    check_eq!(shell::edit_distance("ls", "ls"), 0);
    check_eq!(shell::edit_distance("sl", "ls"), 2);
    check_eq!(shell::edit_distance("mkdri", "mkdir"), 2);
    check_eq!(shell::edit_distance("cat", "cart"), 1);
    check_eq!(shell::edit_distance("", "abc"), 3);
    Ok(())
}

fn slots_state() -> TestResult {
    // The first lines of limine.conf as tools/bootdisk.py writes them.
    let conf = b"#slots good=a trial=b state=pending build=000012\ndefault_entry: 2\n# rest\ntimeout: 0\n";
    let mut sector = [0u8; 512];
    sector[..conf.len()].copy_from_slice(conf);
    let st = bootslots::parse(&sector).ok_or("parse failed")?;
    check_eq!((st.good, st.trial, st.phase, st.build, st.default), (b'a', b'b', Phase::Pending, 12, b'b'));
    let armed = bootslots::State { phase: Phase::Armed, default: b'a', ..st };
    let before = sector;
    bootslots::render(&mut sector, &armed);
    check_eq!(&sector[..65], &b"#slots good=a trial=b state=armed   build=000012\ndefault_entry: 1"[..]);
    check_eq!(&sector[66..], &before[66..]); // nothing else changes
    check_eq!(bootslots::parse(&sector), Some(armed));
    let ok = bootslots::State { good: b'b', trial: b'-', phase: Phase::Ok, build: 7, default: b'b' };
    bootslots::render(&mut sector, &ok);
    check_eq!(bootslots::parse(&sector), Some(ok));
    sector[0] = b'x';
    check!(bootslots::parse(&sector).is_none());
    Ok(())
}

fn interrupt_storm_guard() -> TestResult {
    use crate::interrupts::{set_device_handler, storm_step, STORM_LIMIT};
    // Claimed interrupts never switch a line off, however many.
    let mut count = 0;
    for _ in 0..3 * STORM_LIMIT {
        let (next, off) = storm_step(count, true);
        check!(!off);
        count = next;
    }
    check_eq!(count, 0);
    // Unclaimed ones do, at the limit and not before; one claimed starts over.
    for i in 1..STORM_LIMIT {
        let (next, off) = storm_step(count, false);
        check!(!off);
        check_eq!(next, i);
        count = next;
    }
    check_eq!(storm_step(count, true), (0, false));
    check_eq!(storm_step(count, false), (STORM_LIMIT, true));
    check_eq!(storm_step(u32::MAX, false), (u32::MAX, true)); // no overflow
    // The system's own lines and lines that do not exist are refused.
    fn never() -> bool {
        false
    }
    for irq in [0, 1, 2, 3, 4, 16, 255] {
        check!(!set_device_handler(irq, never));
    }
    Ok(())
}

fn pci_capability_lists() -> TestResult {
    // A configuration space with three capabilities: MSI at 0x50, PCI
    // Express at 0x70, power management at 0xC8.
    let mut space = [0u8; 256];
    space[0x06] = 1 << 4;
    space[0x34] = 0x50;
    space[0x50..0x52].copy_from_slice(&[pci::CAP_MSI, 0x70]);
    space[0x70..0x72].copy_from_slice(&[pci::CAP_PCIE, 0xC8]);
    space[0xC8..0xCA].copy_from_slice(&[pci::CAP_POWER, 0x00]);
    let walk = |space: &[u8; 256]| pci::walk_capabilities(|offset| space[offset as usize]);
    check_eq!(walk(&space), alloc::vec![(pci::CAP_MSI, 0x50), (pci::CAP_PCIE, 0x70), (pci::CAP_POWER, 0xC8)]);
    // The low two bits of a pointer are not part of it.
    space[0x34] = 0x53;
    check_eq!(walk(&space).len(), 3);
    // A list that points back into itself ends there.
    space[0xC9] = 0x50;
    check_eq!(walk(&space).len(), 3);
    space[0x51] = 0x50;
    check_eq!(walk(&space), alloc::vec![(pci::CAP_MSI, 0x50)]);
    // A pointer into the standard header, or to the last byte, ends it too.
    space[0x51] = 0x3C;
    check_eq!(walk(&space).len(), 1);
    space[0x51] = 0xFF;
    space[0xFC] = 0x09;
    space[0xFD] = 0xFC;
    check_eq!(walk(&space), alloc::vec![(pci::CAP_MSI, 0x50), (0x09, 0xFC)]);
    // No list at all: the status bit is off, or nothing answers.
    space[0x06] = 0;
    check!(walk(&space).is_empty());
    check!(pci::walk_capabilities(|_| 0xFF).is_empty());
    // Every pointer leads to another entry: the walk still ends.
    let mut chain = [0u8; 256];
    chain[0x06] = 1 << 4;
    chain[0x34] = 0x40;
    for at in (0x40..0x100).step_by(4) {
        chain[at] = 0x09;
        chain[at + 1] = if at == 0xFC { 0x40 } else { at as u8 + 4 };
    }
    check_eq!(walk(&chain).len(), pci::MAX_CAPABILITIES);
    check_eq!(pci::capability_name(pci::CAP_MSIX), Some("MSI-X"));
    check_eq!(pci::capability_name(0x77), None);
    Ok(())
}

fn pci_decoding() -> TestResult {
    check_eq!(pci::config_address(0, 0, 0, 0), 0x8000_0000);
    check_eq!(pci::config_address(0, 3, 0, 0x10), 0x8000_1810);
    check_eq!(pci::config_address(1, 31, 7, 0x3F), 0x8001_FF3C); // offset rounded down to 4
    check_eq!(pci::decode_bar(0xFEBC_0000, 0), Bar::Memory { addr: 0xFEBC_0000, is_64bit: false });
    check_eq!(pci::decode_bar(0xFE00_000C, 0x1), Bar::Memory { addr: 0x1_FE00_0000, is_64bit: true });
    check_eq!(pci::decode_bar(0x0000_C041, 0), Bar::Io { port: 0xC040 });
    check_eq!(pci::decode_bar(0, 0xFFFF_FFFF), Bar::None);
    let d = pci::Device { bus: 0, dev: 3, func: 0, vendor: 0x8086, device: 0x100E, class: 2, subclass: 0, irq: 11 };
    check_eq!(d.class_name(), "Ethernet controller");
    Ok(())
}

fn net_basics() -> TestResult {
    let mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
    check_eq!(net::format_mac(&mac).as_str(), "52:54:00:12:34:56");
    let f = net::ethernet_frame(&[0xFF; 6], &mac, net::ETHERTYPE_TEST, b"hi");
    check_eq!(f, vec![0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 0x88, 0xB5, b'h', b'i']);
    // The card and the driver must agree on the descriptor layout.
    check_eq!(core::mem::size_of::<e1000::RxDesc>(), 16);
    check_eq!(core::mem::size_of::<e1000::TxDesc>(), 16);
    check_eq!(core::mem::align_of::<e1000::RxDesc>(), 16);
    check_eq!(e1000::ring_next(0, e1000::RX_RING), 1);
    check_eq!(e1000::ring_next(e1000::RX_RING - 1, e1000::RX_RING), 0);
    check!(net::MAX_FRAME <= e1000::BUFFER_SIZE);
    Ok(())
}

fn rand_generator() -> TestResult {
    let mut state = 1u64;
    check_eq!(rand::xorshift(&mut state), 0x47E4_CE4B_896C_DD1D);
    check!(state != 1);
    let (a, b, c) = (rand::next_u64(), rand::next_u64(), rand::next_u64());
    check!(a != b && b != c && a != c);
    check!(rand::next_u32() != rand::next_u32() || rand::next_u32() != rand::next_u32());
    Ok(())
}

fn net_config() -> TestResult {
    let c = net::parse_config("192.168.1.50/24 192.168.1.1").map_err(String::from)?;
    check_eq!((c.ip, c.prefix, c.gateway), (beenet::Ipv4([192, 168, 1, 50]), 24, Some(beenet::Ipv4([192, 168, 1, 1]))));
    check_eq!(net::format_config(&c).as_str(), "192.168.1.50/24 192.168.1.1");
    check_eq!(net::parse_config("10.0.0.2/8").map(|c| c.gateway), Ok(None));
    for bad in ["", "10.0.0.2", "10.0.0.0/24", "10.0.0.255/24", "10.0.0.2/24 10.0.1.1", "10.0.0.2/24 10.0.0.2",
                "10.0.0.2/24 gw", "10.0.0.2/24 10.0.0.1 extra", "10.0.0.2/33", "300.0.0.2/24"] {
        check!(net::parse_config(bad).is_err());
    }
    // The saved settings file.
    let s = net::parse_settings("static 10.0.0.2/24 10.0.0.1\ndns 1.1.1.1:5353\n").map_err(String::from)?;
    check!(matches!(s.mode, net::Mode::Static(_)));
    check_eq!(s.dns, Some((beenet::Ipv4([1, 1, 1, 1]), 5353)));
    check_eq!(net::format_settings(&s).as_str(), "static 10.0.0.2/24 10.0.0.1\ndns 1.1.1.1:5353");
    check_eq!(net::parse_settings("dhcp\n"), Ok(net::Settings { mode: net::Mode::Dhcp, dns: None }));
    check_eq!(net::parse_settings("none").map(|s| s.mode), Ok(net::Mode::Off));
    check_eq!(net::parse_settings("").map(|s| s.mode), Ok(net::Mode::Dhcp));
    check_eq!(net::parse_dns_server("9.9.9.9"), Some((beenet::Ipv4([9, 9, 9, 9]), 53)));
    for bad in ["dhcp now", "static", "dns 1.2.3", "dns 1.2.3.4:0", "dns 1.2.3.4:99999", "bogus"] {
        check!(net::parse_settings(bad).is_err());
    }
    Ok(())
}

fn net_stack_ping() -> TestResult {
    use beenet::{Config, Event, Ipv4, Stack};
    let (ip_a, ip_b) = (Ipv4([10, 9, 0, 1]), Ipv4([10, 9, 0, 2]));
    let mut a = Stack::new([2, 0, 0, 0, 0, 1], 1);
    let mut b = Stack::new([2, 0, 0, 0, 0, 2], 1);
    a.set_config(Some(Config { ip: ip_a, prefix: 24, gateway: None }));
    b.set_config(Some(Config { ip: ip_b, prefix: 24, gateway: None }));
    a.ping(ip_b, 7, 1, b"bee", 0).map_err(|e| String::from(e.message()))?;
    // Carry frames between the two until both are quiet.
    for _ in 0..10 {
        while let Some(f) = a.transmit() {
            b.receive(&f, 0);
        }
        while let Some(f) = b.transmit() {
            a.receive(&f, 0);
        }
    }
    check_eq!(a.take_event(), Some(Event::EchoReply { from: ip_b, id: 7, seq: 1, ttl: 64, len: 3 }));
    Ok(())
}

fn remote_shell_guard() -> TestResult {
    use crate::remote::{new_password, parse_setting, password_matches};
    check_eq!(parse_setting("on\n"), Some(23));
    check_eq!(parse_setting("on 2323"), Some(2323));
    for text in ["", "off", "on 0", "on 70000", "on 23 extra", "yes"] {
        check_eq!(parse_setting(text), None);
    }
    // Made-up passwords: the right shape, only clear characters, never twice the same.
    let (a, b) = (new_password(), new_password());
    check!(a != b);
    for p in [&a, &b] {
        check_eq!(p.len(), 14);
        for (i, c) in p.chars().enumerate() {
            check_eq!(c == '-', i == 4 || i == 9);
            check!(c == '-' || (c.is_ascii_lowercase() || c.is_ascii_digit()) && !"01ilo".contains(c));
        }
    }
    check!(password_matches(&a, &a));
    check!(password_matches(&a.replace('-', "").to_ascii_uppercase(), &a)); // typed without dashes, in capitals
    check!(!password_matches(&b, &a));
    check!(!password_matches(&a[..13], &a));
    check!(!password_matches(&format!("{a}x"), &a));
    check!(!password_matches("", &a));
    // No password, or a damaged file: nothing matches, not even the same text.
    check!(!password_matches("", ""));
    check!(!password_matches("abc", "abc"));
    check!(!password_matches("", "-- -"));
    Ok(())
}

fn httpd_setting() -> TestResult {
    use crate::httpd::parse_setting;
    check_eq!(parse_setting("on 8080\n"), Some(8080));
    check_eq!(parse_setting("on"), Some(80));
    // Anything unclear means off: the server never starts by accident.
    for text in ["", "off", "off 80", "on 0", "on 99999", "on eighty", "on 80 extra", "yes", "ON"] {
        check_eq!(parse_setting(text), None);
    }
    Ok(())
}

fn threads_take_turns() -> TestResult {
    use crate::thread;
    use alloc::rc::Rc;
    use core::cell::RefCell;
    let before = thread::list().len();
    let log = Rc::new(RefCell::new(String::new()));
    let mut ids = Vec::new();
    for name in ["a", "b", "c"] {
        let log = log.clone();
        let id = thread::spawn(name, None, move || {
            for round in 0..3 {
                log.borrow_mut().push_str(&format!("{name}{round} "));
                thread::yield_now();
            }
        });
        ids.push(id.ok_or("could not start a thread")?);
    }
    check_eq!(thread::list().len(), before + 3);
    for id in &ids {
        thread::join(*id);
    }
    check_eq!(log.borrow().as_str(), "a0 b0 c0 a1 b1 c1 a2 b2 c2 ");
    check!(ids.iter().all(|id| !thread::is_alive(*id)));

    // Sleeping threads wake in the order of their deadlines, and the main
    // thread keeps running meanwhile.
    log.borrow_mut().clear();
    let start = time::uptime_ms();
    let mut ids = Vec::new();
    for (name, ms) in [("slow", 60u64), ("fast", 20)] {
        let log = log.clone();
        ids.push(thread::spawn(name, None, move || {
            thread::sleep_ms(ms);
            log.borrow_mut().push_str(name);
        }));
    }
    let mut turns = 0u32;
    while ids.iter().any(|id| id.is_some_and(thread::is_alive)) {
        turns += 1;
        thread::pause(|| false);
    }
    check_eq!(log.borrow().as_str(), "fastslow");
    let took = time::uptime_ms() - start;
    check!((60..200).contains(&took));
    check!(turns >= 2);
    thread::yield_now(); // lets the scheduler clear away the ended threads
    check_eq!(thread::list().len(), before);
    check_eq!(thread::current_name().as_str(), thread::list().iter().find(|t| t.state == "running").map(|t| t.name.as_str()).unwrap_or(""));
    Ok(())
}

fn threads_respect_the_file_system() -> TestResult {
    use crate::thread;
    use alloc::rc::Rc;
    use core::cell::Cell;
    let Some(mut storage) = crate::storage::handle() else { return Err(String::from("no file system is mounted")) };
    let ran = Rc::new(Cell::new(false));
    let flag = ran.clone();
    let id = thread::spawn("other", None, move || flag.set(true)).ok_or("could not start a thread")?;
    {
        let mut fs = storage.fs();
        thread::yield_now();
        thread::pause(|| false); // sleeps until the next interrupt instead of switching
        check!(!ran.get());
        check!(fs.exists("/"));
    }
    thread::join(id);
    check!(ran.get());
    Ok(())
}

fn second_shell_session() -> TestResult {
    use crate::{session, thread};
    let storage = crate::storage::handle().ok_or("no file system is mounted")?;
    let id = session::open().ok_or("no free session")?;
    let shell = thread::spawn("shell2", Some(id), move || crate::shell::Shell::unlogged(storage).run_session());
    let Some(shell) = shell else {
        session::remove(id);
        return Err(String::from("could not start a thread"));
    };
    // Type one command, let it run, and only then the next: both shells are
    // alive at the same time, each with its own state.
    session::type_text(id, "echo hello from shell two\n");
    let start = time::uptime_ms();
    let mut output = String::new();
    while !output.contains("hello from shell two\n") && time::uptime_ms() - start < 2000 {
        thread::pause(|| false);
        output += &session::take_output(id);
    }
    session::type_text(id, "mkdir /tmp-shell2\ncd /tmp-shell2\npwd\ncat /nope\ncalc 6 * 7\ncd /\nrm /tmp-shell2\n");
    session::close(id);
    thread::join(shell);
    output += &session::take_output(id);
    session::remove(id);
    let lines: Vec<&str> = output.lines().collect();
    let expected = [
        "bee:/$ ",
        "hello from shell two",
        "bee:/$ ",
        "bee:/$ ",
        "bee:/tmp-shell2$ ",
        "/tmp-shell2",
        "bee:/tmp-shell2$ ",
        "/nope: no such file or directory",
        "bee:/tmp-shell2$ ",
        "42",
        "bee:/tmp-shell2$ ",
        "bee:/$ ",
        "bee:/$ ",
    ];
    check_eq!(lines.as_slice(), &expected[..]);
    check!(!thread::is_alive(shell));
    Ok(())
}

fn net_clients() -> TestResult {
    use beenet::http::{Response, Url};
    let url = Url::parse("http://Example.com:8080/a?b=1").map_err(|e| String::from(e.message()))?;
    check_eq!((url.host.as_str(), url.port, url.path.as_str()), ("example.com", 8080, "/a?b=1"));
    check_eq!(Url::parse("https://example.com/").map(|u| (u.secure, u.port)), Ok((true, 443)));
    check!(Url::parse("http://h/a b").is_err());
    let (mut response, mut body) = (Response::new(), Vec::new());
    for piece in b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n".chunks(5) {
        response.feed(piece, &mut body).map_err(|e| String::from(e.message()))?;
    }
    check!(response.complete());
    check_eq!((response.status(), body.as_slice()), (200, &b"abc"[..]));

    check_eq!(net::split_host_port("host", 69), Some(("host", 69)));
    check_eq!(net::split_host_port("10.0.2.2:6969", 69), Some(("10.0.2.2", 6969)));
    check_eq!(net::split_host_port("host:", 69), None);
    check_eq!(net::split_host_port("host:0", 69), None);
    check_eq!(net::split_host_port(":69", 69), None);
    check_eq!(net::split_host_port("", 69), None);

    let request = beenet::sntp::request(42);
    check_eq!(request.len(), 48);
    check!(beenet::sntp::parse_reply(&request, 42).is_err()); // our own request is not a reply
    Ok(())
}

fn net_stack_tcp() -> TestResult {
    use beenet::{CloseReason, Config, Ipv4, Stack, TcpError, TcpStatus};
    let (ip_a, ip_b) = (Ipv4([10, 9, 0, 1]), Ipv4([10, 9, 0, 2]));
    let mut a = Stack::new([2, 0, 0, 0, 0, 1], 11);
    let mut b = Stack::new([2, 0, 0, 0, 0, 2], 22);
    a.set_config(Some(Config { ip: ip_a, prefix: 24, gateway: None }));
    b.set_config(Some(Config { ip: ip_b, prefix: 24, gateway: None }));
    b.tcp_listen(7).map_err(|e| String::from(e.message()))?;
    let client = a.tcp_connect(ip_b, 7, 0).map_err(|e| String::from(e.message()))?;
    // Carry frames between the two; time stands still (nothing is lost, so no timers are needed).
    let carry = |a: &mut Stack, b: &mut Stack| {
        for _ in 0..20 {
            while let Some(f) = a.transmit() {
                b.receive(&f, 0);
            }
            while let Some(f) = b.transmit() {
                a.receive(&f, 0);
            }
        }
    };
    carry(&mut a, &mut b);
    check_eq!(a.tcp_status(client), Ok(TcpStatus::Open));
    let server = b.tcp_accept(7).ok_or("no connection at the server")?;
    let message: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect(); // several segments
    check_eq!(a.tcp_send(client, &message, 0), Ok(message.len()));
    a.tcp_close(client, 0).map_err(|e| String::from(e.message()))?;
    carry(&mut a, &mut b);
    let mut got = vec![0u8; 8192];
    let n = b.tcp_recv(server, &mut got, 0).map_err(|e| String::from(e.message()))?;
    check_eq!(n, message.len());
    check!(got[..n] == message[..]);
    check_eq!(b.tcp_recv(server, &mut got, 0), Err(TcpError::Closed(CloseReason::Normal)));
    Ok(())
}

fn display_basics() -> TestResult {
    use crate::display::{parse_mode, usable, Mode, PixelFormat};
    use crate::{bochs, bootargs};
    check_eq!(parse_mode("1920x1080"), Some((1920, 1080)));
    check_eq!(parse_mode("320x200"), Some((320, 200)));
    for bad in ["", "x", "1920", "1920x", "x1080", "0x0", "99999x1", "319x200", "1920x2161", "1920x1080x32", "-1x5", "a x b"] {
        check_eq!((bad, parse_mode(bad)), (bad, None));
    }
    // key=value words on the kernel command line.
    check_eq!(bootargs::value_in("test display=text mode=800x600", "display"), Some("text"));
    check_eq!(bootargs::value_in("test display=text mode=800x600", "mode"), Some("800x600"));
    check_eq!(bootargs::value_in("test displays=text nodisplay=x display", "display"), None);
    check_eq!(bootargs::value_in("display=", "display"), Some(""));
    // Colors in each pixel format.
    check_eq!(PixelFormat::Xrgb8888.encode(0x112233), 0x112233);
    check_eq!(PixelFormat::Xbgr8888.encode(0x112233), 0x332211);
    check_eq!(PixelFormat::Rgb888.encode(0xFF112233), 0x112233);
    check_eq!(PixelFormat::Rgb565.encode(0xFFFFFF), 0xFFFF);
    check_eq!(PixelFormat::Rgb565.encode(0xFF0000), 0xF800);
    check_eq!(PixelFormat::Rgb565.encode(0x00FF00), 0x07E0);
    check_eq!(PixelFormat::Rgb565.encode(0x0000FF), 0x001F);
    // A framebuffer is only used when all of it can be reached and its numbers add up.
    let hd = Mode { width: 1920, height: 1080, pitch: 1920 * 4, format: PixelFormat::Xrgb8888 };
    check!(usable(0xFD00_0000, &hd));
    check!(!usable(0, &hd)); // no address
    check!(!usable(0xB8000, &hd)); // inside low memory
    check!(!usable(0x1_0000_0000, &hd)); // above what is mapped
    check!(!usable(0xFFFF_0000, &hd)); // starts below 4 GiB, ends above
    check!(!usable(u64::MAX - 100, &hd)); // the end overflows
    check!(usable(0x1_0000_0000 - hd.bytes(), &hd)); // ends exactly at 4 GiB
    check!(!usable(0xFD00_0000, &Mode { pitch: 1920 * 4 - 1, ..hd })); // a line too short for its pixels
    check!(!usable(0xFD00_0000, &Mode { pitch: 0, ..hd }));
    check!(!usable(0xFD00_0000, &Mode { width: 0, ..hd }));
    check!(!usable(0xFD00_0000, &Mode { height: 0, ..hd }));
    check!(!usable(0xFD00_0000, &Mode { width: u32::MAX, pitch: u32::MAX, ..hd }));
    check!(usable(0xFD00_0000, &Mode { pitch: 1920 * 3, format: PixelFormat::Rgb888, ..hd }));
    // The Bochs card's ID register; 0xFFFF is what a machine without it answers.
    check!(bochs::id_ok(0xB0C5) && bochs::id_ok(0xB0C4));
    check!(!bochs::id_ok(0xB0C0) && !bochs::id_ok(0xFFFF) && !bochs::id_ok(0));
    Ok(())
}

/// A framebuffer in the heap for the display tests: every byte starts as
/// 0xEE, with `GUARD` spare bytes after the last line.
struct TestScreen {
    mode: crate::display::Mode,
    pixels: Vec<u8>,
}

impl TestScreen {
    const GUARD: usize = 64;

    fn new(width: u32, height: u32, extra_pitch: u32, format: crate::display::PixelFormat) -> Self {
        let pitch = width * format.bytes() as u32 + extra_pitch;
        let mode = crate::display::Mode { width, height, pitch, format };
        TestScreen { mode, pixels: vec![0xEE; mode.bytes() as usize + Self::GUARD] }
    }

    fn pixel(&self, x: usize, y: usize) -> u32 {
        let at = y * self.mode.pitch as usize + x * self.mode.format.bytes();
        let mut bytes = [0u8; 4];
        let n = self.mode.format.bytes();
        bytes[..n].copy_from_slice(&self.pixels[at..at + n]);
        u32::from_le_bytes(bytes)
    }

    fn color(&self, c: Color) -> u32 {
        self.mode.format.encode(crate::fbcon::PALETTE[c as usize])
    }

    /// Does the cell at (row, col) show exactly this character in these colors?
    fn shows(&self, row: usize, col: usize, c: char, fg: Color, bg: Color) -> bool {
        let palette = &crate::fbcon::PALETTE;
        self.shows_at(col * 8, row * 16, c, palette[fg as usize], palette[bg as usize])
    }

    /// Is this character drawn with its top left corner at pixel (x, y), in these 0xRRGGBB colors?
    fn shows_at(&self, x: usize, y: usize, c: char, fg: u32, bg: u32) -> bool {
        let glyph = &crate::font::FONT[crate::vga::cp437(c) as usize];
        (0..16).all(|gy| {
            (0..8).all(|gx| {
                let want = if glyph[gy] & (0x80 >> gx) != 0 { fg } else { bg };
                self.pixel(x + gx, y + gy) == self.mode.format.encode(want)
            })
        })
    }

    fn rgb(&self, x: usize, y: usize) -> u32 {
        self.pixel(x, y) // only for Xrgb8888 screens
    }

    /// True when nothing was written between the lines or after the last one.
    fn untouched_outside(&self) -> bool {
        let (pitch, used) = (self.mode.pitch as usize, self.mode.width as usize * self.mode.format.bytes());
        let end = self.mode.bytes() as usize;
        (0..self.mode.height as usize).all(|y| self.pixels[y * pitch + used..(y + 1) * pitch].iter().all(|&b| b == 0xEE))
            && self.pixels[end..].iter().all(|&b| b == 0xEE)
    }
}

fn fbcon_drawing() -> TestResult {
    use crate::display::PixelFormat::*;
    use crate::fbcon::FbCon;
    // The font has real letters: an A is not blank and differs from a B.
    let font = &crate::font::FONT;
    check!(font[b' ' as usize].iter().all(|&row| row == 0));
    check!(font[b'A' as usize].iter().any(|&row| row != 0));
    check!(font[b'A' as usize] != font[b'B' as usize]);
    for format in [Xrgb8888, Xbgr8888, Rgb888, Rgb565] {
        let mut t = TestScreen::new(64, 48, 5, format);
        let mut cells = vec![0u16; 64];
        let mut screen = FbCon::new(t.pixels.as_mut_ptr(), t.mode, &mut cells);
        check_eq!((screen.width(), screen.height()), (8, 3));
        screen.clear();
        screen.write_str("A");
        screen.set_color(Color::Yellow, Color::Blue);
        screen.write_str("é");
        screen.set_pos(2, 7);
        screen.set_color(Color::White, Color::Red);
        screen.write_char('\u{4e16}'); // not in the font: the filled box
        screen.set_cursor(8); // away from the cells we look at
        check!(t.shows(0, 0, 'A', Color::LightGray, Color::Black));
        check!(t.shows(0, 1, 'é', Color::Yellow, Color::Blue));
        check!(t.shows(0, 2, ' ', Color::LightGray, Color::Black));
        check!(t.shows(2, 7, '■', Color::White, Color::Red));
        check!(!t.shows(0, 0, 'B', Color::LightGray, Color::Black));
        check!(t.untouched_outside());
    }
    Ok(())
}

fn fbcon_screen() -> TestResult {
    use crate::display::PixelFormat::Xrgb8888;
    use crate::fbcon::{FbCon, BARS};
    let (gray, black) = (Color::LightGray, Color::Black);
    let mut t = TestScreen::new(64, 48, 0, Xrgb8888);
    let mut cells = vec![0u16; 24];
    let mut screen = FbCon::new(t.pixels.as_mut_ptr(), t.mode, &mut cells);
    screen.clear();
    // Everything is background now, except the cursor in the first cell.
    check!(t.pixels[64 * 4 * 16..t.mode.bytes() as usize].chunks(4).all(|p| p == [0, 0, 0, 0]));
    check_eq!((t.pixel(0, 13), t.pixel(7, 14), t.pixel(8, 13), t.pixel(0, 12)), (t.color(gray), t.color(gray), 0, 0));
    // A ninth character wraps to the next line, but only when it is written.
    screen.write_str("12345678");
    check_eq!(screen.pos(), (0, 8));
    screen.write_str("9");
    check_eq!(screen.pos(), (1, 1));
    check!(t.shows(0, 7, '8', gray, black) && t.shows(1, 0, '9', gray, black));
    // Tabs go to the next multiple of 4; \r returns to the start of the line.
    screen.write_str("\tx\ry");
    check!(t.shows(1, 4, 'x', gray, black) && t.shows(1, 0, 'y', gray, black));
    // The fourth line scrolls the screen up by one.
    screen.write_str("\nc");
    check_eq!((screen.scrolls(), screen.pos()), (0, (2, 1)));
    screen.write_str("\nd");
    check_eq!((screen.scrolls(), screen.pos()), (1, (2, 1)));
    check!(t.shows(0, 0, 'y', gray, black) && t.shows(0, 4, 'x', gray, black));
    check!(t.shows(0, 1, ' ', gray, black)); // the 2 of the old first line is gone
    check!(t.shows(1, 0, 'c', gray, black) && t.shows(2, 0, 'd', gray, black));
    // The line that scrolled off is kept: looking one line back shows it on
    // top, the live text moves down; new text brings the live view back.
    check_eq!(screen.history_view(), (1, 3, 4));
    screen.scroll_back(1);
    check_eq!(screen.history_view(), (0, 3, 4));
    check!(t.shows(0, 0, '1', gray, black) && t.shows(0, 7, '8', gray, black) && t.shows(1, 0, 'y', gray, black));
    screen.scroll_back(50); // not further than what is kept
    check_eq!(screen.history_view(), (0, 3, 4));
    screen.scroll_back(-1);
    check!(t.shows(0, 4, 'x', gray, black) && t.shows(2, 0, 'd', gray, black));
    screen.scroll_back(1);
    screen.put_cell(2, 1, 0x0720); // what the window shows changes: live again
    check_eq!(screen.history_view(), (1, 3, 4));
    check!(t.shows(2, 0, 'd', gray, black) && t.shows(0, 4, 'x', gray, black));
    // The cursor is an underline in the cell; moving it restores the cell.
    screen.sync_cursor();
    check!(!t.shows(2, 1, ' ', gray, black));
    check_eq!(t.pixel(8, 2 * 16 + 13), t.color(gray));
    check_eq!(t.pixel(8, 2 * 16 + 12), t.color(black));
    screen.set_cursor(0);
    check!(t.shows(2, 1, ' ', gray, black) && !t.shows(0, 0, 'y', gray, black));
    screen.set_cursor(10_000); // past the end: the last cell
    check!(t.shows(0, 0, 'y', gray, black) && !t.shows(2, 7, ' ', gray, black));
    // Positions outside the screen are pulled inside.
    screen.set_pos(99, 99);
    check_eq!(screen.pos(), (2, 8));
    screen.put_cell(3, 0, 0x0741); // below the last line: ignored
    screen.put_cell(0, 8, 0x0741);
    screen.put_cell(1, 1, 0x0741);
    check!(t.shows(1, 1, 'A', gray, black));
    // Color bars cover everything; a redraw brings the text back.
    screen.color_bars();
    for (i, bar) in BARS.iter().enumerate() {
        check_eq!(t.pixel(i * 8 + 4, 0), t.color(*bar));
        check_eq!(t.pixel(i * 8 + 4, 47), t.color(*bar));
    }
    screen.redraw();
    check!(t.shows(1, 1, 'A', gray, black) && t.shows(0, 0, 'y', gray, black) && t.shows(2, 0, 'd', gray, black));
    // Clearing uses the background color, everywhere.
    screen.set_color(Color::White, Color::Blue);
    screen.clear();
    check_eq!(screen.pos(), (0, 0));
    check!(t.shows(1, 3, ' ', Color::White, Color::Blue));
    check_eq!(t.pixel(63, 47), t.color(Color::Blue));
    check!(t.untouched_outside());
    Ok(())
}

fn fbcon_bounds() -> TestResult {
    use crate::display::{Mode, PixelFormat::*};
    use crate::fbcon::FbCon;
    let busy = |screen: &mut FbCon| {
        screen.clear();
        for i in 0..200 {
            screen.write_str("line of text that is longer than the screen is wide\t\n");
            screen.set_cursor(i * 7);
        }
        screen.put_cell(0, 0, 0x1F42);
        screen.sync_cursor();
        screen.color_bars();
        screen.redraw();
    };
    // Sizes that are not whole characters: the rest stays background.
    for (width, height, cols, rows) in [(13, 17, 1, 1), (8, 16, 1, 1), (100, 50, 12, 3), (9, 33, 1, 2)] {
        for format in [Xrgb8888, Rgb888, Rgb565] {
            let mut t = TestScreen::new(width, height, 3, format);
            let mut cells = vec![0u16; 64];
            let mut screen = FbCon::new(t.pixels.as_mut_ptr(), t.mode, &mut cells);
            check_eq!((width, screen.width(), screen.height()), (width, cols, rows));
            busy(&mut screen);
            check!(t.untouched_outside());
        }
    }
    // Too small for one character, or no cells to remember it in: nothing is drawn at all.
    for (width, height, cell_count) in [(7, 100, 64), (100, 15, 64), (1, 1, 64), (64, 48, 0), (64, 48, 7)] {
        let mut t = TestScreen::new(width, height, 0, Xrgb8888);
        let mut cells = vec![0u16; cell_count];
        let mut screen = FbCon::new(t.pixels.as_mut_ptr(), t.mode, &mut cells);
        check_eq!((width, height, screen.width(), screen.height()), (width, height, 0, 0));
        busy(&mut screen);
        check_eq!(screen.pos(), (0, 0));
        check!(t.pixels.iter().all(|&b| b == 0xEE));
    }
    // Fewer cells than the screen has room for: fewer lines, same rules.
    let mut t = TestScreen::new(64, 48, 0, Xrgb8888);
    let mut cells = vec![0u16; 17];
    let mut screen = FbCon::new(t.pixels.as_mut_ptr(), t.mode, &mut cells);
    check_eq!((screen.width(), screen.height()), (8, 2));
    busy(&mut screen);
    check!(t.untouched_outside());
    // Lines too short to hold their pixels (bad data from a card or firmware).
    let mut t = TestScreen::new(64, 48, 0, Xrgb8888);
    let bad = Mode { pitch: 64 * 4 - 1, ..t.mode };
    let mut cells = vec![0u16; 64];
    let mut screen = FbCon::new(t.pixels.as_mut_ptr(), bad, &mut cells);
    check_eq!((screen.width(), screen.height()), (0, 0));
    busy(&mut screen);
    check!(t.pixels.iter().all(|&b| b == 0xEE));
    Ok(())
}

fn gfx_canvas() -> TestResult {
    use crate::display::{Mode, PixelFormat::*};
    use crate::gfx::{Canvas, Rect};
    // Clipping, also with numbers that would overflow.
    let screen = Rect::new(0, 0, 100, 50);
    check_eq!(Rect::new(10, 10, 20, 20).clip(&screen), Rect::new(10, 10, 20, 20));
    check_eq!(Rect::new(90, 40, 20, 20).clip(&screen), Rect::new(90, 40, 10, 10));
    check_eq!(Rect::new(100, 50, 5, 5).clip(&screen), Rect::new(100, 50, 0, 0));
    check_eq!(Rect::new(500, 500, 5, 5).clip(&screen).width, 0);
    check_eq!(Rect::new(5, 5, usize::MAX, usize::MAX).clip(&screen), Rect::new(5, 5, 95, 45));
    check_eq!(Rect::new(usize::MAX, usize::MAX, usize::MAX, 9).clip(&screen).height, 0);
    check_eq!(Rect::new(0, 0, 30, 30).clip(&Rect::new(10, 20, 5, 5)), Rect::new(10, 20, 5, 5));
    for format in [Xrgb8888, Xbgr8888, Rgb888, Rgb565] {
        let mut t = TestScreen::new(40, 30, 3, format);
        let canvas = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
        check_eq!(canvas.bounds(), Rect::new(0, 0, 40, 30));
        canvas.fill_rect(canvas.bounds(), 0x102030);
        canvas.fill_rect(Rect::new(30, 20, 500, 500), 0xFF0000); // sticks out: cut off
        canvas.fill_rect(Rect::new(40, 0, 10, 10), 0x00FF00); // outside
        canvas.fill_rect(Rect::new(usize::MAX - 2, usize::MAX - 2, usize::MAX, usize::MAX), 0x00FF00);
        check_eq!(t.pixel(0, 0), format.encode(0x102030));
        check_eq!(t.pixel(29, 19), format.encode(0x102030));
        check_eq!((t.pixel(30, 20), t.pixel(39, 29)), (format.encode(0xFF0000), format.encode(0xFF0000)));
        // Characters: drawn when they fit completely, otherwise not at all.
        canvas.glyph(32, 14, b'A', 0xFFFFFF, 0, 1);
        check!(t.shows_at(32, 14, 'A', 0xFFFFFF, 0));
        canvas.glyph(33, 0, b'B', 0xFFFFFF, 0, 1); // one pixel too far right
        canvas.glyph(0, 15, b'B', 0xFFFFFF, 0, 1); // one pixel too low
        canvas.glyph(usize::MAX, usize::MAX, b'B', 0xFFFFFF, 0, 1);
        check_eq!((t.pixel(33, 0), t.pixel(0, 15)), (format.encode(0x102030), format.encode(0x102030)));
        // Text stops at its width, and at the edge of the canvas.
        canvas.text(0, 0, "abcdefgh", 0xFFFFFF, 0, 17);
        check!(t.shows_at(0, 0, 'a', 0xFFFFFF, 0) && t.shows_at(8, 0, 'b', 0xFFFFFF, 0));
        check_eq!(t.pixel(20, 5), format.encode(0x102030));
        canvas.text(16, 0, "abcdefgh", 0xFFFFFF, 0, 1000);
        check!(t.shows_at(32, 0, 'c', 0xFFFFFF, 0));
        check!(t.untouched_outside());
    }
    // A canvas whose lines cannot hold their pixels draws nothing.
    let mut t = TestScreen::new(40, 30, 0, Xrgb8888);
    let canvas = Canvas::new(t.pixels.as_mut_ptr(), Mode { pitch: 40 * 4 - 1, ..t.mode });
    check_eq!(canvas.bounds(), Rect::new(0, 0, 0, 0));
    canvas.fill_rect(Rect::new(0, 0, 40, 30), 0xFFFFFF);
    canvas.glyph(0, 0, b'A', 0xFFFFFF, 0, 1);
    check!(t.pixels.iter().all(|&b| b == 0xEE));
    Ok(())
}

fn wm_layout() -> TestResult {
    use crate::gfx::Rect;
    use crate::wm::{terminal_frame, Window};
    let content = |frame: Rect| Window { title: String::new(), frame, resizable: true, collapsed: None, scroll: None, saved: None, workspace: 1, floating: false }.content();
    // Full HD: a window in the middle with desktop all around.
    let frame = terminal_frame(1920, 1080, 1).ok_or("no window on a full HD screen")?;
    let inside = content(frame);
    check_eq!((inside.width / 8, inside.height / 16), (221, 56));
    check_eq!(frame.x, 1920 - frame.x - frame.width); // centered
    check!(frame.x >= 60 && frame.y >= 60);
    // Every screen size: the window is inside the screen, the content inside
    // the window, and the content is a whole number of characters.
    let mut with_window = 0;
    for width in (0..2600).step_by(53) {
        for height in (0..1700).step_by(47) {
            let Some(frame) = terminal_frame(width, height, 1) else { continue };
            with_window += 1;
            let inside = content(frame);
            check!(frame.x + frame.width <= width && frame.y + frame.height <= height);
            check!(inside.x > frame.x && inside.x + inside.width < frame.x + frame.width);
            check!(inside.y > frame.y && inside.y + inside.height < frame.y + frame.height);
            check_eq!((inside.width % 8, inside.height % 16), (0, 0));
            check!(inside.width / 8 >= 20 && inside.height / 16 >= 4);
        }
    }
    check!(with_window > 500);
    // Too small for a window.
    for (width, height) in [(0, 0), (1, 1), (100, 1000), (1000, 60), (150, 120)] {
        check_eq!((width, terminal_frame(width, height, 1)), (width, None));
    }
    check!(terminal_frame(320, 200, 1).is_some() && terminal_frame(640, 480, 1).is_some());
    // A window frame too small to have an inside does not underflow.
    check_eq!(content(Rect::new(5, 5, 3, 3)).width, 0);
    check_eq!(content(Rect::new(5, 5, 3, 3)).height, 0);
    Ok(())
}

fn wm_drawing() -> TestResult {
    use crate::display::PixelFormat::*;
    use crate::fbcon::FbCon;
    use crate::gfx::{Canvas, Rect};
    use crate::wm::{self, Desktop};
    let mut t = TestScreen::new(640, 480, 0, Xrgb8888);
    let canvas = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
    let frame = wm::terminal_frame(640, 480, 1).ok_or("no window at 640x480")?;
    let mut desk = Desktop::new();
    let id = desk.open("Terminal", frame);
    desk.draw(&canvas);
    let inside = desk.window(id).ok_or("the window is gone")?.content();
    check!(desk.window(id + 1).is_none());
    // Light blue in all four corners; the window in the middle.
    for (x, y) in [(0, 0), (639, 0), (0, 479), (639, 479), (frame.x - 1, 240), (320, frame.y - 1)] {
        check_eq!((x, y, t.rgb(x, y)), (x, y, wm::BACKGROUND));
    }
    check!(t.rgb(frame.x, frame.y) != wm::BACKGROUND); // the border
    check_eq!(t.rgb(frame.x + frame.width / 2, frame.y + 3), wm::TITLE_BAR);
    check!(t.shows_at(frame.x + 2 + 8, frame.y + 2 + 4, 'T', 0xFFFFFF, wm::TITLE_BAR));
    check!(t.shows_at(frame.x + 2 + 16, frame.y + 2 + 4, 'e', 0xFFFFFF, wm::TITLE_BAR));
    check_eq!(t.rgb(inside.x, inside.y), wm::CONTENT);
    check_eq!(t.rgb(inside.x + inside.width - 1, inside.y + inside.height - 1), wm::CONTENT);
    // The terminal draws inside the window and nowhere else.
    let mut cells = vec![0u16; 8000];
    let mut term = FbCon::in_area(canvas, inside, &mut cells, 1);
    check_eq!((term.width(), term.height()), (inside.width / 8, inside.height / 16));
    term.clear();
    term.write_str("A");
    term.set_color(Color::White, Color::Blue);
    for _ in 0..term.height() + 3 {
        term.write_str("\nline"); // scrolls
    }
    term.set_cursor(0);
    check!(t.shows_at(inside.x + 8, inside.y + (term.height() - 1) * 16, 'i', 0xFFFFFF, 0x0000AA));
    check!(t.shows_at(inside.x + 8, inside.y, 'i', 0xFFFFFF, 0x0000AA));
    term.clear();
    check_eq!(t.rgb(inside.x, inside.y), 0x0000AA);
    check_eq!(t.rgb(inside.x + inside.width - 1, inside.y + inside.height - 1), 0x0000AA);
    check_eq!(t.rgb(inside.x - 1, inside.y), wm::CONTENT); // the padding is not the terminal's
    check_eq!(t.rgb(frame.x + frame.width / 2, frame.y + 3), wm::TITLE_BAR);
    check_eq!((t.rgb(0, 0), t.rgb(639, 479)), (wm::BACKGROUND, wm::BACKGROUND));
    // Color bars cover the desktop too; drawing the desktop and the terminal again restores it.
    term.write_str("back");
    term.color_bars();
    check_eq!(t.rgb(0, 0), 0xFFFFFF);
    desk.draw(&canvas);
    term.redraw();
    check_eq!(t.rgb(0, 0), wm::BACKGROUND);
    check!(t.shows_at(inside.x + 8, inside.y, 'a', 0xFFFFFF, 0x0000AA)); // the cursor is on the b
    // A second window takes the focus: the first one's title bar turns gray.
    desk.open("Second", Rect::new(frame.x + 200, frame.y + 100, 200, 120));
    desk.draw(&canvas);
    check!(t.rgb(frame.x + 40, frame.y + 3) != wm::TITLE_BAR);
    check_eq!(t.rgb(frame.x + 200 + 100, frame.y + 100 + 3), wm::TITLE_BAR);
    // Windows that stick out of the screen, or are tiny, are cut off: no write outside.
    for format in [Xrgb8888, Rgb888, Rgb565] {
        let mut t = TestScreen::new(200, 100, 5, format);
        let canvas = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
        let mut desk = Desktop::new();
        for frame in [Rect::new(150, 60, 300, 300), Rect::new(190, 0, 5, 5), Rect::new(0, 95, 1, 1),
                      Rect::new(500, 500, 50, 50), Rect::new(10, 10, 0, 0), Rect::new(0, 0, 200, 100)] {
            let id = desk.open("A window with a very long title that does not fit in its title bar", frame);
            desk.draw(&canvas);
            let inside = desk.window(id).ok_or("the window is gone")?.content();
            let mut cells = vec![0u16; 400];
            let mut term = FbCon::in_area(canvas, inside, &mut cells, 1);
            term.clear();
            term.write_str("some text\nmore text");
            term.sync_cursor();
        }
        check_eq!(t.pixel(0, 0) == format.encode(wm::BACKGROUND), false); // the last window covers it
        check!(t.untouched_outside());
    }
    Ok(())
}

fn desktop_setting() -> TestResult {
    let choice = console::desktop_choice;
    // Nothing said: on.
    check!(choice("", None) && choice("test slot=a", None));
    // The saved choice; anything that is not "off" means on.
    check!(!choice("test", Some("off")) && !choice("test", Some(" off\n")));
    check!(choice("test", Some("on\n")) && choice("test", Some("")) && choice("test", Some("offline")));
    // A boot flag wins over what was saved.
    check!(choice("test desktop=on", Some("off")) && choice("desktop", Some("off")));
    check!(!choice("test desktop=off", Some("on")) && !choice("desktop=off", None));
    // Other words that only look like the flag change nothing.
    check!(!choice("nodesktop desktops=off", Some("off")) && choice("desktops=off", None));
    Ok(())
}

fn bootfb_parsing() -> TestResult {
    use crate::bootfb::{parse, Boot, INFO_LEN};
    use crate::display::{usable, Mode, PixelFormat::*};
    // A Multiboot info with a framebuffer: 1920x1080, 32 bits, at 0xE0000000.
    let info = |addr: u64, pitch: u32, width: u32, height: u32, bits: u8, kind: u8, masks: [u8; 6]| {
        let mut b = vec![0u8; INFO_LEN];
        b[0..4].copy_from_slice(&(1u32 << 12 | 0x47).to_le_bytes());
        b[88..96].copy_from_slice(&addr.to_le_bytes());
        b[96..100].copy_from_slice(&pitch.to_le_bytes());
        b[100..104].copy_from_slice(&width.to_le_bytes());
        b[104..108].copy_from_slice(&height.to_le_bytes());
        b[108] = bits;
        b[109] = kind;
        b[112..118].copy_from_slice(&masks);
        b
    };
    const BGRX: [u8; 6] = [16, 8, 8, 8, 0, 8];
    let hd = |format, pitch| Mode { width: 1920, height: 1080, pitch, format };
    let good = info(0xE000_0000, 7680, 1920, 1080, 32, 1, BGRX);
    check_eq!(parse(&good), Boot::Graphics(0xE000_0000, hd(Xrgb8888, 7680)));
    check_eq!(parse(&info(0xE000_0000, 7680, 1920, 1080, 32, 1, [0, 8, 8, 8, 16, 8])), Boot::Graphics(0xE000_0000, hd(Xbgr8888, 7680)));
    check_eq!(parse(&info(0xE000_0000, 5760, 1920, 1080, 24, 1, BGRX)), Boot::Graphics(0xE000_0000, hd(Rgb888, 5760)));
    check_eq!(parse(&info(0xE000_0000, 3840, 1920, 1080, 16, 1, [11, 5, 5, 6, 0, 5])), Boot::Graphics(0xE000_0000, hd(Rgb565, 3840)));
    check_eq!(parse(&info(0xE000_0000, 8192, 1920, 1080, 32, 1, BGRX)), Boot::Graphics(0xE000_0000, hd(Xrgb8888, 8192)));
    // No framebuffer, or the text screen.
    let mut no_flag = good.clone();
    no_flag[1] = 0;
    check_eq!(parse(&no_flag), Boot::Text);
    check_eq!(parse(&info(0xB8000, 160, 80, 25, 16, 2, [0; 6])), Boot::Text);
    check_eq!(parse(&[]), Boot::Text);
    check_eq!(parse(&[0xFF, 0xFF]), Boot::Text);
    // A graphics mode we must not draw in.
    let unusable = |b: &[u8]| matches!(parse(b), Boot::Unusable(_));
    check!(unusable(&info(0xE000_0000, 7680, 1920, 1080, 32, 0, BGRX))); // colors from a palette
    check!(unusable(&info(0xE000_0000, 7680, 1920, 1080, 32, 7, BGRX))); // no such type
    check!(unusable(&info(0xE000_0000, 7680, 1920, 1080, 32, 1, [8, 8, 16, 8, 24, 8]))); // odd color order
    check!(unusable(&info(0xE000_0000, 1920, 1920, 1080, 8, 1, BGRX)));
    check!(unusable(&info(0xE000_0000, 3840, 1920, 1080, 15, 1, [10, 5, 5, 5, 0, 5])));
    check!(unusable(&info(0xE000_0000, 7680, 1920, 1080, 0, 1, BGRX)));
    check!(unusable(&info(0xE000_0000, 7679, 1920, 1080, 32, 1, BGRX))); // lines too short
    check!(unusable(&info(0xE000_0000, 0, 1920, 1080, 32, 1, BGRX)));
    check!(unusable(&info(0xE000_0000, 7680, 0, 1080, 32, 1, BGRX)));
    check!(unusable(&info(0xE000_0000, 7680, 1920, 0, 32, 1, BGRX)));
    check!(unusable(&info(0, 7680, 1920, 1080, 32, 1, BGRX)));
    check!(unusable(&info(0x1_0000_0000, 7680, 1920, 1080, 32, 1, BGRX))); // above 4 GiB
    check!(unusable(&info(0xFFFF_0000, 7680, 1920, 1080, 32, 1, BGRX))); // runs past 4 GiB
    check!(unusable(&info(u64::MAX, u32::MAX, u32::MAX, u32::MAX, 32, 1, BGRX)));
    // Cut short at any length: never a framebuffer.
    for len in 0..INFO_LEN {
        check!(!matches!(parse(&good[..len]), Boot::Graphics(..)));
    }
    check!(unusable(&good[..INFO_LEN - 1]));
    // Nonsense: whatever comes out as usable passes the framebuffer check.
    let mut seed = 0x1234_5678u32;
    for _ in 0..2000 {
        let mut b = good.clone();
        for byte in b[88..].iter_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if seed >> 28 < 3 {
                *byte = (seed >> 16) as u8;
            }
        }
        if let Boot::Graphics(addr, mode) = parse(&b) {
            check!(usable(addr, &mode));
        }
    }
    Ok(())
}

fn display_g3() -> TestResult {
    use crate::display::{parse_font, parse_settings, PixelFormat::*};
    use crate::fbcon::FbCon;
    use crate::gfx::Canvas;
    use crate::{paging, wm};
    // Font size: what was asked for, or double above full HD.
    check_eq!((console::font_scale(0, 1080), console::font_scale(0, 1440), console::font_scale(0, 2160)), (1, 2, 2));
    check_eq!((console::font_scale(1, 2160), console::font_scale(2, 480), console::font_scale(7, 600)), (1, 2, 1));
    check_eq!((parse_font("1"), parse_font("2"), parse_font("auto")), (Some(1), Some(2), Some(0)));
    check_eq!((parse_font("3"), parse_font(""), parse_font("0")), (None, None, None));
    // The settings file: lines in any order, nonsense skipped, the last good one counts.
    check_eq!(parse_settings("mode 1280x720\nfont 2\n"), (Some((1280, 720)), Some(2)));
    check_eq!(parse_settings("font auto\n\nmode 800x600"), (Some((800, 600)), Some(0)));
    check_eq!(parse_settings(""), (None, None));
    check_eq!(parse_settings("mode 1x1\nfont 9\nmode\nfont 1 2\nhello\n\u{0}"), (None, None));
    check_eq!(parse_settings("mode 800x600\nmode 99999x1\nfont 2\nfont x"), (Some((800, 600)), Some(2)));
    // A double-size character: every font pixel is 2x2 screen pixels.
    for format in [Xrgb8888, Rgb888, Rgb565] {
        let mut t = TestScreen::new(70, 50, 3, format);
        let canvas = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
        canvas.fill_rect(canvas.bounds(), 0x102030);
        canvas.glyph(4, 2, b'A', 0xFFFFFF, 0, 2);
        let glyph = &crate::font::FONT[b'A' as usize];
        for y in 0..32 {
            for x in 0..16 {
                let want = if glyph[y / 2] & (0x80 >> (x / 2)) != 0 { 0xFFFFFF } else { 0 };
                check_eq!((x, y, t.pixel(4 + x, 2 + y)), (x, y, format.encode(want)));
            }
        }
        check_eq!((t.pixel(3, 2), t.pixel(20, 2), t.pixel(4, 34)), (format.encode(0x102030), format.encode(0x102030), format.encode(0x102030)));
        canvas.glyph(55, 0, b'B', 0xFFFFFF, 0, 2); // 16 wide: one pixel too far right
        canvas.glyph(0, 19, b'B', 0xFFFFFF, 0, 2); // 32 high: one pixel too low
        canvas.glyph(40, 10, b'B', 0xFFFFFF, 0, 99); // at most 4 times: does not fit
        check_eq!((t.pixel(60, 5), t.pixel(5, 40), t.pixel(45, 15)), (format.encode(0x102030), format.encode(0x102030), format.encode(0x102030)));
        check!(t.untouched_outside());
    }
    // A console with the double font: half the characters, same rules.
    let mut t = TestScreen::new(70, 70, 1, Xrgb8888);
    let canvas = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
    let mut cells = vec![0u16; 64];
    let mut screen = FbCon::in_area(canvas, canvas.bounds(), &mut cells, 2);
    check_eq!((screen.width(), screen.height(), screen.scale()), (4, 2, 2));
    screen.clear();
    screen.write_str("ab\ncd\nef");
    check_eq!((screen.scrolls(), screen.pos()), (1, (1, 2)));
    screen.sync_cursor();
    check_eq!(t.rgb(16, 0), t.rgb(17, 1)); // 2x2 blocks
    check_eq!((t.rgb(2 * 16, 32 + 26), t.rgb(2 * 16 + 15, 32 + 29), t.rgb(2 * 16, 32 + 25)), (0xAAAAAA, 0xAAAAAA, 0)); // the cursor, doubled
    for _ in 0..50 {
        screen.write_str("long line that wraps and scrolls\t\n");
    }
    screen.redraw();
    check!(t.untouched_outside());
    let mut cells = vec![0u16; 64];
    check_eq!(FbCon::in_area(canvas, canvas.bounds(), &mut cells, 0).scale(), 1);
    // The terminal window with the double font holds whole double characters.
    let frame = wm::terminal_frame(2560, 1440, 2).ok_or("no window at 2560x1440")?;
    let inside = wm::Window { title: String::new(), frame, resizable: true, collapsed: None, scroll: None, saved: None, workspace: 1, floating: false }.content();
    check_eq!((inside.width % 16, inside.height % 32), (0, 0));
    check!(inside.width / 16 >= 100 && frame.x + frame.width < 2560);
    check!(wm::terminal_frame(400, 300, 2).is_some() && wm::terminal_frame(320, 200, 2).is_none());
    // Write-combining: which 2 MiB pages, and which bits.
    check_eq!(paging::pages_2m(0xFD00_0000, 1920 * 1080 * 4), Some((0xFD00_0000 / 0x20_0000, 4)));
    check_eq!(paging::pages_2m(0x20_0000, 1), Some((1, 1)));
    check_eq!(paging::pages_2m(0x3F_FFFF, 2), Some((1, 2)));
    check_eq!(paging::pages_2m(0xFFE0_0000, 0x20_0000), Some((2047, 1)));
    check_eq!(paging::pages_2m(0xFFE0_0000, 0x20_0001), None); // past 4 GiB
    check_eq!(paging::pages_2m(0x1_0000_0000, 4096), None);
    check_eq!(paging::pages_2m(0x1000, 0), None);
    check_eq!(paging::pages_2m(u64::MAX, 2), None);
    check_eq!(paging::pat_with_wc(0x0007_0406_0007_0406), 0x0007_0406_0007_0106);
    check_eq!(paging::entry_with_wc(0xFD00_0083), 0xFD00_008B); // a present 2 MiB page gets PWT
    check_eq!(paging::entry_with_wc(0xFD00_109B), 0xFD00_008B); // other caching bits go
    check_eq!(paging::entry_with_wc(0xFD00_0082), 0xFD00_0082); // not present: untouched
    check_eq!(paging::entry_with_wc(0x0010_0003), 0x0010_0003); // points to a page table: untouched
    Ok(())
}

fn tab_completion() -> TestResult {
    use crate::editor::completion;
    let s = |v: &[&str]| v.iter().map(|x| alloc::string::String::from(*x)).collect::<Vec<_>>();
    // One choice: the rest of it and a space; a folder: no space after its '/'.
    check_eq!(completion("tim", &s(&["timer", "times"])), Some(alloc::string::String::from("e")));
    check_eq!(completion("time", &s(&["timer"])), Some(alloc::string::String::from("r ")));
    check_eq!(completion("/da", &s(&["/data/"])), Some(alloc::string::String::from("ta/")));
    check_eq!(completion("ho", &s(&["honey.avi", "honey.jpg", "honeycomb.png"])), Some(alloc::string::String::from("ney")));
    check_eq!(completion("honey", &s(&["honey.avi", "honey.jpg"])), Some(alloc::string::String::from(".")));
    check_eq!(completion("honey.", &s(&["honey.avi", "honey.jpg"])), None); // they part here
    check_eq!(completion("x", &s(&["timer"])), None);
    check_eq!(completion("", &s(&[])), None);
    // Up with something typed: only history lines that start with it.
    use crate::editor::history_step;
    let h = s(&["ls /data", "cat a.txt", "ls /system", "echo hi"]);
    check_eq!(history_step(&h, 4, "", true), Some(3));
    check_eq!(history_step(&h, 4, "ls", true), Some(2));
    check_eq!(history_step(&h, 2, "ls", true), Some(0));
    check_eq!(history_step(&h, 0, "ls", true), None);
    check_eq!(history_step(&h, 0, "ls", false), Some(2));
    check_eq!(history_step(&h, 2, "ls", false), None);
    Ok(())
}

/// The interpreter as the kernel has it (no hardware floating point): the
/// apps that come with the OS give what they should, a damaged one a message.
fn apps_sandbox() -> TestResult {
    use crate::apps;
    use beenet::wasm::{Host, Instance, Limits, Module, Trap};
    struct Collect(String, &'static str);
    impl Host for Collect {
        fn call(&mut self, _: &str, name: &str, args: &[u64], memory: &mut [u8]) -> Result<Option<u64>, Trap> {
            let arg = |i: usize| args.get(i).copied().unwrap_or(0) as u32 as usize;
            let (at, len) = (arg(0), arg(1));
            match name {
                "print" => self.0.push_str(&String::from_utf8_lossy(memory.get(at..at + len).ok_or(Trap::OutOfBounds)?)),
                "args" => {
                    memory.get_mut(at..at + self.1.len()).ok_or(Trap::OutOfBounds)?.copy_from_slice(self.1.as_bytes());
                    return Ok(Some(self.1.len() as u64));
                }
                "exit" => return Err(Trap::Exit(arg(0) as i32)),
                _ => return Ok(Some(0)),
            }
            Ok(None)
        }
    }
    let run = |name: &str, args: &'static str| -> Result<String, Trap> {
        let module = Module::parse(apps::built_in(name).ok_or(Trap::BadCall)?)?;
        let mut instance = Instance::new(&module, Limits::default())?;
        let mut host = Collect(String::new(), args);
        instance.invoke(module.export("main").ok_or(Trap::BadCall)?, &[], &mut host)?;
        Ok(host.0)
    };
    check_eq!(run("hello", "Maja"), Ok(String::from("Hello, Maja! I am an app in the sandbox.\n")));
    check_eq!(run("primes", "20"), Ok(String::from("2 3 5 7 11 13 17 19\n8 prime numbers up to 20 (0 ms)\n")));
    check_eq!(run("primes", "x").err(), Some(Trap::Exit(2)));
    // Floating point, bit for bit what a processor with an FPU draws.
    let picture = run("mandel", "40");
    check_eq!(picture.as_ref().map(|p| p.lines().nth(3)), Ok(Some("....:-------==+++**%-@@@@@@@@@@ *+----::")));
    check_eq!(beenet::wasm::sqrt(2.0), core::f64::consts::SQRT_2);
    check!(apps::built_in("format").is_none());
    for (name, _, file) in apps::BUILT_IN {
        check!(apps::valid_name(name) && apps::is_app(file) && file.len() < apps::MAX_FILE);
        // Half a program is refused, not run.
        check!(Module::parse(&file[..file.len() / 2]).is_err());
    }
    // What may be installed: a whole program with a `main`, asking only
    // for what the OS offers.
    let hello = apps::built_in("hello").unwrap_or(&[]);
    check_eq!(apps::check("hello", hello), Ok(()));
    check!(apps::check("half", &hello[..hello.len() / 2]).is_err());
    check_eq!(apps::check("empty", b"\0asm\x01\0\0\0"), Err(String::from("empty: not an app (it has no 'main' without arguments)")));
    let greedy = b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0\x02\x0a\x01\x03bee\x02rm\0\0\x03\x02\x01\0\x07\x08\x01\x04main\0\x01\x0a\x04\x01\x02\0\x0b";
    check_eq!(apps::check("greedy", greedy), Err(String::from("greedy: it asks for 'bee.rm', which this OS does not offer")));
    // An app's files have plain names: nothing that leaves its folder.
    check!(apps::valid_file_name("list.txt") && apps::valid_file_name("a-b_c.1"));
    for name in ["", ".", "..", ".hidden", "a/b", "../x", "a\\b", "a b", "x\0"] {
        check!(!apps::valid_file_name(name));
    }
    // Run from a file (not as a command) an app has no folder: `todo`
    // cannot save, and so cannot read or change the real todo's list.
    let todo = apps::built_in("todo").unwrap_or(&[]);
    crate::console::capture_start();
    let result = apps::run("todo", todo, "add spy", None, false);
    let (said, _) = crate::console::capture_end();
    check_eq!(said, "todo: the list could not be saved\n");
    check_eq!(result, Err(String::from("todo: ended with code 1")));
    // Which apps get a window, and the keys they are told about.
    check!(apps::wants_window(apps::built_in("life").unwrap_or(&[])) && !apps::wants_window(todo) && !apps::wants_window(b"junk"));
    use crate::input::Key;
    check_eq!(apps::key_code(Key::Char('q')), 'q' as u32);
    check_eq!((apps::key_code(Key::Enter), apps::key_code(Key::Escape), apps::key_code(Key::Ctrl('q'))), (10, 27, 17));
    check_eq!((apps::key_code(Key::Left), apps::key_code(Key::Resized), apps::key_code(Key::Click(1, 2))), (0x11_0001, 0, 0));
    check!(!apps::valid_name("../x") && !apps::valid_name("") && !apps::valid_name("a.b") && !apps::is_app(b"#!/bin/sh"));
    Ok(())
}

fn human_sizes() -> TestResult {
    use crate::shell::human_size;
    check_eq!(human_size(0), "0 B");
    check_eq!(human_size(1023), "1023 B");
    check_eq!(human_size(1536), "1.5 KiB");
    check_eq!(human_size(3 * 1024 * 1024 + 300 * 1024), "3.3 MiB");
    check_eq!(human_size(5 << 40), "5.0 TiB");
    check_eq!(human_size(u64::MAX), "16777216.0 TiB");
    Ok(())
}

fn ui_widgets() -> TestResult {
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{self, Event, Form, Kind, LIGHT};
    check_eq!(ui::mix(0x102030, 0xFFFFFF, 0), 0x102030);
    check_eq!(ui::mix(0x102030, 0xFFFFFF, 255), 0xFFFFFF);
    check_eq!(ui::mix(0x000000, 0xFF8000, 128), 0x804000);
    // A rounded corner: nothing of its very corner, all of its inside.
    check_eq!((ui::corner_cover(6, 0, 0), ui::corner_cover(6, 5, 5)), (0, 16));
    check!((1..16).contains(&ui::corner_cover(6, 1, 2)));
    check_eq!(ui::corner_cover(6, 1, 2), ui::corner_cover(6, 2, 1));

    let mut form = Form::new(LIGHT);
    let button = form.add(Rect::new(10, 10, 100, 30), "OK", Kind::Button { primary: false });
    // 116 wide: the knob's middle has 100 pixels to go, one for each value.
    let slider = form.add(Rect::new(10, 60, 116, 20), "", Kind::Slider { value: 0, max: 100 });
    let check = form.add(Rect::new(10, 100, 100, 20), "Sure", Kind::Checkbox { on: false });
    let label = form.add(Rect::new(10, 130, 100, 20), "Text", Kind::Label);
    check!(form.take_dirty() && !form.take_dirty());
    // Down and up on a button: a click. Moving alone: none, but it lights up.
    check_eq!(form.pointer(20, 20, false), None);
    check!(form.take_dirty());
    check_eq!(form.pointer(21, 20, false), None);
    check!(!form.take_dirty());
    check_eq!(form.pointer(20, 20, true), None);
    check_eq!(form.pointer(20, 20, false), Some(Event::Clicked(button)));
    // Let go somewhere else, or pressed somewhere else: no click.
    check_eq!(form.pointer(20, 20, true), None);
    check_eq!(form.pointer(180, 20, false), None);
    check_eq!(form.pointer(180, 20, true), None);
    check_eq!(form.pointer(20, 20, false), None);
    // A label takes no clicks.
    form.pointer(20, 140, true);
    check_eq!(form.pointer(20, 140, false), None);
    check_eq!(form.widget(label).map(|w| w.text.as_str()), Some("Text"));
    // A slider follows the pointer while the button is down, also beyond its ends.
    check_eq!(form.pointer(43, 70, true), Some(Event::Changed(slider, 25)));
    check_eq!(form.pointer(43, 71, true), None);
    check_eq!(form.pointer(190, 139, true), Some(Event::Changed(slider, 100)));
    check_eq!(form.pointer(0, 20, true), Some(Event::Changed(slider, 0)));
    check_eq!(form.pointer(20, 20, false), None); // over the button, but it was the slider's
    check_eq!((form.value(slider), form.focus()), (0, Some(slider)));
    // The keys: arrows on the slider, Tab to the next, Space presses.
    check_eq!(form.key(Key::Right), Some(Event::Changed(slider, 5)));
    check_eq!(form.key(Key::End), Some(Event::Changed(slider, 100)));
    check_eq!(form.key(Key::Right), None);
    check_eq!(form.key(Key::Left), Some(Event::Changed(slider, 95)));
    check_eq!(form.key(Key::Tab), None);
    check_eq!(form.focus(), Some(check));
    check_eq!(form.key(Key::Char(' ')), Some(Event::Toggled(check, true)));
    check_eq!(form.value(check), 1);
    form.key(Key::Tab); // the label is passed by: back to the first
    check_eq!(form.focus(), Some(button));
    check_eq!(form.key(Key::Enter), Some(Event::Clicked(button)));
    // Switched off: no clicks, no keys.
    form.set_enabled(button, false);
    check_eq!(form.focus(), None);
    form.pointer(20, 20, true);
    check_eq!(form.pointer(20, 20, false), None);
    form.key(Key::Tab);
    check_eq!(form.focus(), Some(slider));
    form.set_value(slider, 500);
    check_eq!(form.value(slider), 100);

    // What is drawn: the background, the slider's track filled up to its
    // knob at the right end, the box filled because it is on.
    let surface = Surface::new(200, 160, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.pointer(199, 159, false);
    form.draw(&canvas);
    check_eq!(canvas.pixel(199, 0), LIGHT.surface);
    check_eq!(canvas.pixel(60, 70), LIGHT.accent);
    check_eq!((canvas.pixel(112, 70), canvas.pixel(118, 70)), (LIGHT.accent, LIGHT.control));
    check_eq!(canvas.pixel(19, 103), LIGHT.accent);
    form.set_value(slider, 0);
    form.set_value(check, 0);
    form.draw(&canvas);
    check_eq!((canvas.pixel(60, 70), canvas.pixel(18, 70)), (LIGHT.border, LIGHT.control));
    check_eq!((canvas.pixel(19, 103), canvas.pixel(19, 101)), (LIGHT.control, LIGHT.border));
    // A form larger than its window: what falls outside is not drawn.
    let small = Surface::new(40, 20, PixelFormat::Rgb565).ok_or("no memory for a picture")?;
    form.draw(&small.canvas());
    Ok(())
}

fn ui_field_list() -> TestResult {
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT, MAX_FIELD};
    let mut form = Form::new(LIGHT);
    // Room for 10 characters: 8 pixels at each side, 80 for the text.
    let field = form.add(Rect::new(10, 10, 96, 32), "", Kind::Field { cursor: 0 });
    // Three rows of 24 pixels, and 3 around them.
    let list = form.add_list(Rect::new(10, 60, 120, 78), &["one", "two", "three", "four", "five", "six", "seven", "eight"]);
    let text = |form: &Form, id: usize| form.widget(id).map(|w| w.text.clone()).unwrap_or_default();
    let cursor = |form: &Form| match form.widget(field).map(|w| w.kind) {
        Some(Kind::Field { cursor }) => cursor,
        _ => usize::MAX,
    };
    // Keys go nowhere until the field has the focus.
    check_eq!(form.key(Key::Char('x')), None);
    check!(!form.typing());
    form.pointer(20, 20, true);
    form.pointer(20, 20, false);
    check!(form.typing());
    for c in "helo".chars() {
        check_eq!(form.key(Key::Char(c)), Some(Event::Edited(field)));
    }
    check_eq!(form.key(Key::Left), None);
    check_eq!(form.key(Key::Char('l')), Some(Event::Edited(field)));
    check_eq!((text(&form, field), cursor(&form)), (String::from("hello"), 4));
    // Space is typed, not a press; Backspace and Delete take away around the cursor.
    form.key(Key::End);
    check_eq!(form.key(Key::Char(' ')), Some(Event::Edited(field)));
    check_eq!(form.key(Key::Backspace), Some(Event::Edited(field)));
    check_eq!(form.key(Key::Delete), None); // nothing after the end
    form.key(Key::Home);
    check_eq!(form.key(Key::Backspace), None); // nothing before the start
    check_eq!(form.key(Key::Delete), Some(Event::Edited(field)));
    check_eq!(text(&form, field), "ello");
    // A click puts the cursor in the nearest gap: "el|lo" is 16 pixels in.
    form.pointer(10 + 8 + 17, 20, true);
    form.pointer(10 + 8 + 17, 20, false);
    check_eq!(cursor(&form), 2);
    form.pointer(100, 20, true); // beyond the text: at its end
    form.pointer(100, 20, false);
    check_eq!(cursor(&form), 4);
    check_eq!(form.key(Key::Enter), Some(Event::Submitted(field)));
    // No more than it holds; a control character is not text.
    form.set_text(field, &"x".repeat(MAX_FIELD));
    check_eq!(cursor(&form), MAX_FIELD);
    check_eq!(form.key(Key::Char('y')), None);
    check_eq!(form.key(Key::Char('\u{7}')), None);
    form.set_text(field, "ab");
    check_eq!(cursor(&form), 2);

    // The list: a click chooses the row under it; the same row again is no news.
    let view = |form: &Form| match form.widget(list).map(|w| w.kind) {
        Some(Kind::List { chosen, top }) => (chosen, top),
        _ => (usize::MAX, 0),
    };
    check_eq!(form.pointer(30, 63 + 24 + 5, true), Some(Event::Chosen(list, 1)));
    check_eq!(form.pointer(30, 63 + 24 + 5, false), None);
    form.pointer(30, 63 + 24 + 5, true);
    check_eq!(form.pointer(30, 63 + 24 + 5, false), None);
    check!(!form.typing());
    // The arrows go on, and what is chosen stays in view.
    check_eq!(form.key(Key::Down), Some(Event::Chosen(list, 2)));
    check_eq!(form.key(Key::Down), Some(Event::Chosen(list, 3)));
    check_eq!(view(&form), (3, 1));
    check_eq!(form.key(Key::End), Some(Event::Chosen(list, 7)));
    check_eq!(view(&form), (7, 5));
    check_eq!(form.key(Key::Down), None);
    check_eq!(form.key(Key::PageUp), Some(Event::Chosen(list, 4)));
    check_eq!(form.key(Key::Home), Some(Event::Chosen(list, 0)));
    check_eq!(view(&form), (0, 0));
    check_eq!(form.key(Key::Enter), Some(Event::Clicked(list)));
    // The bar at the right, dragged to the bottom: the last lines, the same one chosen.
    check_eq!(form.pointer(125, 70, true), None);
    check_eq!(form.pointer(125, 136, true), None);
    check_eq!(view(&form), (0, 5));
    check_eq!(form.pointer(30, 70, false), None);
    // Now the first row is line 5.
    check_eq!(form.pointer(30, 70, true), Some(Event::Chosen(list, 5)));
    form.pointer(30, 70, false);
    // Fewer lines than rows: a click below them chooses nothing; no lines: no trouble.
    form.set_items(list, vec![String::from("only")]);
    check_eq!(form.pointer(30, 63 + 30, true), None);
    form.pointer(30, 63 + 30, false);
    form.set_items(list, Vec::new());
    form.pointer(30, 70, true);
    form.pointer(30, 70, false);
    check_eq!(form.key(Key::Down), None);
    form.set_value(list, 3);
    check_eq!(form.value(list), 0);

    // Drawn: the chosen row in the accent color, a focused field's border too.
    form.set_items(list, vec![String::from("a"), String::from("b")]);
    form.set_value(list, 1);
    form.pointer(20, 20, true);
    form.pointer(20, 20, false);
    form.key(Key::End); // (the click put the cursor at the start)
    form.pointer(199, 0, false);
    let surface = Surface::new(200, 150, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    check_eq!((canvas.pixel(100, 63 + 36), canvas.pixel(100, 63 + 12)), (LIGHT.accent, LIGHT.control));
    check_eq!((canvas.pixel(50, 10), canvas.pixel(100, 60)), (LIGHT.accent, LIGHT.border));
    // The cursor after "ab": 16 pixels into the text.
    check_eq!((canvas.pixel(10 + 8 + 16, 26), canvas.pixel(10 + 8 + 20, 26)), (LIGHT.accent, LIGHT.control));
    Ok(())
}

fn ui_tabs_symbols() -> TestResult {
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::symbols::{self, Symbol};
    use crate::ui::{Event, Form, Kind, LIGHT};
    // Every symbol has pixels, none two the same, and nothing outside its square.
    for (i, (symbol, name)) in symbols::ALL.iter().enumerate() {
        let pixels = |s: Symbol| (0..256).filter(|at| s.pixel(at % 16, at / 16)).count();
        check!(pixels(*symbol) >= 20 && !name.is_empty());
        check!(!symbol.pixel(16, 0) && !symbol.pixel(0, 16));
        for (other, _) in &symbols::ALL[..i] {
            check!((0..256).any(|at| symbol.pixel(at % 16, at / 16) != other.pixel(at % 16, at / 16)));
        }
    }
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    // Drawn twice as large, every pixel of the symbol is 2 x 2; the rest is left alone.
    canvas.fill_rect(canvas.bounds(), 0x101010);
    symbols::draw(&canvas, 10, 10, Symbol::Plus, 0xABCDEF, 2);
    check!(Symbol::Plus.pixel(7, 2) && !Symbol::Plus.pixel(6, 2));
    check_eq!((canvas.pixel(10 + 14, 10 + 4), canvas.pixel(10 + 15, 10 + 5), canvas.pixel(10 + 13, 10 + 4)), (0xABCDEF, 0xABCDEF, 0x101010));
    symbols::draw(&canvas, 195, 115, Symbol::Info, 0xFFFFFF, 4); // over the edge: no harm

    let mut form = Form::new(LIGHT);
    // "One" is 48 pixels wide (3 letters and 12 at each side), "Second" 72.
    let tabs = form.add_tabs(Rect::new(10, 10, 180, 30), &["One", "Second", "3"]);
    let first = form.add(Rect::new(10, 50, 100, 30), "Go", Kind::Button { primary: false });
    let second = form.add(Rect::new(10, 50, 100, 30), "Other", Kind::Button { primary: false });
    form.set_visible(second, false);
    // Two buttons at the same place: only the one that shows is clicked.
    form.pointer(20, 60, true);
    check_eq!(form.pointer(20, 60, false), Some(Event::Clicked(first)));
    check_eq!(form.pointer(70, 20, true), Some(Event::Chosen(tabs, 1)));
    check_eq!(form.pointer(70, 20, false), None);
    form.pointer(70, 20, true);
    check_eq!(form.pointer(70, 20, false), None); // it was chosen already
    form.set_visible(first, false);
    form.set_visible(second, true);
    form.pointer(20, 60, true);
    check_eq!(form.pointer(20, 60, false), Some(Event::Clicked(second)));
    // Hidden while it had the keys: they go nowhere, and Tab passes it by.
    check_eq!(form.focus(), Some(second));
    form.set_visible(second, false);
    check_eq!((form.focus(), form.key(Key::Enter)), (None, None));
    form.key(Key::Tab);
    check_eq!(form.focus(), Some(tabs));
    check_eq!(form.key(Key::Right), Some(Event::Chosen(tabs, 2)));
    check_eq!(form.key(Key::Right), None);
    check_eq!(form.key(Key::Left), Some(Event::Chosen(tabs, 1)));
    form.pointer(185, 20, true); // right of the last tab: nothing
    check_eq!((form.pointer(185, 20, false), form.value(tabs)), (None, 1));
    form.set_value(tabs, 9);
    check_eq!(form.value(tabs), 2);

    // Drawn: the line under the chosen tab; a hidden button leaves the
    // background; a button with only a symbol has it in its middle.
    let star = form.add(Rect::new(120, 50, 40, 32), "", Kind::Button { primary: false });
    form.set_icon(star, Some(Symbol::Minus));
    form.set_value(tabs, 0);
    form.pointer(199, 119, false);
    form.draw(&canvas);
    check_eq!((canvas.pixel(30, 38), canvas.pixel(90, 38), canvas.pixel(90, 39)), (LIGHT.accent, LIGHT.surface, LIGHT.border));
    check_eq!(canvas.pixel(60, 65), LIGHT.surface);
    // The minus is rows 7 and 8, columns 2 to 13, of a symbol at 132,58.
    check_eq!((canvas.pixel(132 + 2, 58 + 7), canvas.pixel(132 + 13, 58 + 8), canvas.pixel(132 + 7, 58 + 6)), (LIGHT.text, LIGHT.text, LIGHT.control));
    let big = form.add_icon(Rect::new(10, 84, 40, 34), Symbol::Minus);
    form.draw(&canvas);
    // Twice as large in a place of 40 x 34: at 14,85, so its bar starts at 18,99.
    check_eq!((canvas.pixel(18, 99), canvas.pixel(17, 99)), (LIGHT.text, LIGHT.surface));
    form.pointer(20, 100, true);
    check_eq!((form.pointer(20, 100, false), form.widget(big).map(|w| w.kind)), (None, Some(Kind::Icon)));
    Ok(())
}

fn ui_popups() -> TestResult {
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{mix, Event, Form, Kind, LIGHT};
    let surface = Surface::new(400, 200, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    let select = form.add_select(Rect::new(10, 10, 120, 32), &["Red", "Green", "Blue"]);
    // Under the select, where its menu opens (44..122: three rows from 47).
    let under = form.add(Rect::new(10, 50, 120, 30), "Under", Kind::Button { primary: false });
    let click = |form: &mut Form, x: usize, y: usize| {
        form.pointer(x, y, true);
        form.pointer(x, y, false)
    };
    check!(!form.popup());
    check_eq!(click(&mut form, 20, 20), None);
    check!(form.popup());
    // The second row: chosen, and the button under it is not clicked.
    check_eq!(form.pointer(20, 47 + 30, true), Some(Event::Chosen(select, 1)));
    check_eq!(form.pointer(20, 47 + 30, false), None);
    check!(!form.popup());
    check_eq!(form.value(select), 1);
    // Open, and a press beside the menu: closed, nothing chosen, nothing clicked.
    click(&mut form, 20, 20);
    check_eq!(click(&mut form, 300, 60), None);
    check_eq!((form.popup(), form.value(select)), (false, 1));
    click(&mut form, 20, 20);
    check_eq!(form.pointer(20, 47 + 30, true), None); // the row it had already
    form.pointer(20, 47 + 30, false);
    check_eq!(click(&mut form, 20, 60), Some(Event::Clicked(under))); // closed: the button again
    // The keys: Down and Up choose, Space opens, Esc closes, Tab closes and goes on.
    click(&mut form, 20, 20);
    click(&mut form, 20, 20); // a press on the select itself closes its menu
    check_eq!((form.popup(), form.focus()), (false, Some(select)));
    check_eq!(form.key(Key::Down), Some(Event::Chosen(select, 2)));
    check_eq!(form.key(Key::Down), None);
    check_eq!(form.key(Key::Up), Some(Event::Chosen(select, 1)));
    check_eq!((form.key(Key::Char(' ')), form.popup()), (None, true));
    check_eq!((form.key(Key::Escape), form.popup(), form.focus()), (None, false, Some(select)));
    form.key(Key::Enter);
    check_eq!((form.key(Key::Tab), form.popup(), form.focus()), (None, false, Some(under)));
    // Drawn open: the menu covers the button under the select; a tick at the chosen row.
    form.draw(&canvas);
    check_eq!(canvas.pixel(100, 65), LIGHT.control);
    click(&mut form, 20, 20);
    form.pointer(399, 199, false);
    form.draw(&canvas);
    check_eq!((canvas.pixel(60, 46), canvas.pixel(100, 65)), (LIGHT.control, LIGHT.control));
    check!((0..16).any(|x| canvas.pixel(107 + x, 47 + 24 + 12) == LIGHT.accent)); // the tick
    check!((0..16).all(|x| canvas.pixel(107 + x, 47 + 12) != LIGHT.accent));
    form.set_visible(select, false); // hidden while open: its menu goes too
    check!(!form.popup());
    form.set_visible(select, true);

    // A question: on a picture of 400 x 200 its panel is 380 x 152 at 10,24,
    // "Delete" (80 wide) at 294..374, 128..160 and "Keep" (64) at 222..286.
    form.ask("Delete it?", "It is gone for good.\nReally.", &["Keep", "Delete"]);
    check!(form.popup());
    form.draw(&canvas);
    check_eq!(canvas.pixel(2, 2), mix(LIGHT.surface, 0, 110)); // the form is dimmed
    check_eq!((canvas.pixel(200, 30), canvas.pixel(300, 134), canvas.pixel(230, 134)), (LIGHT.surface, LIGHT.accent, LIGHT.control));
    // Nothing behind it takes a click or a key.
    check_eq!(click(&mut form, 20, 60), None);
    check_eq!(form.value(select), 1);
    check_eq!(form.key(Key::Down), None);
    // Pressed on a button and let go beside it: no answer. On it: the answer.
    form.pointer(300, 140, true);
    check_eq!(form.pointer(200, 60, false), None);
    check!(form.popup());
    check_eq!(click(&mut form, 230, 140), Some(Event::Answered(0)));
    check!(!form.popup());
    check_eq!(click(&mut form, 20, 60), Some(Event::Clicked(under)));
    // Enter is the last button, Left or Tab goes to the other, Esc is the first.
    let buttons = ["Keep", "Delete"];
    form.ask("Delete it?", "", &buttons);
    check_eq!(form.key(Key::Enter), Some(Event::Answered(1)));
    form.ask("Delete it?", "", &buttons);
    form.key(Key::Left);
    check_eq!(form.key(Key::Char(' ')), Some(Event::Answered(0)));
    form.ask("Delete it?", "", &buttons);
    form.key(Key::Tab);
    form.key(Key::Tab);
    check_eq!(form.key(Key::Enter), Some(Event::Answered(1)));
    form.ask("Delete it?", "", &buttons);
    check_eq!(form.key(Key::Escape), Some(Event::Answered(0)));
    // No buttons: no question (it could never be answered). A tiny picture: no trouble.
    form.ask("Stuck?", "", &[]);
    check!(!form.popup());
    form.ask("A question with a very long title that does not fit", "and a long line of text below it, too", &["A long button", "Another long button"]);
    let tiny = Surface::new(30, 20, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    form.draw(&tiny.canvas());
    click(&mut form, 5, 5);
    check_eq!(form.key(Key::Escape), Some(Event::Answered(0)));
    Ok(())
}

fn ui_for_apps() -> TestResult {
    use crate::appui::{AppUi, MAX_ITEMS, MAX_WIDGETS};
    use crate::apps;
    use crate::ui::{Event, Kind};
    let mut ui = AppUi::new();
    let at = [10, 10, 100, 30];
    let button = ui.add(3, at, "Go", 0, 0).ok_or("no button")?;
    let slider = ui.add(6, [10, 50, 116, 20], "", 500, 100).ok_or("no slider")?;
    let list = ui.add(9, [10, 80, 200, 78], "one\ntwo\nthree", 0, 0).ok_or("no list")?;
    let field = ui.add(8, [10, 170, 200, 32], "typed", 0, 0).ok_or("no field")?;
    check_eq!((button, slider, list, field), (0, 1, 2, 3));
    check_eq!(ui.form.widget(button).map(|w| w.kind), Some(Kind::Button { primary: true }));
    check_eq!(ui.form.value(slider), 100); // no more than its most
    check_eq!((ui.text(list), ui.text(field), ui.text(99)), (String::from("one"), String::from("typed"), String::new()));
    // No such kind, no such symbol, a place beyond any window: refused.
    check_eq!(ui.add(38, at, "", 0, 0), None);
    check_eq!(ui.add(12, at, "", 99, 0), None);
    check_eq!(ui.add(0, [5000, 0, 10, 10], "", 0, 0), None);
    check_eq!(ui.add(0, [0, 0, 10, u32::MAX as u64], "", 0, 0), None);
    let icon = ui.add(12, at, "", 13, 0).ok_or("no symbol")?;
    // Setting: a value, the chosen line, a symbol; what is not there is refused.
    check!(ui.set(slider, 0, 40) && ui.set(list, 0, 2));
    check_eq!((ui.form.value(slider), ui.text(list)), (40, String::from("three")));
    check!(ui.set(button, 3, 3) && ui.set(button, 3, 0) && !ui.set(button, 3, 99));
    check!(!ui.set(99, 0, 1) && !ui.set(button, 11, 1) && !ui.set_text(99, "x"));
    check!(ui.set(button, 2, 0));
    check_eq!(ui.form.widget(button).map(|w| w.visible), Some(false));
    // Dark, as the app asks, in the accent color of the system's look
    // (the plain dark theme unless the control panel chose another).
    check!(ui.set(0, 4, 1));
    let accent = crate::settings::look().1;
    check_eq!(ui.form.theme, crate::settings::theme_of((true, accent)));
    check!(crate::ui::is_dark(&ui.form.theme) && (accent != 0 || ui.form.theme == crate::ui::DARK));
    // Other lines for a list; a control character is no text; long texts are cut.
    check!(ui.set_text(list, "a\nb") && ui.set_text(field, "be\u{7}ep"));
    check_eq!((ui.text(list), ui.text(field)), (String::from("a"), String::from("beep")));
    let many = "line\n".repeat(MAX_ITEMS + 50);
    ui.set_text(list, &many);
    check_eq!(ui.form.widget(list).map(|w| w.items.len()), Some(MAX_ITEMS));
    ui.set_text(field, &"x".repeat(5000));
    check_eq!(ui.text(field).len(), 256);
    // Events as numbers: kind, widget, value.
    check_eq!(AppUi::code(Event::Clicked(3)), 1 << 48 | 3 << 32);
    check_eq!(AppUi::code(Event::Changed(1, 40)), 3 << 48 | 1 << 32 | 40);
    check_eq!(AppUi::code(Event::Chosen(2, 7)), 6 << 48 | 2 << 32 | 7);
    check_eq!((AppUi::code(Event::Answered(1)), AppUi::key_code(27)), (7 << 48 | 1, 8 << 48 | 27));
    // A question takes four buttons at most; none: no question.
    ui.ask("Sure?", "Really?", "");
    check!(!ui.form.popup());
    ui.ask("Sure?", "Really?", "a\nb\nc\nd\ne\nf");
    check_eq!(ui.form.key(Key::Enter), Some(Event::Answered(3)));
    // No more widgets than the limit.
    let mut last = icon;
    while let Some(id) = ui.add(0, at, "x", 0, 0) {
        last = id;
    }
    check_eq!(last, MAX_WIDGETS - 1);
    // The app that comes with the OS asks only for what is offered, and gets a window.
    let tasks = apps::built_in("tasks").ok_or("no tasks app")?;
    check_eq!(apps::check("tasks", tasks), Ok(()));
    check!(apps::wants_window(tasks) && !apps::wants_window(apps::built_in("hello").unwrap_or(&[])));
    Ok(())
}

fn ui_anchors() -> TestResult {
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Anchor, Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    let button = |form: &mut Form, x: usize, y: usize| form.add(Rect::new(x, y, 40, 20), "b", Kind::Button { primary: false });
    let stays = button(&mut form, 10, 10);
    let right = button(&mut form, 150, 10);
    let corner = button(&mut form, 150, 90);
    // Three rows of 24 pixels (and 3 around them) for eight lines.
    let list = form.add_list(Rect::new(10, 36, 120, 78), &["1", "2", "3", "4", "5", "6", "7", "8"]);
    form.set_anchor(right, Anchor { right: true, ..Anchor::default() });
    form.set_anchor(corner, Anchor { right: true, bottom: true, ..Anchor::default() });
    form.set_anchor(list, Anchor { wide: true, tall: true, ..Anchor::default() });
    let place = |form: &Form, id: usize| form.widget(id).map(|w| w.rect);
    let click = |form: &mut Form, x: usize, y: usize| {
        form.pointer(x, y, true);
        form.pointer(x, y, false)
    };
    // In a window of the size it was made for: where it was put.
    let exact = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    form.draw(&exact.canvas());
    check_eq!((place(&form, right), place(&form, list)), (Some(Rect::new(150, 10, 40, 20)), Some(Rect::new(10, 36, 120, 78))));
    form.set_value(list, 7); // the last line: lines 6 to 8 show
    check_eq!(form.widget(list).map(|w| w.kind), Some(Kind::List { chosen: 7, top: 5 }));
    // 100 wider and 72 taller: each as anchored, and clicks land where the widgets are now.
    let large = Surface::new(300, 192, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    form.draw(&large.canvas());
    check_eq!(place(&form, stays), Some(Rect::new(10, 10, 40, 20)));
    check_eq!(place(&form, right), Some(Rect::new(250, 10, 40, 20)));
    check_eq!(place(&form, corner), Some(Rect::new(250, 162, 40, 20)));
    check_eq!(place(&form, list), Some(Rect::new(10, 36, 220, 150)));
    check_eq!(click(&mut form, 260, 170), Some(Event::Clicked(corner)));
    check_eq!(click(&mut form, 160, 20), None); // where "right" was: nothing now
    check_eq!(large.canvas().pixel(270, 20), LIGHT.control);
    // Six rows now: the list shows its last six lines, not three and a gap.
    check_eq!(form.widget(list).map(|w| w.kind), Some(Kind::List { chosen: 7, top: 2 }));
    check_eq!(form.pointer(30, 36 + 3 + 5 * 24 + 5, true), None); // the sixth row is line 8, chosen already
    form.pointer(30, 36 + 3 + 5 * 24 + 5, false);
    check_eq!(click(&mut form, 30, 36 + 3 + 5), None);
    check_eq!(form.value(list), 2); // the first row is line 3
    // 40 narrower and 30 lower than it was made for: what is anchored makes room.
    let small = Surface::new(160, 90, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    form.draw(&small.canvas());
    check_eq!((place(&form, stays), place(&form, right)), (Some(Rect::new(10, 10, 40, 20)), Some(Rect::new(110, 10, 40, 20))));
    check_eq!((place(&form, corner), place(&form, list)), (Some(Rect::new(110, 60, 40, 20)), Some(Rect::new(10, 36, 80, 48))));
    check_eq!(click(&mut form, 120, 70), Some(Event::Clicked(corner)));
    // Far smaller: as in a window half the size it was made for, cut off
    // there; nothing shrinks below 32 pixels or leaves at the left or top.
    let tiny = Surface::new(30, 20, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    form.draw(&tiny.canvas());
    check_eq!((place(&form, corner), place(&form, list)), (Some(Rect::new(50, 30, 40, 20)), Some(Rect::new(10, 36, 32, 32))));
    form.set_anchor(stays, Anchor { right: true, bottom: true, ..Anchor::default() });
    form.draw(&tiny.canvas());
    check_eq!(place(&form, stays), Some(Rect::new(0, 0, 40, 20)));
    form.set_anchor(stays, Anchor::default());
    // A widget added later is placed at the next drawing, like the others.
    let late = button(&mut form, 100, 10);
    form.set_anchor(late, Anchor { right: true, ..Anchor::default() });
    form.draw(&large.canvas());
    check_eq!(place(&form, late), Some(Rect::new(200, 10, 40, 20)));
    // For apps: the bits of `ui_set(widget, 5, bits)`; made for 640 x 400.
    let mut ui = crate::appui::AppUi::new();
    let id = ui.add(2, [500, 300, 100, 30], "b", 0, 0).ok_or("no button")?;
    check!(ui.set(id, 5, 1 | 2));
    let window = Surface::new(700, 450, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    ui.form.draw(&window.canvas());
    check_eq!(ui.form.widget(id).map(|w| w.rect), Some(Rect::new(560, 350, 100, 30)));
    check!(ui.set(id, 5, 4 | 8));
    ui.form.draw(&window.canvas());
    check_eq!(ui.form.widget(id).map(|w| w.rect), Some(Rect::new(500, 300, 160, 80)));
    Ok(())
}

fn ui_picture() -> TestResult {
    use crate::appui::{AppUi, MAX_PICTURES};
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    let button = form.add(Rect::new(10, 90, 60, 24), "b", Kind::Button { primary: false });
    // A place of 120 x 60 for a picture of 4 x 2: every pixel shows 30 x 30.
    let picture = form.add_picture(Rect::new(40, 20, 120, 60));
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas); // nothing to show yet: no trouble
    form.pointer(50, 30, true);
    check_eq!(form.pointer(50, 30, false), None);
    // Too few pixels, no size, not a picture: refused.
    check!(!form.set_picture(picture, 4, 2, vec![0; 7]) && !form.set_picture(picture, 0, 2, vec![]) && !form.set_picture(button, 1, 1, vec![0]));
    check!(!form.set_picture(picture, usize::MAX, 2, vec![0; 8]));
    check!(form.set_picture(picture, 4, 2, vec![0x110000, 0x220000, 0x330000, 0x440000, 0x000011, 0x000022, 0x000033, 0x000044]));
    form.draw(&canvas);
    check_eq!((canvas.pixel(40, 20), canvas.pixel(69, 49), canvas.pixel(70, 49), canvas.pixel(70, 50)), (0x110000, 0x110000, 0x220000, 0x000022));
    check_eq!((canvas.pixel(159, 79), canvas.pixel(160, 79), canvas.pixel(39, 20)), (0x000044, LIGHT.surface, LIGHT.surface));
    // The button down on it: which pixel; dragged: each new pixel once.
    check_eq!(form.pointer(75, 25, true), Some(Event::Pointed(picture, 1, 0, true)));
    check_eq!(form.pointer(80, 30, true), None); // the same pixel still
    check_eq!(form.pointer(80, 55, true), Some(Event::Pointed(picture, 1, 1, false)));
    // Dragged off the picture: the nearest pixel, and no other widget is pressed.
    check_eq!(form.pointer(190, 100, true), Some(Event::Pointed(picture, 3, 1, false)));
    check_eq!(form.pointer(20, 100, true), Some(Event::Pointed(picture, 0, 1, false)));
    check_eq!(form.pointer(20, 100, false), None);
    // Pressed again on the same pixel: told again (a new stroke).
    check_eq!(form.pointer(45, 70, true), Some(Event::Pointed(picture, 0, 1, true)));
    form.pointer(45, 70, false);
    // It takes no keys: Tab goes to the button and stays there.
    check_eq!(form.focus(), None);
    form.key(Key::Tab);
    form.key(Key::Tab);
    check_eq!(form.focus(), Some(button));
    // A tall picture in a wide place: its shape is kept, in the middle (30 x 60 at 85).
    check!(form.set_picture(picture, 1, 2, vec![0xAAAAAA, 0xBBBBBB]));
    form.draw(&canvas);
    check_eq!((canvas.pixel(84, 30), canvas.pixel(85, 30), canvas.pixel(114, 60), canvas.pixel(115, 60)), (LIGHT.surface, 0xAAAAAA, 0xBBBBBB, LIGHT.surface));
    // Beside it, in its place: the nearest pixel.
    check_eq!(form.pointer(50, 60, true), Some(Event::Pointed(picture, 0, 1, true)));
    form.pointer(50, 60, false);

    // For apps: bytes as they have them, limits, and the event's number.
    let mut ui = AppUi::new();
    let id = ui.add(13, [0, 0, 100, 100], "", 0, 0).ok_or("no picture")?;
    check!(ui.set_picture(id, 2, 1, &[0x33, 0x22, 0x11, 0xFF, 1, 2, 3, 4]));
    check_eq!(ui.form.widget(id).and_then(|w| w.picture.as_ref()).map(|p| p.pixels.clone()), Some(vec![0x112233, 0x030201]));
    check!(!ui.set_picture(id, 2, 1, &[0; 7]) && !ui.set_picture(id, 0, 1, &[]) && !ui.set_picture(id, 2000, 1, &[0; 8000]) && !ui.set_picture(99, 1, 1, &[0; 4]));
    for _ in 1..MAX_PICTURES {
        check!(ui.add(13, [0, 0, 10, 10], "", 0, 0).is_some());
    }
    check_eq!(ui.add(13, [0, 0, 10, 10], "", 0, 0), None);
    check_eq!(AppUi::code(Event::Pointed(2, 287, 159, true)), 9 << 48 | 2 << 32 | 1 << 24 | 287 << 12 | 159);
    let paint = crate::apps::built_in("paint").ok_or("no paint app")?;
    check!(crate::apps::check("paint", paint).is_ok() && crate::apps::wants_window(paint));
    Ok(())
}

fn ui_area() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT, MAX_AREA};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    // Ten characters in a row (8 pixels at the left, 18 at the right),
    // three rows of 18 pixels (6 above and under them).
    let area = form.add(Rect::new(10, 10, 106, 66), "", Kind::Area { cursor: 0, top: 0 });
    let button = form.add(Rect::new(10, 90, 60, 24), "b", Kind::Button { primary: false });
    let text = |form: &Form| form.widget(area).map(|w| w.text.clone()).unwrap_or_default();
    let at = |form: &Form| match form.widget(area).map(|w| w.kind) {
        Some(Kind::Area { cursor, top }) => (cursor, top),
        _ => (usize::MAX, usize::MAX),
    };
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas); // nothing in it: one row, no trouble
    check_eq!(form.key(Key::Char('x')), None);
    form.pointer(20, 20, true);
    form.pointer(20, 20, false);
    check!(form.typing() && form.focus() == Some(area));
    check_eq!((form.key(Key::Up), form.key(Key::Down), form.key(Key::Backspace), form.key(Key::Delete)), (None, None, None, None));
    // Enter starts a new line (and says nothing is done, as a field would).
    for c in "hello".chars() {
        check_eq!(form.key(Key::Char(c)), Some(Event::Edited(area)));
    }
    check_eq!(form.key(Key::Enter), Some(Event::Edited(area)));
    for c in "world".chars() {
        form.key(Key::Char(c));
    }
    check_eq!((text(&form).as_str(), at(&form)), ("hello\nworld", (11, 0)));
    // Up and down stay as far along the row; Home and End are the row's.
    form.key(Key::Up);
    check_eq!(at(&form).0, 5);
    form.key(Key::Home);
    check_eq!(at(&form).0, 0);
    form.key(Key::Down);
    check_eq!(at(&form).0, 6);
    form.key(Key::End);
    check_eq!(at(&form).0, 11);
    form.key(Key::Left);
    form.key(Key::Left);
    check_eq!(form.key(Key::Backspace), Some(Event::Edited(area)));
    check_eq!(form.key(Key::Delete), Some(Event::Edited(area)));
    check_eq!((text(&form).as_str(), at(&form).0), ("hello\nwod", 8));
    // Backspace at the start of a line joins it to the one before.
    form.key(Key::Home);
    check_eq!(form.key(Key::Backspace), Some(Event::Edited(area)));
    check_eq!((text(&form).as_str(), at(&form).0), ("hellowod", 5));

    // A line of 15 characters takes two rows: 10 and 5. Other text: the cursor at the start.
    form.set_text(area, "abcdefghijklmno\nxy");
    check_eq!(at(&form), (0, 0));
    form.key(Key::Down);
    check_eq!(at(&form).0, 10);
    form.key(Key::End);
    check_eq!(at(&form).0, 15);
    form.key(Key::Up);
    check_eq!(at(&form).0, 5);
    // The end of a row that goes on: before its last character (after it
    // is the next row's start, where Right goes).
    form.key(Key::End);
    check_eq!(at(&form).0, 9);
    form.key(Key::Right);
    form.key(Key::Home);
    check_eq!(at(&form).0, 10);
    // Words stay whole: a row ends after the last space that fits.
    form.set_text(area, "aaa bbb ccc ddd");
    form.key(Key::Down);
    check_eq!(at(&form).0, 8);
    form.key(Key::Up);
    form.key(Key::End);
    check_eq!(at(&form).0, 7);
    form.set_text(area, "abcdefghijklmno\nxy");
    // A click: the row under the pointer, the nearest gap, at most the row's end.
    let click = |form: &mut Form, x: usize, y: usize| {
        form.pointer(x, y, true);
        form.pointer(x, y, false);
    };
    click(&mut form, 100, 57);
    check_eq!(at(&form).0, 18);
    click(&mut form, 37, 20); // between c and d: nearer to the gap after c
    check_eq!(at(&form).0, 2);
    click(&mut form, 39, 38);
    check_eq!(at(&form).0, 13);

    // More rows than fit: the rows move so that the cursor's is shown.
    click(&mut form, 100, 57);
    for _ in 0..3 {
        form.key(Key::Enter);
    }
    check_eq!((text(&form).as_str(), at(&form)), ("abcdefghijklmno\nxy\n\n\n", (21, 3)));
    form.key(Key::PageUp);
    check_eq!(at(&form), (16, 2));
    // Drawn: the cursor in the first row shown, at its start; white under it.
    form.draw(&canvas);
    check_eq!((canvas.pixel(18, 20), canvas.pixel(18, 40), canvas.pixel(30, 60)), (LIGHT.accent, LIGHT.control, LIGHT.control));
    // A click in the third row shown is in the text's fifth.
    click(&mut form, 20, 57);
    check_eq!(at(&form), (20, 2));
    form.key(Key::PageDown);
    check_eq!(at(&form), (21, 3));
    form.key(Key::PageUp);
    form.key(Key::PageUp);
    check_eq!(at(&form), (0, 0));
    // Tab goes on to the next widget; it is no character.
    check_eq!(form.key(Key::Tab), None);
    check_eq!((form.focus(), text(&form).len()), (Some(button), 21));

    // Full: no more goes in, by a letter or by Enter.
    let full: String = core::iter::repeat_n('a', MAX_AREA).collect();
    form.set_text(area, &full);
    click(&mut form, 20, 20);
    check_eq!((form.key(Key::Char('b')), form.key(Key::Enter)), (None, None));
    check_eq!(form.key(Key::Delete), Some(Event::Edited(area)));
    check_eq!(form.key(Key::Enter), Some(Event::Edited(area)));
    form.key(Key::PageDown);
    form.draw(&canvas);
    // Far too small for a character: still one in a row, and no trouble.
    let mut small = Form::new(LIGHT);
    let tiny = small.add(Rect::new(0, 0, 4, 4), "abc\nd", Kind::Area { cursor: 99, top: 99 });
    small.draw(&canvas);
    small.pointer(1, 1, true);
    small.pointer(1, 1, false);
    // The row in view was the last (the cursor was beyond the end): the click is in it.
    check_eq!(small.widget(tiny).map(|w| w.kind), Some(Kind::Area { cursor: 4, top: 3 }));
    small.key(Key::Down);
    small.key(Key::End);
    check_eq!(small.widget(tiny).map(|w| w.kind), Some(Kind::Area { cursor: 5, top: 3 }));
    small.key(Key::PageUp);
    check_eq!(small.widget(tiny).map(|w| w.kind), Some(Kind::Area { cursor: 3, top: 2 }));

    // For apps: kind 14; lines stay, other control characters go, and so does what is too much.
    let mut ui = AppUi::new();
    let id = ui.add(14, [0, 0, 200, 100], "a\tb\r\nc", 0, 0).ok_or("no text area")?;
    check_eq!(ui.text(id).as_str(), "ab\nc");
    let long: String = core::iter::repeat_n('z', MAX_AREA + 50).collect();
    check!(ui.set_text(id, &long));
    check_eq!(ui.text(id).chars().count(), MAX_AREA);
    let memo = crate::apps::built_in("memo").ok_or("no memo app")?;
    check!(crate::apps::check("memo", memo).is_ok() && crate::apps::wants_window(memo));
    Ok(())
}

fn ui_tips() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT, MAX_TIP, TIP_DELAY};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    let told = form.add(Rect::new(10, 10, 60, 24), "a", Kind::Button { primary: false });
    let plain = form.add(Rect::new(100, 10, 60, 24), "b", Kind::Button { primary: false });
    let low = form.add(Rect::new(130, 90, 60, 24), "c", Kind::Button { primary: false });
    form.set_tip(told, "Tip");
    form.set_tip(low, "A longer tip");
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    // Nothing under the pointer, or a widget without a tip: nothing to wait for.
    check_eq!(form.tick(1000), None);
    form.pointer(120, 20, false);
    check_eq!((form.tick(1000), form.tip()), (None, None));
    // On a widget with one: it shows when the pointer has rested there.
    form.pointer(20, 20, false);
    check_eq!(form.tick(1100), Some(1100 + TIP_DELAY));
    check_eq!((form.tick(1100 + TIP_DELAY - 1), form.tip()), (Some(1100 + TIP_DELAY), None));
    // It moved meanwhile: the wait starts again.
    form.pointer(22, 20, false);
    check_eq!((form.tick(1500), form.tick(1100 + TIP_DELAY), form.tip()), (Some(1500 + TIP_DELAY), Some(1500 + TIP_DELAY), None));
    form.take_dirty();
    check_eq!((form.tick(1500 + TIP_DELAY), form.tip()), (None, Some(told)));
    check!(form.take_dirty());
    // Drawn under the pointer (22, 20): 40 x 24 at 22, 42, in the color of text.
    form.draw(&canvas);
    check_eq!((canvas.pixel(26, 46), canvas.pixel(60, 60), canvas.pixel(21, 50), canvas.pixel(26, 67)), (LIGHT.text, LIGHT.text, LIGHT.surface, LIGHT.surface));
    // It stays while the pointer moves on the widget, and goes when it leaves.
    form.pointer(30, 22, false);
    check_eq!((form.tick(5000), form.tip()), (None, Some(told)));
    form.pointer(80, 60, false);
    check_eq!((form.tip(), form.tick(5001)), (None, None));
    check!(form.take_dirty());
    form.draw(&canvas);
    check_eq!(canvas.pixel(26, 46), LIGHT.surface);
    // A press takes it away, and it stays away until the pointer has left the widget.
    form.pointer(20, 20, false);
    form.tick(6000);
    form.tick(6000 + TIP_DELAY);
    check_eq!(form.tip(), Some(told));
    form.pointer(20, 20, true);
    check_eq!((form.tip(), form.tick(9000)), (None, None));
    check_eq!(form.pointer(20, 20, false), Some(Event::Clicked(told)));
    check_eq!((form.tick(9100), form.tick(20_000), form.tip()), (None, None, None));
    form.pointer(80, 60, false);
    form.pointer(20, 20, false);
    check_eq!(form.tick(21_000), Some(21_000 + TIP_DELAY));
    form.tick(21_000 + TIP_DELAY);
    check_eq!(form.tip(), Some(told));
    // So does a key.
    form.key(Key::Tab);
    check_eq!((form.tip(), form.tick(30_000)), (None, None));
    // At the bottom right: above the pointer, and within the window (112 wide: from 84).
    form.pointer(180, 100, false);
    form.tick(40_000);
    form.tick(40_000 + TIP_DELAY);
    check_eq!(form.tip(), Some(low));
    form.draw(&canvas);
    check_eq!((canvas.pixel(88, 74), canvas.pixel(190, 90), canvas.pixel(82, 80), canvas.pixel(198, 80)), (LIGHT.text, LIGHT.text, LIGHT.surface, LIGHT.surface));
    // Its words taken away while it shows: gone. A question: no tips under it.
    form.set_tip(low, "");
    check_eq!((form.tip(), form.tick(50_000)), (None, None));
    form.set_tip(low, "Back");
    form.pointer(182, 100, false);
    form.ask("Sure?", "", &["No", "Yes"]);
    check_eq!((form.tick(60_000), form.tick(70_000), form.tip()), (None, None, None));
    // No more than 60 characters, and no control characters.
    let long: String = core::iter::repeat_n('x', MAX_TIP + 20).collect();
    form.set_tip(plain, &long);
    form.set_tip(told, "a\nb");
    check_eq!((form.widget(plain).map(|w| w.tip.len()), form.widget(told).map(|w| w.tip.as_str())), (Some(MAX_TIP), Some("ab")));
    // For apps: only for a widget there is.
    let mut ui = AppUi::new();
    let id = ui.add(2, [0, 0, 100, 30], "ok", 0, 0).ok_or("no button")?;
    check!(ui.set_tip(id, "Fine") && !ui.set_tip(id + 1, "None"));
    check_eq!(ui.form.widget(id).map(|w| w.tip.as_str()), Some("Fine"));
    Ok(())
}

fn ui_menus() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 150);
    // Titles of 56 pixels each (their name and 12 at each side): at 0, 56 and 112.
    let bar = form.add_menus(Rect::new(0, 0, 200, 30), &[("File", &["New", "-", "Quit"]), ("Edit", &["Copy"]), ("Help", &["About"])]);
    let button = form.add(Rect::new(120, 120, 60, 24), "b", Kind::Button { primary: false });
    let surface = Surface::new(200, 150, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    let shown = |form: &Form| match form.widget(bar).map(|w| w.kind) {
        Some(Kind::Menus { shown }) => shown,
        _ => usize::MAX,
    };
    let click = |form: &mut Form, x: usize, y: usize| {
        let event = form.pointer(x, y, true);
        event.or(form.pointer(x, y, false))
    };
    // A click on a title opens its menu: 140 wide under it, rows of 24 from 34 down.
    check_eq!(click(&mut form, 10, 10), None);
    check!(form.popup() && shown(&form) == 0);
    // The pointer on another title: that menu instead. Beside the titles: nothing changes.
    form.pointer(70, 10, false);
    check_eq!(shown(&form), 1);
    form.pointer(190, 10, false);
    check_eq!(shown(&form), 1);
    form.pointer(10, 10, false);
    check_eq!(shown(&form), 0);
    // On an entry it lights up, and a click picks it.
    form.pointer(20, 90, false);
    form.draw(&canvas);
    check_eq!((canvas.pixel(100, 90), canvas.pixel(100, 40), canvas.pixel(100, 70)), (LIGHT.accent, LIGHT.control, LIGHT.border));
    check_eq!(click(&mut form, 20, 90), Some(Event::Picked(bar, 0, 2)));
    check!(!form.popup());
    form.draw(&canvas);
    check_eq!(canvas.pixel(100, 90), LIGHT.surface);
    // The line between entries is none to pick; a click there, or anywhere
    // else, only closes the menu (the button under it is not pressed).
    click(&mut form, 10, 10);
    check_eq!((click(&mut form, 20, 70), form.popup()), (None, false));
    click(&mut form, 10, 10);
    check_eq!((click(&mut form, 150, 130), form.popup()), (None, false));
    check_eq!(click(&mut form, 150, 130), Some(Event::Clicked(button)));
    // A click on the title of the open menu closes it.
    click(&mut form, 70, 10);
    check!(form.popup() && shown(&form) == 1);
    check_eq!((click(&mut form, 70, 10), form.popup()), (None, false));
    // The last menu stays within the window: from 58 (200 - 140 - 2), not from 112.
    click(&mut form, 120, 10);
    form.draw(&canvas);
    check_eq!((canvas.pixel(57, 45), canvas.pixel(64, 36), canvas.pixel(196, 36)), (LIGHT.surface, LIGHT.control, LIGHT.control));
    check_eq!(click(&mut form, 64, 40), Some(Event::Picked(bar, 2, 0)));

    // With the keys: the bar has them after the click; Left and Right go along the titles.
    check_eq!(form.focus(), Some(bar));
    form.key(Key::Left);
    form.key(Key::Left);
    form.key(Key::Left);
    check_eq!(shown(&form), 0);
    // Down (or Enter) opens the menu at its first entry; Down and Up skip the line and go around.
    check_eq!((form.key(Key::Down), form.popup()), (None, true));
    form.key(Key::Down);
    check_eq!(form.key(Key::Enter), Some(Event::Picked(bar, 0, 2)));
    form.key(Key::Enter);
    form.key(Key::Up);
    check_eq!(form.key(Key::Char(' ')), Some(Event::Picked(bar, 0, 2)));
    form.key(Key::Enter);
    form.key(Key::Down);
    form.key(Key::Down);
    check_eq!(form.key(Key::Enter), Some(Event::Picked(bar, 0, 0)));
    // Right: the next menu, at its first entry; around the ends.
    form.key(Key::Enter);
    form.key(Key::Right);
    check_eq!(form.key(Key::Enter), Some(Event::Picked(bar, 1, 0)));
    form.key(Key::Enter);
    form.key(Key::Right);
    form.key(Key::Right);
    form.key(Key::Left);
    check_eq!(form.key(Key::Enter), Some(Event::Picked(bar, 2, 0)));
    // Esc closes it, and so does Tab; a letter does nothing.
    form.key(Key::Enter);
    check_eq!((form.key(Key::Char('x')), form.popup()), (None, true));
    check_eq!((form.key(Key::Escape), form.popup()), (None, false));
    form.key(Key::Enter);
    check_eq!((form.key(Key::Tab), form.popup(), form.focus()), (None, false, Some(bar)));
    // Other menus while one is open: it closes. A bar without menus, a
    // menu without entries: nothing to open or pick, and no trouble.
    form.key(Key::Enter);
    form.set_menus(bar, vec![(String::from("Empty"), Vec::new()), (String::from("Lines"), vec![String::from("-")])]);
    check!(!form.popup());
    check_eq!((form.key(Key::Enter), form.key(Key::Down), form.key(Key::Enter), form.popup()), (None, None, None, true));
    form.draw(&canvas);
    form.key(Key::Right);
    check_eq!((form.key(Key::Down), form.key(Key::Enter)), (None, None));
    form.draw(&canvas);
    form.key(Key::Escape);
    form.set_menus(bar, Vec::new());
    check_eq!((form.key(Key::Enter), form.key(Key::Right), form.key(Key::Enter), click(&mut form, 10, 10)), (None, None, None, None));
    form.draw(&canvas);

    // For apps: kind 15; a line for each title, its entries under it after a space.
    let mut ui = AppUi::new();
    let id = ui.add(15, [0, 0, 640, 30], " lost\nFile\n Save\n -\n\tLeave\nPage\n Clear", 0, 0).ok_or("no menu bar")?;
    let w = ui.form.widget(id).ok_or("no widget")?;
    check_eq!(w.items, vec![String::from("File"), String::from("Page")]);
    check_eq!(w.menus, vec![vec![String::from("Save"), String::from("-"), String::from("Leave")], vec![String::from("Clear")]]);
    // Eight menus of sixteen entries at most.
    let many: String = (0..10).map(|menu| format!("M{menu}\n{}", " e\n".repeat(20))).collect();
    check!(ui.set_text(id, &many));
    let w = ui.form.widget(id).ok_or("no widget")?;
    check_eq!((w.items.len(), w.menus.iter().map(|entries| entries.len()).max()), (8, Some(16)));
    check_eq!(AppUi::code(Event::Picked(3, 2, 5)), 10 << 48 | 3 << 32 | 2 << 16 | 5);
    Ok(())
}

fn ui_radio() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::{comb, Gallery};
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    let radio = |form: &mut Form, y: usize, on: bool, group: u8| form.add(Rect::new(10, y, 100, 20), "r", Kind::Radio { on, group });
    let (a, b, c) = (radio(&mut form, 10, true, 0), radio(&mut form, 35, false, 0), radio(&mut form, 60, false, 0));
    let (other, lone) = (radio(&mut form, 85, true, 1), radio(&mut form, 85, false, 2));
    let on = |form: &Form| [a, b, c, other, lone].map(|id| form.value(id));
    let click = |form: &mut Form, x: usize, y: usize| {
        let event = form.pointer(x, y, true);
        event.or(form.pointer(x, y, false))
    };
    // A click turns one on and the one of its group that was on off; other groups stay.
    check_eq!(click(&mut form, 20, 45), Some(Event::Toggled(b, true)));
    check_eq!(on(&form), [0, 1, 0, 1, 0]);
    // One that is on stays on, without a word.
    check_eq!((click(&mut form, 20, 45), on(&form)), (None, [0, 1, 0, 1, 0]));
    // Space on the one the keys are at does the same.
    form.key(Key::Tab);
    check_eq!(form.focus(), Some(c));
    check_eq!(form.key(Key::Char(' ')), Some(Event::Toggled(c, true)));
    check_eq!(on(&form), [0, 0, 1, 1, 0]);
    // Set by the program: on turns the others off; off leaves none on.
    form.set_value(a, 1);
    check_eq!(on(&form), [1, 0, 0, 1, 0]);
    form.set_value(a, 0);
    form.set_value(lone, 7);
    check_eq!(on(&form), [0, 0, 0, 1, 1]);
    // Drawn: a round box of 18 pixels with a dot in the accent color when on.
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.set_value(b, 1);
    form.draw(&canvas);
    check_eq!((canvas.pixel(19, 45), canvas.pixel(19, 20), canvas.pixel(10, 36), canvas.pixel(13, 45)), (LIGHT.accent, LIGHT.control, LIGHT.surface, LIGHT.control));

    // For apps: kind 16, with its group; one that starts on turns the others off.
    let mut ui = AppUi::new();
    let first = ui.add(16, [0, 0, 100, 20], "one", 1, 3).ok_or("no radio button")?;
    let second = ui.add(16, [0, 30, 100, 20], "two", 1, 3).ok_or("no radio button")?;
    let apart = ui.add(16, [0, 60, 100, 20], "three", 1, 4).ok_or("no radio button")?;
    check_eq!([first, second, apart].map(|id| ui.form.value(id)), [0, 1, 1]);
    check!(ui.set(first, 0, 1));
    check_eq!([first, second, apart].map(|id| ui.form.value(id)), [1, 0, 1]);

    // The gallery's last page: the radio buttons choose the picture's cells, a menu entry is named.
    let mut gallery = Gallery::new();
    let pixels = |gallery: &Gallery| gallery.form.widget(gallery.picture).and_then(|w| w.picture.as_ref()).map(|p| p.pixels.clone()).unwrap_or_default();
    check!(gallery.form.value(gallery.sizes[1]) == 1 && pixels(&gallery) == comb(140, 105, 10));
    gallery.form.set_value(gallery.sizes[2], 1);
    gallery.event(Event::Toggled(gallery.sizes[2], true));
    check!(pixels(&gallery) == comb(140, 105, 16) && pixels(&gallery) != comb(140, 105, 10));
    gallery.event(Event::Picked(gallery.menus, 0, 3));
    check_eq!(gallery.form.widget(gallery.picked).map(|w| w.text.as_str()), Some("Picked: Hive > Count the bees"));
    gallery.event(Event::Picked(gallery.menus, 9, 9));
    gallery.event(Event::Answered(1));
    check!(gallery.form.value(gallery.sizes[1]) == 1 && pixels(&gallery) == comb(140, 105, 10));
    check_eq!(gallery.form.widget(gallery.picked).map(|w| w.text.as_str()), Some("Pick something from a menu"));
    // A comb has honey and walls, whatever its size (also none, or cells of nothing).
    let honey = comb(40, 30, 6);
    check!(honey.len() == 1200 && honey.contains(&0xF5B301) && honey.contains(&0xB87A00));
    check!(comb(0, 0, 6).is_empty() && comb(8, 8, 0).len() == 64);
    Ok(())
}

fn ui_stepper() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    // The minus in its first 30 pixels, the plus in its last 30.
    let stepper = form.add(Rect::new(10, 10, 110, 32), "", Kind::Stepper { value: 1, max: 3 });
    let click = |form: &mut Form, x: usize, y: usize| {
        let event = form.pointer(x, y, true);
        event.or(form.pointer(x, y, false))
    };
    check_eq!(click(&mut form, 100, 20), Some(Event::Changed(stepper, 2)));
    check_eq!(click(&mut form, 119, 20), Some(Event::Changed(stepper, 3)));
    // At its end: no more, and no word.
    check_eq!((click(&mut form, 100, 20), form.value(stepper)), (None, 3));
    // Holding the button and moving is one step, not many; the number itself is no button.
    check_eq!(form.pointer(20, 20, true), Some(Event::Changed(stepper, 2)));
    check_eq!((form.pointer(22, 20, true), form.pointer(100, 20, true), form.pointer(100, 20, false)), (None, None, None));
    check_eq!((click(&mut form, 60, 20), click(&mut form, 40, 20), click(&mut form, 89, 20), form.value(stepper)), (None, None, None, 2));
    check_eq!(click(&mut form, 39, 20), Some(Event::Changed(stepper, 1)));
    check_eq!(click(&mut form, 10, 20), Some(Event::Changed(stepper, 0)));
    check_eq!((click(&mut form, 10, 20), form.value(stepper)), (None, 0));
    // The keys: the arrows, + and -, Home and End.
    check_eq!(form.focus(), Some(stepper));
    check_eq!((form.key(Key::Left), form.key(Key::Char('-'))), (None, None));
    check_eq!(form.key(Key::Right), Some(Event::Changed(stepper, 1)));
    check_eq!(form.key(Key::Up), Some(Event::Changed(stepper, 2)));
    check_eq!(form.key(Key::Char('+')), Some(Event::Changed(stepper, 3)));
    check_eq!((form.key(Key::Char('+')), form.key(Key::End)), (None, None));
    check_eq!(form.key(Key::Down), Some(Event::Changed(stepper, 2)));
    check_eq!(form.key(Key::Home), Some(Event::Changed(stepper, 0)));
    check_eq!(form.key(Key::End), Some(Event::Changed(stepper, 3)));
    // Set by the program: within its range.
    form.set_value(stepper, 99);
    check_eq!(form.value(stepper), 3);
    form.set_value(stepper, 1);
    // Drawn: a box with the number in its middle; the side under the pointer is lit.
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas); // (the first drawing at this size places the widgets anew: nothing is under the pointer then)
    form.pointer(16, 16, false);
    form.draw(&canvas);
    check_eq!((canvas.pixel(16, 16), canvas.pixel(112, 16), canvas.pixel(50, 16)), (LIGHT.control_hover, LIGHT.control, LIGHT.control));
    // Too narrow for both sides: half each, and no trouble.
    let narrow = form.add(Rect::new(150, 60, 20, 32), "", Kind::Stepper { value: 0, max: 0 });
    check_eq!((click(&mut form, 155, 70), click(&mut form, 165, 70), form.value(narrow)), (None, None, 0));
    form.draw(&canvas);

    // For apps: kind 17, its value within its range.
    let mut ui = AppUi::new();
    let id = ui.add(17, [0, 0, 100, 32], "", 9, 5).ok_or("no stepper")?;
    check_eq!(ui.form.value(id), 5);
    check!(ui.set(id, 0, 2) && ui.form.value(id) == 2);
    // The gallery's: so many jars, so much honey.
    let mut gallery = Gallery::new();
    let text = |gallery: &Gallery| gallery.form.widget(gallery.jars_text).map(|w| w.text.clone()).unwrap_or_default();
    check_eq!(text(&gallery).as_str(), "That takes 1.35 kg of honey");
    gallery.form.set_value(gallery.jars, 12);
    gallery.event(Event::Changed(gallery.jars, 12));
    check_eq!(text(&gallery).as_str(), "That takes 5.40 kg of honey");
    gallery.form.set_value(gallery.jars, 0);
    gallery.event(Event::Changed(gallery.jars, 0));
    check_eq!(text(&gallery).as_str(), "No honey needed");
    gallery.event(Event::Answered(1));
    check_eq!((gallery.form.value(gallery.jars), text(&gallery).as_str()), (3, "That takes 1.35 kg of honey"));
    Ok(())
}

fn ui_table() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 150);
    // 3 pixels around; the names of the columns in the first 24, then three rows of 24.
    let table = form.add_list(Rect::new(10, 10, 180, 102), &["a\t1", "b\t2", "c", "d\t4\textra", "e\t5"]);
    form.set_columns(table, &[("Name", 80), ("Number", 40)]);
    let at = |form: &Form| match form.widget(table).map(|w| w.kind) {
        Some(Kind::List { chosen, top }) => (chosen, top),
        _ => (usize::MAX, usize::MAX),
    };
    let click = |form: &mut Form, x: usize, y: usize| {
        let event = form.pointer(x, y, true);
        event.or(form.pointer(x, y, false))
    };
    // A click on a name says which column: the first is 80 wide, the last
    // takes the rest (up to the bar: there are more lines than rows).
    check_eq!(click(&mut form, 20, 20), Some(Event::Header(table, 0)));
    check_eq!(click(&mut form, 92, 20), Some(Event::Header(table, 0)));
    check_eq!(click(&mut form, 93, 20), Some(Event::Header(table, 1)));
    check_eq!(click(&mut form, 170, 20), Some(Event::Header(table, 1)));
    check_eq!((click(&mut form, 185, 20), at(&form)), (None, (0, 0)));
    // The rows are under the names: the first at 37, the third at 85.
    check_eq!(click(&mut form, 20, 40), None); // (the chosen one already)
    check_eq!(click(&mut form, 20, 90), Some(Event::Chosen(table, 2)));
    check_eq!((click(&mut form, 20, 111), at(&form)), (None, (2, 0)));
    // Three rows are a page; the last line comes into view.
    form.key(Key::PageDown);
    check_eq!(at(&form), (4, 2));
    form.key(Key::Home);
    // Drawn: the chosen row under the names, not over them; a line under the names.
    let surface = Surface::new(200, 150, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    check_eq!((canvas.pixel(150, 16), canvas.pixel(150, 35), canvas.pixel(150, 40), canvas.pixel(150, 65)), (LIGHT.control, LIGHT.border, LIGHT.accent, LIGHT.control));
    // The column the lines are in the order of: an arrow after its name
    // ("Number", from 93 + 6: 48 wide, then 6 further; four lines from 23 down), up or down.
    check_eq!(canvas.pixel(156, 24), LIGHT.control);
    form.set_sorted(table, Some((1, false)));
    check!(form.take_dirty());
    form.draw(&canvas);
    check_eq!((canvas.pixel(156, 23), canvas.pixel(153, 23), canvas.pixel(153, 26), canvas.pixel(159, 26)), (LIGHT.text, LIGHT.control, LIGHT.text, LIGHT.text));
    form.set_sorted(table, Some((1, true)));
    form.draw(&canvas);
    check_eq!((canvas.pixel(156, 26), canvas.pixel(153, 26), canvas.pixel(153, 23), canvas.pixel(159, 23)), (LIGHT.text, LIGHT.control, LIGHT.text, LIGHT.text));
    // The same again changes nothing; a column there is not, or none: no arrow.
    check!(form.take_dirty());
    form.set_sorted(table, Some((1, true)));
    check!(!form.take_dirty());
    form.set_sorted(table, Some((7, false)));
    form.draw(&canvas);
    check_eq!((canvas.pixel(156, 23), canvas.pixel(156, 26)), (LIGHT.control, LIGHT.control));
    form.set_sorted(table, None);
    // In a taller window (anchored) more rows show.
    form.set_anchor(table, crate::ui::Anchor { tall: true, ..Default::default() });
    let tall = Surface::new(200, 200, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    form.draw(&tall.canvas());
    check_eq!(click(&mut form, 20, 140), Some(Event::Chosen(table, 4)));
    // No columns: a list again, its first row at the top.
    form.set_columns(table, &[]);
    form.draw(&tall.canvas());
    check_eq!(click(&mut form, 20, 20), Some(Event::Chosen(table, 0)));
    // Columns wider than the table, or of no width: no trouble.
    form.set_columns(table, &[("Wide", 5000), ("None", 0), ("Last", 10)]);
    form.draw(&canvas);
    check_eq!(click(&mut form, 100, 20), Some(Event::Header(table, 0)));
    // Not a list: no columns.
    let button = form.add(Rect::new(10, 120, 60, 24), "b", Kind::Button { primary: false });
    form.set_columns(button, &[("No", 10)]);
    check_eq!(form.widget(button).map(|w| w.columns.len()), Some(0));

    // For apps: kind 18; the first line has the columns, the rows keep their tabs.
    let mut ui = AppUi::new();
    let id = ui.add(18, [0, 0, 400, 200], "Planet:120\tMoons\tOdd:x\tTiny:1\nEarth\t1\nMars\t2", 0, 0).ok_or("no table")?;
    let w = ui.form.widget(id).ok_or("no widget")?;
    check_eq!(w.columns, vec![(String::from("Planet"), 120), (String::from("Moons"), 96), (String::from("Odd"), 96), (String::from("Tiny"), 16)]);
    check_eq!(w.items, vec![String::from("Earth\t1"), String::from("Mars\t2")]);
    check!(ui.set_text(id, "Venus\t0\r\nSaturn\t146"));
    check_eq!(ui.form.widget(id).map(|w| w.items.clone()), Some(vec![String::from("Venus\t0"), String::from("Saturn\t146")]));
    check_eq!(ui.text(id).as_str(), "Venus\t0");
    // The sort mark: 1 + 2 * column, + 1 for large to small; 0 for none.
    check!(ui.set(id, 6, 1 + 2 * 3 + 1));
    check_eq!(ui.form.widget(id).and_then(|w| w.sorted), Some((3, true)));
    check!(ui.set(id, 6, 1) && ui.form.widget(id).and_then(|w| w.sorted) == Some((0, false)));
    check!(ui.set(id, 6, 0) && ui.form.widget(id).and_then(|w| w.sorted).is_none());
    // A plain list still loses them.
    let plain = ui.add(9, [0, 0, 100, 100], "a\tb", 0, 0).ok_or("no list")?;
    check_eq!(ui.text(plain).as_str(), "ab");
    check_eq!(AppUi::code(Event::Header(4, 3)), 11 << 48 | 4 << 32 | 3);
    let planets = crate::apps::built_in("planets").ok_or("no planets app")?;
    check!(crate::apps::check("planets", planets).is_ok() && crate::apps::wants_window(planets));
    Ok(())
}

fn ui_swatches() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    // Squares of 32 pixels, 6 apart: at 10, 48 and 86.
    let colors = form.add_swatches(Rect::new(10, 10, 150, 32), &[0xFF0000, 0x00FF00, 0x0000FF]);
    let click = |form: &mut Form, x: usize, y: usize| {
        let event = form.pointer(x, y, true);
        event.or(form.pointer(x, y, false))
    };
    check_eq!((form.value(colors), form.color(colors)), (0, Some(0xFF0000)));
    check_eq!(click(&mut form, 60, 20), Some(Event::Chosen(colors, 1)));
    check_eq!(form.color(colors), Some(0x00FF00));
    // The chosen one again, between two, or beyond the last: nothing.
    check_eq!((click(&mut form, 60, 20), click(&mut form, 44, 20), click(&mut form, 82, 20), click(&mut form, 130, 20)), (None, None, None, None));
    check_eq!(click(&mut form, 117, 41), Some(Event::Chosen(colors, 2)));
    // Left and Right, up to the ends.
    check_eq!(form.focus(), Some(colors));
    check_eq!((form.key(Key::Right), form.key(Key::Left)), (None, Some(Event::Chosen(colors, 1))));
    check_eq!((form.key(Key::Left), form.key(Key::Left)), (Some(Event::Chosen(colors, 0)), None));
    // Set by the program: the last one, for a number too large.
    form.set_value(colors, 9);
    check_eq!((form.value(colors), form.color(colors)), (2, Some(0x0000FF)));
    // Drawn: each color in the middle of its square, a ring in the accent color around the chosen one.
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    check_eq!((canvas.pixel(26, 26), canvas.pixel(64, 26), canvas.pixel(102, 26)), (0xFF0000, 0x00FF00, 0x0000FF));
    check_eq!((canvas.pixel(102, 10), canvas.pixel(64, 10), canvas.pixel(45, 26)), (LIGHT.accent, LIGHT.surface, LIGHT.surface));
    // None: nothing to choose, and no trouble; a button has no color.
    let none = form.add_swatches(Rect::new(10, 60, 150, 32), &[]);
    let button = form.add(Rect::new(10, 96, 60, 20), "b", Kind::Button { primary: false });
    check_eq!((click(&mut form, 20, 70), form.color(none), form.color(button), form.color(99)), (None, None, None, None));
    form.set_value(none, 3);
    form.draw(&canvas);

    // For apps: kind 19; a line of six hex digits for each color, 16 at most; what is none is left out.
    let mut ui = AppUi::new();
    let id = ui.add(19, [0, 0, 300, 32], "000000\nD63B3B\nnot a color\n1234567\n ffffff \n", 2, 0).ok_or("no swatches")?;
    check_eq!(ui.form.widget(id).map(|w| w.colors.clone()), Some(vec![0x000000, 0xD63B3B, 0xFFFFFF]));
    check_eq!(ui.form.value(id), 2);
    let many = "112233\n".repeat(40);
    let id = ui.add(19, [0, 40, 300, 32], &many, 0, 0).ok_or("no swatches")?;
    check_eq!(ui.form.widget(id).map(|w| w.colors.len()), Some(16));
    Ok(())
}

fn ui_panel() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 150);
    // The panel first: what is inside it is drawn over it, and gets the clicks.
    let panel = form.add(Rect::new(10, 10, 180, 80), "Name", Kind::Panel);
    let button = form.add(Rect::new(30, 40, 60, 24), "b", Kind::Button { primary: false });
    let across = form.add(Rect::new(10, 100, 180, 11), "", Kind::Line);
    let down = form.add(Rect::new(100, 115, 9, 30), "", Kind::Line);
    let plain = form.add(Rect::new(120, 116, 60, 28), "", Kind::Panel);
    let click = |form: &mut Form, x: usize, y: usize| {
        let event = form.pointer(x, y, true);
        event.or(form.pointer(x, y, false))
    };
    check_eq!(click(&mut form, 40, 50), Some(Event::Clicked(button)));
    // On the frame, in it beside the button, on a line: nothing, and the keys stay where they were.
    check_eq!((click(&mut form, 10, 50), click(&mut form, 150, 60), click(&mut form, 50, 105), click(&mut form, 104, 130)), (None, None, None, None));
    check_eq!(form.focus(), Some(button));
    form.key(Key::Tab);
    check_eq!(form.focus(), Some(button)); // the only one Tab stops at
    let _ = (panel, across, down, plain);
    // Drawn: the frame's top edge through the middle of the name's row (at 18), broken by
    // the name; not filled, the button on it; the lines through the middle of their places.
    let surface = Surface::new(200, 150, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    check_eq!((canvas.pixel(100, 18), canvas.pixel(100, 17), canvas.pixel(24, 18), canvas.pixel(10, 50), canvas.pixel(189, 50), canvas.pixel(100, 89)), (LIGHT.border, LIGHT.surface, LIGHT.surface, LIGHT.border, LIGHT.border, LIGHT.border));
    check_eq!((canvas.pixel(150, 60), canvas.pixel(35, 45)), (LIGHT.surface, LIGHT.control));
    check_eq!((canvas.pixel(50, 105), canvas.pixel(50, 104), canvas.pixel(104, 130), canvas.pixel(103, 130)), (LIGHT.border, LIGHT.surface, LIGHT.border, LIGHT.surface));
    // Without a name: a frame from its very top.
    check_eq!((canvas.pixel(150, 116), canvas.pixel(150, 130)), (LIGHT.border, LIGHT.surface));
    // Too small for its name, or for anything: no trouble.
    form.add(Rect::new(0, 0, 20, 4), "A long name", Kind::Panel);
    form.add(Rect::new(0, 0, 0, 0), "", Kind::Line);
    form.draw(&canvas);
    // For apps: kinds 20 and 21.
    let mut ui = AppUi::new();
    let frame = ui.add(20, [0, 0, 100, 60], "Frame", 0, 0).ok_or("no panel")?;
    let line = ui.add(21, [0, 70, 100, 3], "", 0, 0).ok_or("no line")?;
    check_eq!((ui.form.widget(frame).map(|w| w.kind), ui.form.widget(line).map(|w| w.kind)), (Some(Kind::Panel), Some(Kind::Line)));
    check_eq!(ui.text(frame).as_str(), "Frame");
    Ok(())
}

fn ui_notice() -> TestResult {
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT, MAX_TIP, NOTICE_TIME, TIP_DELAY};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    let button = form.add(Rect::new(10, 10, 60, 24), "b", Kind::Button { primary: false });
    form.set_tip(button, "Tip");
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    form.take_dirty();
    check_eq!((form.tick(100), form.noticed()), (None, None));
    // It shows at once, and its time counts from the next tick.
    form.notice("Saved");
    check!(form.take_dirty() && form.noticed() == Some("Saved"));
    check_eq!(form.tick(5000), Some(5000 + NOTICE_TIME));
    check_eq!((form.tick(5000 + NOTICE_TIME - 1), form.noticed()), (Some(5000 + NOTICE_TIME), Some("Saved")));
    // Drawn in the bottom right corner (72 x 32 at 112, 72: 16 from the edges), in the color of text.
    form.draw(&canvas);
    check_eq!((canvas.pixel(150, 75), canvas.pixel(118, 100), canvas.pixel(110, 88), canvas.pixel(150, 70), canvas.pixel(186, 88)), (LIGHT.text, LIGHT.text, LIGHT.surface, LIGHT.surface, LIGHT.surface));
    // Clicks and keys go on under it.
    form.pointer(20, 20, true);
    check_eq!((form.pointer(20, 20, false), form.noticed()), (Some(Event::Clicked(button)), Some("Saved")));
    form.take_dirty();
    // Its time is up: gone, and the window is to be drawn again.
    check_eq!((form.tick(5000 + NOTICE_TIME), form.noticed()), (None, None));
    check!(form.take_dirty());
    form.draw(&canvas);
    check_eq!(canvas.pixel(150, 75), LIGHT.surface);
    // Another one takes the first one's place, with its own time.
    form.notice("One");
    form.tick(10_000);
    form.notice("Two");
    check_eq!((form.tick(11_000), form.noticed()), (Some(11_000 + NOTICE_TIME), Some("Two")));
    check_eq!((form.tick(10_000 + NOTICE_TIME), form.noticed()), (Some(11_000 + NOTICE_TIME), Some("Two")));
    // With a tip waiting too: the one that is due first.
    form.pointer(80, 60, false);
    form.pointer(20, 20, false);
    check_eq!(form.tick(11_100), Some(11_100 + TIP_DELAY));
    check_eq!((form.tick(11_100 + TIP_DELAY), form.tip()), (Some(11_000 + NOTICE_TIME), Some(button)));
    // No words: none any more. Too many: 60 of them; wider than the window: no trouble.
    form.notice("");
    check_eq!((form.tick(12_000), form.noticed()), (None, None));
    let long: String = core::iter::repeat_n('x', MAX_TIP + 30).collect();
    form.notice(&long);
    check_eq!(form.noticed().map(|words| words.len()), Some(MAX_TIP));
    form.draw(&canvas);
    form.notice("a\nb");
    check_eq!(form.noticed(), Some("ab"));
    // The gallery says so when it was reset.
    let mut gallery = Gallery::new();
    gallery.event(Event::Answered(1));
    check_eq!(gallery.form.noticed(), Some("The gallery is as it was"));
    Ok(())
}

fn ui_link() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    // Four letters (32 pixels) in a place of 100 x 24: the words at 14..30, the line under them at 30.
    let link = form.add(Rect::new(10, 10, 100, 24), "More", Kind::Link);
    let other = form.add(Rect::new(10, 50, 100, 24), "Less", Kind::Link);
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let count = |color: u32, y: usize| (10..110).filter(|x| canvas.pixel(*x, y) == color).count();
    form.draw(&canvas);
    // In the accent color, and no line under it.
    check!((14..30).any(|y| count(LIGHT.accent, y) > 0));
    check_eq!((count(LIGHT.accent, 30), count(LIGHT.text, 20)), (0, 0));
    // The pointer on it: the line, as wide as the words.
    check_eq!(form.pointer(20, 20, false), None);
    form.draw(&canvas);
    check_eq!((count(LIGHT.accent, 30), canvas.pixel(10, 30), canvas.pixel(41, 30), canvas.pixel(42, 30)), (32, LIGHT.accent, LIGHT.accent, LIGHT.surface));
    // A click tells so, and the keys go there; Space and Enter click too, Tab goes on.
    check_eq!((form.pointer(20, 20, true), form.pointer(20, 20, false), form.focus()), (None, Some(Event::Clicked(link)), Some(link)));
    check_eq!((form.key(Key::Char(' ')), form.key(Key::Enter)), (Some(Event::Clicked(link)), Some(Event::Clicked(link))));
    form.key(Key::Tab);
    check_eq!((form.focus(), form.key(Key::Enter)), (Some(other), Some(Event::Clicked(other))));
    // Pressed and let go beside it: nothing.
    form.pointer(20, 20, true);
    check_eq!(form.pointer(150, 80, false), None);
    // Switched off: no click, no line, paler.
    form.set_enabled(link, false);
    form.pointer(20, 20, true);
    check_eq!(form.pointer(20, 20, false), None);
    form.draw(&canvas);
    check_eq!((count(LIGHT.accent, 30), (14..30).map(|y| count(LIGHT.accent, y)).sum::<usize>()), (0, 0));
    // No room: no trouble.
    form.add(Rect::new(0, 0, 3, 0), "Long words", Kind::Link);
    form.pointer(1, 0, false);
    form.draw(&canvas);
    // For apps: kind 23, a click is event 1.
    let mut ui = AppUi::new();
    let more = ui.add(23, [0, 0, 100, 24], "More", 0, 0).ok_or("no link")?;
    check_eq!((ui.form.widget(more).map(|w| w.kind), ui.text(more).as_str()), (Some(Kind::Link), "More"));
    check_eq!(AppUi::code(Event::Clicked(more)) >> 48, 1);
    // The gallery's link says something in a notice.
    let mut gallery = Gallery::new();
    gallery.event(Event::Clicked(gallery.about));
    check!(gallery.form.noticed().is_some());
    Ok(())
}

fn ui_badge() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Form, Kind, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    let badge = form.add(Rect::new(10, 10, 100, 30), "12", Kind::Badge);
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let count = |color: u32, y: usize| (0..200).filter(|x| canvas.pixel(*x, y) == color).count();
    form.draw(&canvas);
    // Two digits: a pill of 32 x 20 at 10, 15 (in the middle of its place's
    // height), in the accent color, the digits in the color of the window.
    check_eq!((canvas.pixel(26, 16), canvas.pixel(12, 25), canvas.pixel(40, 25), canvas.pixel(43, 25), canvas.pixel(26, 13), canvas.pixel(26, 36)), (LIGHT.accent, LIGHT.accent, LIGHT.accent, LIGHT.surface, LIGHT.surface, LIGHT.surface));
    check!((17..33).any(|y| (14..38).any(|x| canvas.pixel(x, y) == LIGHT.surface)));
    // Round ends: its corner is not filled.
    check!(canvas.pixel(10, 15) != LIGHT.accent);
    // Nothing to click, and Tab passes it by.
    let pressed = form.pointer(20, 25, true);
    check_eq!((pressed, form.pointer(20, 25, false), form.focus()), (None, None, None));
    // More text, a wider pill; none, no pill.
    form.set_text(badge, "1234");
    canvas.fill_rect(Rect::new(0, 0, 200, 100), LIGHT.surface);
    form.draw(&canvas);
    check_eq!((canvas.pixel(50, 16), canvas.pixel(60, 25)), (LIGHT.accent, LIGHT.surface));
    form.set_text(badge, "");
    canvas.fill_rect(Rect::new(0, 0, 200, 100), LIGHT.surface);
    form.draw(&canvas);
    check_eq!((15..35).map(|y| count(LIGHT.accent, y)).sum::<usize>(), 0);
    // Longer than its place, or no place at all: no trouble, and not outside it.
    form.set_text(badge, "a very long word for a badge");
    form.add(Rect::new(150, 50, 10, 3), "9", Kind::Badge);
    form.add(Rect::new(0, 0, 0, 0), "9", Kind::Badge);
    form.draw(&canvas);
    check_eq!((canvas.pixel(100, 25), canvas.pixel(112, 25)), (LIGHT.accent, LIGHT.surface));
    // For apps: kind 24.
    let mut ui = AppUi::new();
    let new = ui.add(24, [0, 0, 60, 20], "New", 0, 0).ok_or("no badge")?;
    check_eq!((ui.form.widget(new).map(|w| w.kind), ui.text(new).as_str()), (Some(Kind::Badge), "New"));
    Ok(())
}

fn ui_segments() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let names = |lines: &[&str]| lines.iter().map(|line| String::from(*line)).collect::<Vec<_>>();
    let mut form = Form::new(LIGHT);
    form.set_design(220, 100);
    // Three in 180 pixels: 10..70, 70..130, 130..190.
    let segments = form.add(Rect::new(10, 10, 180, 32), "", Kind::Segments { chosen: 0 });
    form.set_items(segments, names(&["One", "Two", "Three"]));
    let surface = Surface::new(220, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    // The first is chosen: a block in the accent color inside the frame; the others are not.
    check_eq!((form.value(segments), canvas.pixel(16, 16), canvas.pixel(100, 16), canvas.pixel(160, 16), canvas.pixel(100, 10)), (0, LIGHT.accent, LIGHT.control, LIGHT.control, LIGHT.border));
    // A click on the third chooses it; once more says nothing.
    check_eq!(form.pointer(150, 20, true), Some(Event::Chosen(segments, 2)));
    check_eq!((form.pointer(150, 20, false), form.pointer(150, 20, true), form.pointer(150, 20, false)), (None, None, None));
    form.draw(&canvas);
    check_eq!((canvas.pixel(16, 16), canvas.pixel(136, 16), form.focus()), (LIGHT.control, LIGHT.accent, Some(segments)));
    // Left and Right, and no further than the ends.
    check_eq!((form.key(Key::Right), form.key(Key::Left), form.key(Key::Left), form.key(Key::Left)), (None, Some(Event::Chosen(segments, 1)), Some(Event::Chosen(segments, 0)), None));
    // Set by the program: no event, and too large is the last.
    form.set_value(segments, 9);
    check_eq!(form.value(segments), 2);
    // Other choices: the first is chosen again.
    form.set_items(segments, names(&["A", "B"]));
    check_eq!((form.value(segments), form.pointer(120, 20, true)), (0, Some(Event::Chosen(segments, 1))));
    form.pointer(120, 20, false);
    // Switched off: no choosing. None at all, or no room: no trouble.
    form.set_enabled(segments, false);
    check_eq!((form.pointer(20, 20, true), form.pointer(20, 20, false), form.value(segments)), (None, None, 1));
    form.draw(&canvas);
    let empty = form.add(Rect::new(10, 50, 100, 32), "", Kind::Segments { chosen: 0 });
    let tiny = form.add(Rect::new(10, 90, 5, 4), "", Kind::Segments { chosen: 0 });
    form.set_items(tiny, names(&["a", "b", "c"]));
    check_eq!((form.pointer(20, 60, true), form.pointer(20, 60, false)), (None, None));
    form.set_value(empty, 3);
    form.pointer(11, 91, true);
    form.pointer(11, 91, false);
    form.draw(&canvas);
    // For apps: kind 25, its text a line for each, `a` the chosen one.
    let mut ui = AppUi::new();
    let sizes = ui.add(25, [0, 0, 180, 32], "S\nM\nL\n", 1, 0).ok_or("no segments")?;
    check_eq!((ui.form.widget(sizes).map(|w| w.kind), ui.text(sizes).as_str()), (Some(Kind::Segments { chosen: 1 }), "M"));
    check!(ui.set_text(sizes, "X\nY\n"));
    check_eq!(ui.text(sizes).as_str(), "X");
    // The gallery's set the level.
    let mut gallery = Gallery::new();
    check_eq!(gallery.form.value(gallery.levels), 1);
    gallery.event(Event::Chosen(gallery.levels, 2));
    check_eq!((gallery.form.value(gallery.slider), gallery.form.value(gallery.progress)), (100, 100));
    Ok(())
}

fn ui_secret() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    // What a field of 180 x 32 looks like with this text, secret or not.
    let drawn = |text: &str, secret: bool| {
        let mut form = Form::new(LIGHT);
        form.set_design(200, 100);
        let field = form.add(Rect::new(10, 10, 180, 32), text, Kind::Field { cursor: 0 });
        form.set_secret(field, secret);
        form.draw(&canvas);
        (10..42).flat_map(|y| (10..190).map(move |x| (x, y))).map(|(x, y)| canvas.pixel(x, y)).collect::<Vec<u32>>()
    };
    // A secret looks like as many stars, whatever it is; and not like itself.
    check!(drawn("honey", true) == drawn("*****", false));
    check!(drawn("honey", true) == drawn("wings", true));
    check!(drawn("honey", true) != drawn("honey", false));
    check!(drawn("honey", true) != drawn("honeys", true));
    check!(drawn("", true) == drawn("", false));
    // Typing and reading are as ever: the program gets what was typed.
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    let field = form.add(Rect::new(10, 10, 180, 32), "", Kind::Field { cursor: 0 });
    form.set_secret(field, true);
    form.take_dirty();
    form.pointer(20, 20, true);
    form.pointer(20, 20, false);
    check_eq!((form.key(Key::Char('b')), form.key(Key::Char('e')), form.key(Key::Char('x')), form.key(Key::Backspace)), (Some(Event::Edited(field)), Some(Event::Edited(field)), Some(Event::Edited(field)), Some(Event::Edited(field))));
    check_eq!(form.widget(field).map(|w| w.text.as_str()), Some("be"));
    check_eq!(form.key(Key::Enter), Some(Event::Submitted(field)));
    // Switching it is something to draw; saying the same again is not. Only a field can be secret.
    form.take_dirty();
    form.set_secret(field, true);
    check!(!form.take_dirty());
    form.set_secret(field, false);
    check!(form.take_dirty() && form.widget(field).is_some_and(|w| !w.secret));
    let label = form.add(Rect::new(10, 60, 100, 20), "words", Kind::Label);
    form.set_secret(label, true);
    form.set_secret(99, true);
    check!(form.widget(label).is_some_and(|w| !w.secret));
    // For apps: `ui_set` 7, for a field only.
    let mut ui = AppUi::new();
    let word = ui.add(8, [0, 0, 100, 32], "", 0, 0).ok_or("no field")?;
    let button = ui.add(2, [0, 40, 100, 32], "b", 0, 0).ok_or("no button")?;
    check!(ui.set(word, 7, 1) && ui.form.widget(word).is_some_and(|w| w.secret));
    check!(ui.set(word, 7, 0) && ui.form.widget(word).is_some_and(|w| !w.secret));
    check!(!ui.set(button, 7, 1) && !ui.set(99, 7, 1));
    // The gallery has one.
    let gallery = Gallery::new();
    check!(gallery.form.widget(gallery.secret).is_some_and(|w| w.secret));
    Ok(())
}

fn ui_hint() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT, MAX_TIP};
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    let field = form.add(Rect::new(10, 10, 180, 32), "", Kind::Field { cursor: 0 });
    // How many pixels inside the field have the color of text, and how many any other than the field's own.
    let look = |form: &mut Form| {
        form.draw(&canvas);
        let inside = (14..38).flat_map(|y| (16..184).map(move |x| (x, y))).map(|(x, y)| canvas.pixel(x, y));
        (inside.clone().filter(|color| *color == LIGHT.text).count(), inside.filter(|color| *color != LIGHT.control).count())
    };
    check_eq!(look(&mut form), (0, 0));
    // A hint: something in the empty field, and not in the color of what is typed.
    form.take_dirty();
    form.set_hint(field, "Name");
    check!(form.take_dirty());
    let (dark, hinted) = look(&mut form);
    check!(dark == 0 && hinted > 0);
    // With the keys in the field it stays (beside the cursor) until something is typed.
    form.pointer(20, 20, true);
    form.pointer(20, 20, false);
    check!(look(&mut form).0 == 0 && look(&mut form).1 > hinted);
    check_eq!(form.key(Key::Char('N')), Some(Event::Edited(field)));
    let (dark, _) = look(&mut form);
    check!(dark > 0);
    // What was typed is the text; the hint never is. Emptied again: the hint again.
    check_eq!(form.widget(field).map(|w| (w.text.as_str(), w.hint.as_str())), Some(("N", "Name")));
    form.key(Key::Backspace);
    check_eq!(look(&mut form).0, 0);
    // In a secret field the hint is words, not stars.
    form.key(Key::Tab);
    let plain = look(&mut form);
    form.set_secret(field, true);
    check_eq!(look(&mut form), plain);
    // 60 characters at most, no control characters; longer than the field: no trouble. Only a field has one.
    let long: String = core::iter::repeat_n('x', MAX_TIP + 30).collect();
    form.set_hint(field, &long);
    check_eq!(form.widget(field).map(|w| w.hint.len()), Some(MAX_TIP));
    form.draw(&canvas);
    check_eq!((canvas.pixel(195, 26), canvas.pixel(5, 26)), (LIGHT.surface, LIGHT.surface));
    form.set_hint(field, "a\nb");
    check_eq!(form.widget(field).map(|w| w.hint.as_str()), Some("ab"));
    let label = form.add(Rect::new(10, 60, 100, 20), "words", Kind::Label);
    form.set_hint(label, "no");
    form.set_hint(99, "no");
    check!(form.widget(label).is_some_and(|w| w.hint.is_empty()));
    // For apps: for a field only.
    let mut ui = AppUi::new();
    let word = ui.add(8, [0, 0, 100, 32], "", 0, 0).ok_or("no field")?;
    let button = ui.add(2, [0, 40, 100, 32], "b", 0, 0).ok_or("no button")?;
    check!(ui.set_hint(word, "Your name") && ui.form.widget(word).is_some_and(|w| w.hint == "Your name"));
    check!(!ui.set_hint(button, "no") && !ui.set_hint(99, "no"));
    check_eq!(ui.text(word).as_str(), "");
    Ok(())
}

fn ui_busy() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Form, Kind, BUSY_STEP, LIGHT};
    let surface = Surface::new(100, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(100, 100);
    // In 60 x 60 at 20, 20: dots of 10, their middles 25 from the middle (50, 50).
    // The top one is at 45..55, 20..30, the right one at 70..80, 45..55.
    let busy = form.add(Rect::new(20, 20, 60, 60), "", Kind::Busy);
    form.draw(&canvas);
    form.take_dirty();
    // At time 0 the light is on the top dot; the one after it (to the right, the
    // light comes to it last) is the palest, the one before it the next brightest.
    let (top, right, left) = (canvas.pixel(50, 25), canvas.pixel(75, 50), canvas.pixel(25, 50));
    check_eq!((top, canvas.pixel(50, 50), canvas.pixel(22, 22)), (LIGHT.accent, LIGHT.surface, LIGHT.surface));
    check!(right != LIGHT.surface && left != LIGHT.surface && right != top && left != top && right != left);
    // It says when the light moves on, and until then there is nothing to draw.
    check_eq!((form.tick(0), form.take_dirty()), (Some(BUSY_STEP), false));
    check_eq!((form.tick(BUSY_STEP - 1), form.take_dirty()), (Some(BUSY_STEP), false));
    // Two steps on the light is on the right dot, and the top one has faded.
    check_eq!((form.tick(2 * BUSY_STEP), form.take_dirty()), (Some(3 * BUSY_STEP), true));
    form.draw(&canvas);
    check_eq!(canvas.pixel(75, 50), LIGHT.accent);
    check!(canvas.pixel(50, 25) != LIGHT.accent && canvas.pixel(50, 25) != LIGHT.surface);
    // After eight steps it is where it was.
    form.tick(8 * BUSY_STEP);
    form.draw(&canvas);
    check_eq!((canvas.pixel(50, 25), canvas.pixel(75, 50), canvas.pixel(25, 50)), (top, right, left));
    // Nothing to click, Tab passes it by.
    let pressed = form.pointer(50, 25, true);
    check_eq!((pressed, form.pointer(50, 25, false), form.focus()), (None, None, None));
    // Out of sight it does not ask to be told the time; in sight again it does.
    form.take_dirty();
    form.set_visible(busy, false);
    check_eq!(form.tick(20 * BUSY_STEP), None);
    form.take_dirty();
    check_eq!((form.tick(30 * BUSY_STEP), form.take_dirty()), (None, false));
    form.set_visible(busy, true);
    check_eq!(form.tick(31 * BUSY_STEP + 5), Some(32 * BUSY_STEP));
    // A very late time, or no room: no trouble.
    form.tick(u64::MAX);
    form.add(Rect::new(0, 0, 5, 40), "", Kind::Busy);
    form.add(Rect::new(0, 0, 0, 0), "", Kind::Busy);
    form.draw(&canvas);
    // For apps: kind 26.
    let mut ui = AppUi::new();
    let sign = ui.add(26, [0, 0, 24, 24], "", 0, 0).ok_or("no busy sign")?;
    check_eq!(ui.form.widget(sign).map(|w| w.kind), Some(Kind::Busy));
    // The gallery's turns on its first page only.
    let mut gallery = Gallery::new();
    check!(gallery.form.tick(0).is_some() && gallery.form.widget(gallery.busy).is_some_and(|w| w.visible));
    gallery.form.set_value(gallery.tabs, 1);
    gallery.event(crate::ui::Event::Chosen(gallery.tabs, 1));
    check_eq!(gallery.form.tick(BUSY_STEP), None);
    Ok(())
}

fn ui_align() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Align, Form, Kind, LIGHT};
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    // Two letters (16 pixels) in a place of 160 from 20 on; a heading's are twice as large.
    let label = form.add(Rect::new(20, 10, 160, 20), "MM", Kind::Label);
    let heading = form.add(Rect::new(20, 40, 160, 40), "MM", Kind::Heading);
    // The columns in which there is ink, for the rows of a widget: the first and the one after the last.
    let ink = |form: &mut Form, rows: core::ops::Range<usize>| {
        canvas.fill_rect(Rect::new(0, 0, 200, 100), LIGHT.surface);
        form.draw(&canvas);
        let columns: Vec<usize> = (0..200).filter(|x| rows.clone().any(|y| canvas.pixel(*x, y) != LIGHT.surface)).collect();
        (columns.first().copied().unwrap_or(0), columns.last().map_or(0, |x| x + 1))
    };
    // At the left, as ever: within the first 16 (32) pixels of the place.
    let (from, to) = ink(&mut form, 10..30);
    check!(from >= 20 && to <= 36);
    let (left_from, left_to) = (from, to);
    // In the middle: the same letters 72 pixels further; at the right: 144.
    form.take_dirty();
    form.set_align(label, Align::Center);
    check!(form.take_dirty());
    check_eq!(ink(&mut form, 10..30), (left_from + 72, left_to + 72));
    form.set_align(label, Align::Right);
    check_eq!(ink(&mut form, 10..30), (left_from + 144, left_to + 144));
    check!(left_to + 144 <= 180);
    // A heading too: its 32 pixels end at the place's right edge.
    let (from, to) = ink(&mut form, 40..80);
    check!(from >= 20 && to <= 52);
    form.set_align(heading, Align::Right);
    check_eq!(ink(&mut form, 40..80), (from + 128, to + 128));
    // The same again is nothing to draw. Words longer than the place: what fits, inside it.
    form.take_dirty();
    form.set_align(heading, Align::Right);
    check!(!form.take_dirty());
    form.set_text(label, "a great many words that do not fit in here");
    let (from, to) = ink(&mut form, 10..30);
    check!(from >= 20 && to <= 180);
    // Other widgets place their own words.
    let button = form.add(Rect::new(20, 82, 60, 16), "b", Kind::Button { primary: false });
    form.set_align(button, Align::Right);
    form.set_align(99, Align::Right);
    check_eq!(form.widget(button).map(|w| w.align), Some(Align::Left));
    // For apps: `ui_set` 8 with 0, 1 or 2, for labels and headings.
    let mut ui = AppUi::new();
    let words = ui.add(0, [0, 0, 100, 20], "w", 0, 0).ok_or("no label")?;
    let title = ui.add(1, [0, 30, 100, 32], "t", 0, 0).ok_or("no heading")?;
    let press = ui.add(2, [0, 70, 100, 32], "b", 0, 0).ok_or("no button")?;
    check!(ui.set(words, 8, 2) && ui.set(title, 8, 1));
    check_eq!((ui.form.widget(words).map(|w| w.align), ui.form.widget(title).map(|w| w.align)), (Some(Align::Right), Some(Align::Center)));
    check!(ui.set(words, 8, 0) && ui.form.widget(words).is_some_and(|w| w.align == Align::Left));
    check!(!ui.set(words, 8, 3) && !ui.set(press, 8, 1) && !ui.set(99, 8, 1));
    Ok(())
}

fn ui_paragraph() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Form, Kind, LIGHT};
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let picture = |form: &mut Form| {
        canvas.fill_rect(Rect::new(0, 0, 200, 100), LIGHT.surface);
        form.draw(&canvas);
        (0..100).flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| canvas.pixel(x, y)).collect::<Vec<u32>>()
    };
    // A paragraph of this text in a place of this size looks like these labels, one under the other in rows of 18.
    let same = |text: &str, width: usize, height: usize, rows: &[&str]| {
        let mut paragraph = Form::new(LIGHT);
        paragraph.set_design(200, 100);
        paragraph.add(Rect::new(10, 10, width, height), text, Kind::Paragraph);
        let mut labels = Form::new(LIGHT);
        labels.set_design(200, 100);
        for (i, row) in rows.iter().enumerate() {
            labels.add(Rect::new(10, 10 + i * 18, width, 18), row, Kind::Label);
        }
        picture(&mut paragraph) == picture(&mut labels)
    };
    // Ten letters wide: a row ends after the last word that fits.
    check!(same("one two three four five", 80, 54, &["one two", "three", "four five"]));
    check!(!same("one two three four five", 80, 54, &["one two th", "ree four f", "ive"]));
    // Wider, fewer rows; a new line starts one; an empty line is an empty row.
    check!(same("one two three four five", 160, 54, &["one two three four", "five"]));
    check!(same("one\ntwo\n\nfour", 80, 80, &["one", "two", "", "four"]));
    // A word longer than a row is cut. Rows that have no room are left out.
    check!(same("abcdefghijklmno", 80, 54, &["abcdefghij", "klmno"]));
    check!(same("one two three four five", 80, 36, &["one two", "three"]));
    check!(same("one two three four five", 80, 17, &[]));
    // Nothing, or no room: no trouble.
    check!(same("", 80, 54, &[]));
    check!(same("words", 7, 54, &[]));
    check!(same("words", 0, 0, &[]));
    // Nothing to click, Tab passes it by; other text is something to draw.
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    let words = form.add(Rect::new(10, 10, 80, 54), "one two", Kind::Paragraph);
    let pressed = form.pointer(20, 20, true);
    check_eq!((pressed, form.pointer(20, 20, false), form.focus()), (None, None, None));
    form.take_dirty();
    form.set_text(words, "three");
    check!(form.take_dirty());
    // For apps: kind 27; its text may be long and have new lines.
    let mut ui = AppUi::new();
    let long: String = core::iter::repeat_n("word ", 100).collect();
    let about = ui.add(27, [0, 0, 300, 200], &long, 0, 0).ok_or("no paragraph")?;
    check_eq!(ui.form.widget(about).map(|w| (w.kind, w.text.len())), Some((Kind::Paragraph, 500)));
    check!(ui.set_text(about, "one\ntwo"));
    check_eq!(ui.text(about).as_str(), "one\ntwo");
    Ok(())
}

fn ui_double_click() -> TestResult {
    use crate::gallery::Gallery;
    use crate::gfx::Rect;
    use crate::ui::{Event, Form, LIGHT, DOUBLE_CLICK};
    let mut form = Form::new(LIGHT);
    form.set_design(200, 200);
    // Rows of 24 from 14 on: the first at 14..38, the second at 38..62.
    let list = form.add_list(Rect::new(10, 10, 180, 150), &["one", "two", "three"]);
    let other = form.add_list(Rect::new(10, 165, 180, 30), &["solo"]);
    let click = |form: &mut Form, y: usize, now: u64| {
        form.tick(now);
        let event = form.pointer(50, y, true);
        event.or(form.pointer(50, y, false))
    };
    // A click chooses; one more on the same line in time: the list is clicked.
    check_eq!(click(&mut form, 50, 1000), Some(Event::Chosen(list, 1)));
    check_eq!((click(&mut form, 50, 1000 + DOUBLE_CLICK), form.value(list)), (Some(Event::Clicked(list)), 1));
    // A third click is the first of a new pair, not a double click again.
    check_eq!(click(&mut form, 50, 1100 + DOUBLE_CLICK), None);
    check_eq!(click(&mut form, 50, 1200 + DOUBLE_CLICK), Some(Event::Clicked(list)));
    // Too late: only a click on the line that is chosen already.
    check_eq!(click(&mut form, 50, 5000), None);
    check_eq!(click(&mut form, 50, 5001 + DOUBLE_CLICK), None);
    // The second click was in time for the one before it, though.
    check_eq!(click(&mut form, 50, 5100 + DOUBLE_CLICK), Some(Event::Clicked(list)));
    // Two lines one after the other: each is chosen, none is wanted.
    check_eq!((click(&mut form, 20, 9000), click(&mut form, 50, 9010)), (Some(Event::Chosen(list, 0)), Some(Event::Chosen(list, 1))));
    // Nor a click in each of two lists, or one under the last line and one on it.
    check_eq!((click(&mut form, 175, 9020), click(&mut form, 50, 9030), click(&mut form, 175, 9040)), (None, None, None));
    // (The last click was in the other list: this one starts a pair, the next ends it.)
    check_eq!((click(&mut form, 50, 9050), click(&mut form, 50, 9060)), (None, Some(Event::Clicked(list))));
    check_eq!((click(&mut form, 50, 9070), click(&mut form, 120, 9080), click(&mut form, 50, 9090)), (None, None, None));
    // The first line of the first list by a click, the keys there: Enter says the same as a double click.
    form.key(Key::Up);
    check_eq!(form.key(Key::Enter), Some(Event::Clicked(list)));
    let _ = other;
    // The gallery says which line was wanted.
    let mut gallery = Gallery::new();
    gallery.form.set_value(gallery.list, 2);
    gallery.event(Event::Clicked(gallery.list));
    check_eq!(gallery.form.noticed(), Some("Opened: Switches"));
    Ok(())
}

fn ui_danger() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, DARK, LIGHT};
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let count = |color: u32| (0..100).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|(x, y)| canvas.pixel(*x, *y) == color).count();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    let plain = form.add(Rect::new(10, 10, 80, 32), "Delete", Kind::Button { primary: false });
    let main = form.add(Rect::new(10, 55, 80, 32), "Delete", Kind::Button { primary: true });
    form.draw(&canvas);
    check_eq!((count(LIGHT.danger), canvas.pixel(50, 10), canvas.pixel(50, 60)), (0, LIGHT.border, LIGHT.accent));
    // One that warns: its frame and its words are red, its inside as it was.
    form.take_dirty();
    form.set_danger(plain, true);
    check!(form.take_dirty());
    form.draw(&canvas);
    check_eq!((canvas.pixel(50, 10), canvas.pixel(50, 41), canvas.pixel(14, 26), canvas.pixel(50, 60)), (LIGHT.danger, LIGHT.danger, LIGHT.control, LIGHT.accent));
    check!((18..34).any(|y| (20..80).any(|x| canvas.pixel(x, y) == LIGHT.danger)));
    check!(!(18..34).any(|y| (20..80).any(|x| canvas.pixel(x, y) == LIGHT.text)));
    // The primary one: red all over, its words as on any primary button.
    form.set_danger(main, true);
    form.draw(&canvas);
    check_eq!((canvas.pixel(50, 60), canvas.pixel(14, 71), count(LIGHT.accent)), (LIGHT.danger, LIGHT.danger, 0));
    check!((63..79).any(|y| (20..80).any(|x| canvas.pixel(x, y) == LIGHT.accent_text)));
    // With the pointer on it a little red inside; it is clicked like any button.
    form.pointer(50, 26, false);
    form.draw(&canvas);
    let lit = canvas.pixel(14, 26);
    check!(lit != LIGHT.control && lit != LIGHT.control_hover && lit != LIGHT.danger);
    form.pointer(50, 26, true);
    check_eq!(form.pointer(50, 26, false), Some(Event::Clicked(plain)));
    // In the dark theme its own red. Switched off: paler. Back to plain again.
    form.pointer(150, 50, false);
    form.set_theme(DARK);
    form.draw(&canvas);
    check_eq!(canvas.pixel(50, 10), DARK.danger);
    form.set_theme(LIGHT);
    form.set_enabled(plain, false);
    form.draw(&canvas);
    check!(canvas.pixel(50, 10) != LIGHT.danger && canvas.pixel(50, 10) != LIGHT.border);
    form.set_enabled(plain, true);
    form.set_danger(plain, false);
    form.set_danger(main, false);
    form.draw(&canvas);
    check_eq!((count(LIGHT.danger), canvas.pixel(50, 10)), (0, LIGHT.border));
    // Only a button can warn.
    let label = form.add(Rect::new(100, 10, 80, 20), "words", Kind::Label);
    form.set_danger(label, true);
    form.set_danger(99, true);
    check!(form.widget(label).is_some_and(|w| !w.danger));
    // For apps: `ui_set` 9, for buttons only.
    let mut ui = AppUi::new();
    let delete = ui.add(2, [0, 0, 100, 32], "Delete", 0, 0).ok_or("no button")?;
    let words = ui.add(0, [0, 40, 100, 20], "w", 0, 0).ok_or("no label")?;
    check!(ui.set(delete, 9, 1) && ui.form.widget(delete).is_some_and(|w| w.danger));
    check!(ui.set(delete, 9, 0) && ui.form.widget(delete).is_some_and(|w| !w.danger));
    check!(!ui.set(words, 9, 1) && !ui.set(99, 9, 1));
    Ok(())
}

fn ui_rating() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let surface = Surface::new(300, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(300, 100);
    // Five stars of 16, one every 22 pixels from 10 on, their middles at 18, 40, 62, 84, 106 (and 26 down).
    let stars = form.add(Rect::new(10, 10, 120, 32), "", Kind::Rating { value: 2, max: 5 });
    form.draw(&canvas);
    check_eq!((canvas.pixel(18, 26), canvas.pixel(40, 26), canvas.pixel(62, 26), canvas.pixel(106, 26), canvas.pixel(128, 26)), (LIGHT.accent, LIGHT.accent, LIGHT.track, LIGHT.track, LIGHT.surface));
    let click = |form: &mut Form, x: usize| {
        let event = form.pointer(x, 26, true);
        event.or(form.pointer(x, 26, false))
    };
    // A click on the fourth lights four; on the first, one.
    check_eq!((click(&mut form, 84), form.value(stars)), (Some(Event::Changed(stars, 4)), 4));
    form.draw(&canvas);
    // (With the pointer on the rating the unlit stars are a little darker: they can be clicked.)
    check_eq!((canvas.pixel(84, 26), canvas.pixel(106, 26)), (LIGHT.accent, LIGHT.border));
    check_eq!(click(&mut form, 18), Some(Event::Changed(stars, 1)));
    // On the last lit one: it goes out. And lit again.
    check_eq!((click(&mut form, 18), form.value(stars)), (Some(Event::Changed(stars, 0)), 0));
    check_eq!(click(&mut form, 18), Some(Event::Changed(stars, 1)));
    // The room after a star belongs to it; beyond the last star there is nothing to click.
    check_eq!((click(&mut form, 53), click(&mut form, 125)), (Some(Event::Changed(stars, 2)), None));
    // The keys: Right and Left, Home and End, and no further than the ends.
    check_eq!(form.focus(), Some(stars));
    check_eq!((form.key(Key::Right), form.key(Key::End), form.key(Key::Right)), (Some(Event::Changed(stars, 3)), Some(Event::Changed(stars, 5)), None));
    check_eq!((form.key(Key::Left), form.key(Key::Home), form.key(Key::Left)), (Some(Event::Changed(stars, 4)), Some(Event::Changed(stars, 0)), None));
    // Set by the program: no more than there are stars.
    form.set_value(stars, 99);
    check_eq!(form.value(stars), 5);
    // Switched off: no click. A great many stars: ten show, and are there to click. No room: no trouble.
    form.set_enabled(stars, false);
    check_eq!((click(&mut form, 18), form.value(stars)), (None, 5));
    let many = form.add(Rect::new(10, 50, 280, 32), "", Kind::Rating { value: 0, max: 1000 });
    form.add(Rect::new(0, 0, 10, 8), "", Kind::Rating { value: 1, max: 3 });
    form.add(Rect::new(0, 0, 0, 0), "", Kind::Rating { value: 0, max: 0 });
    form.draw(&canvas);
    check_eq!((canvas.pixel(10 + 9 * 22 + 8, 66), canvas.pixel(10 + 10 * 22 + 8, 66)), (LIGHT.track, LIGHT.surface));
    let event = form.pointer(10 + 10 * 22 + 8, 66, true);
    check_eq!((event, form.pointer(10 + 9 * 22 + 8, 66, false)), (None, None));
    check_eq!(form.pointer(10 + 9 * 22 + 8, 66, true), Some(Event::Changed(many, 10)));
    form.pointer(10 + 9 * 22 + 8, 66, false);
    // For apps: kind 28, a lit of b, ten at most; a click is event 3.
    let mut ui = AppUi::new();
    let rating = ui.add(28, [0, 0, 120, 32], "", 7, 5).ok_or("no rating")?;
    let huge = ui.add(28, [0, 40, 120, 32], "", 50, 1000).ok_or("no rating")?;
    check_eq!((ui.form.widget(rating).map(|w| w.kind), ui.form.widget(huge).map(|w| w.kind)), (Some(Kind::Rating { value: 5, max: 5 }), Some(Kind::Rating { value: 10, max: 10 })));
    check!(ui.set(rating, 0, 2) && ui.form.value(rating) == 2);
    check_eq!(AppUi::code(Event::Changed(rating, 4)) >> 48, 3);
    // The gallery has three of five lit.
    let gallery = Gallery::new();
    check_eq!(gallery.form.widget(gallery.stars).map(|w| w.kind), Some(Kind::Rating { value: 3, max: 5 }));
    Ok(())
}

fn ui_toggle() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::symbols::Symbol;
    use crate::ui::{Event, Form, Kind, LIGHT};
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    let toggle = form.add(Rect::new(10, 10, 80, 32), "Grid", Kind::Toggle { on: false });
    let button = form.add(Rect::new(110, 10, 80, 32), "Grid", Kind::Button { primary: false });
    let main = form.add(Rect::new(110, 55, 80, 32), "Grid", Kind::Button { primary: true });
    // The pixels of a place of 80 x 32 from (x, y) on.
    let look = |form: &mut Form, x: usize, y: usize| {
        form.draw(&canvas);
        (0..32).flat_map(|dy| (0..80).map(move |dx| (dx, dy))).map(|(dx, dy)| canvas.pixel(x + dx, y + dy)).collect::<Vec<u32>>()
    };
    // Off it looks like any button.
    check!(look(&mut form, 10, 10) == look(&mut form, 110, 10));
    check_eq!(form.value(toggle), 0);
    // A click: on, and it stays so; it looks like the primary button now.
    form.pointer(50, 26, true);
    check_eq!((form.pointer(50, 26, false), form.value(toggle)), (Some(Event::Toggled(toggle, true)), 1));
    form.pointer(150, 95, false);
    check!(look(&mut form, 10, 10) == look(&mut form, 110, 55));
    check_eq!(canvas.pixel(14, 26), LIGHT.accent);
    // It has the keys: Space turns it off again, Enter on; set by the program there is no event.
    check_eq!((form.focus(), form.key(Key::Char(' ')), form.key(Key::Enter)), (Some(toggle), Some(Event::Toggled(toggle, false)), Some(Event::Toggled(toggle, true))));
    form.set_value(toggle, 0);
    check_eq!(form.value(toggle), 0);
    // Pressed and let go beside it: nothing. Switched off: nothing.
    form.pointer(50, 26, true);
    check_eq!((form.pointer(50, 80, false), form.value(toggle)), (None, 0));
    form.set_enabled(toggle, false);
    form.pointer(50, 26, true);
    check_eq!((form.pointer(50, 26, false), form.value(toggle)), (None, 0));
    // With a symbol alone, in a small place: no trouble.
    let star = form.add(Rect::new(10, 55, 40, 32), "", Kind::Toggle { on: true });
    form.set_icon(star, Some(Symbol::Star));
    form.add(Rect::new(0, 0, 0, 0), "x", Kind::Toggle { on: true });
    form.draw(&canvas);
    check_eq!(canvas.pixel(14, 71), LIGHT.accent);
    let _ = (button, main);
    // For apps: kind 29, a is on; a click is event 2.
    let mut ui = AppUi::new();
    let bold = ui.add(29, [0, 0, 60, 32], "Bold", 1, 0).ok_or("no toggle")?;
    check_eq!((ui.form.widget(bold).map(|w| w.kind), ui.text(bold).as_str()), (Some(Kind::Toggle { on: true }), "Bold"));
    check!(ui.set(bold, 0, 0) && ui.form.value(bold) == 0);
    check_eq!(AppUi::code(Event::Toggled(bold, true)) >> 48, 2);
    // The gallery's star is one, off at first.
    let gallery = Gallery::new();
    check_eq!(gallery.form.widget(gallery.favorite).map(|w| (w.kind, w.icon)), Some((Kind::Toggle { on: false }, Some(Symbol::Star))));
    Ok(())
}

fn ui_ink() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Form, Ink, Kind, DARK, LIGHT};
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    let label = form.add(Rect::new(10, 10, 180, 20), "Words", Kind::Label);
    let heading = form.add(Rect::new(10, 35, 180, 32), "Words", Kind::Heading);
    let paragraph = form.add(Rect::new(10, 75, 80, 40), "Words that go on", Kind::Paragraph);
    // The colors other than the window's own in some rows, and how many pixels have them.
    let colors = |form: &mut Form, rows: core::ops::Range<usize>| {
        let behind = form.theme.surface;
        canvas.fill_rect(Rect::new(0, 0, 200, 120), behind);
        form.draw(&canvas);
        let mut found: Vec<u32> = rows.clone().flat_map(|y| (0..200).map(move |x| (x, y))).map(|(x, y)| canvas.pixel(x, y)).filter(|color| *color != behind).collect();
        let count = found.len();
        found.sort_unstable();
        found.dedup();
        (found, count)
    };
    // As all text at first; then each in a color of its own, the same letters in the same places.
    let (plain, pixels) = colors(&mut form, 10..30);
    check_eq!(plain, vec![LIGHT.text]);
    form.take_dirty();
    form.set_ink(label, Ink::Muted);
    check!(form.take_dirty());
    check_eq!(colors(&mut form, 10..30), (vec![LIGHT.muted], pixels));
    form.set_ink(label, Ink::Accent);
    check_eq!(colors(&mut form, 10..30), (vec![LIGHT.accent], pixels));
    form.set_ink(label, Ink::Danger);
    check_eq!(colors(&mut form, 10..30), (vec![LIGHT.danger], pixels));
    form.set_ink(heading, Ink::Accent);
    form.set_ink(paragraph, Ink::Muted);
    check_eq!((colors(&mut form, 35..67).0, colors(&mut form, 75..115).0), (vec![LIGHT.accent], vec![LIGHT.muted]));
    // In the dark theme the dark theme's colors. Back to plain; the same again is nothing to draw.
    form.set_theme(DARK);
    check_eq!((colors(&mut form, 10..30).0, colors(&mut form, 75..115).0), (vec![DARK.danger], vec![DARK.muted]));
    form.set_theme(LIGHT);
    form.set_ink(label, Ink::Text);
    check_eq!(colors(&mut form, 10..30), (vec![LIGHT.text], pixels));
    form.take_dirty();
    form.set_ink(label, Ink::Text);
    check!(!form.take_dirty());
    // Other widgets color their own words.
    let button = form.add(Rect::new(100, 80, 80, 30), "b", Kind::Button { primary: false });
    form.set_ink(button, Ink::Danger);
    form.set_ink(99, Ink::Danger);
    check_eq!(form.widget(button).map(|w| w.ink), Some(Ink::Text));
    // For apps: `ui_set` 10 with 0 to 3, for labels, headings and paragraphs.
    let mut ui = AppUi::new();
    let words = ui.add(0, [0, 0, 100, 20], "w", 0, 0).ok_or("no label")?;
    let long = ui.add(27, [0, 30, 100, 40], "p", 0, 0).ok_or("no paragraph")?;
    let press = ui.add(2, [0, 80, 100, 32], "b", 0, 0).ok_or("no button")?;
    check!(ui.set(words, 10, 3) && ui.set(long, 10, 1));
    check_eq!((ui.form.widget(words).map(|w| w.ink), ui.form.widget(long).map(|w| w.ink)), (Some(Ink::Danger), Some(Ink::Muted)));
    check!(ui.set(words, 10, 0) && ui.form.widget(words).is_some_and(|w| w.ink == Ink::Text));
    check!(!ui.set(words, 10, 4) && !ui.set(press, 10, 1) && !ui.set(99, 10, 1));
    // The gallery's line of help is pale.
    let gallery = Gallery::new();
    check!((0..200).filter_map(|id| gallery.form.widget(id)).any(|w| w.ink == Ink::Muted && w.text.starts_with("Click and drag")));
    Ok(())
}

fn ui_trend() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let items = |numbers: &[&str]| numbers.iter().map(|number| String::from(*number)).collect::<Vec<_>>();
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    // In 101 x 60 at 10, 10: the points from x 12 to 108, the line from y 12 (the most) to 64 (the least).
    let trend = form.add(Rect::new(10, 10, 101, 60), "", Kind::Trend);
    // Where the line is in a column: its first and last row with the accent color (none: nothing).
    let at = |x: usize| {
        let rows: Vec<usize> = (0..100).filter(|y| canvas.pixel(x, *y) == LIGHT.accent).collect();
        rows.first().copied().zip(rows.last().copied())
    };
    let draw = |form: &mut Form| {
        canvas.fill_rect(Rect::new(0, 0, 200, 100), LIGHT.surface);
        form.draw(&canvas);
    };
    // Nothing to show: only the line it stands on, under it.
    draw(&mut form);
    check_eq!((at(60), canvas.pixel(60, 69), canvas.pixel(60, 40)), (None, LIGHT.border, LIGHT.surface));
    // From the least to the most: it rises from the bottom left to the top right, through the middle.
    form.set_items(trend, items(&["0", "10"]));
    check!(form.take_dirty());
    draw(&mut form);
    let (left, middle, right) = (at(14).ok_or("no line at the left")?, at(60).ok_or("no line in the middle")?, at(106).ok_or("no line at the right")?);
    check!(left.0 > 58 && left.1 <= 66 && right.0 >= 12 && right.1 < 20 && middle.0 > 30 && middle.1 < 46);
    // It is one line: no column between its ends is without it, and it never goes down again.
    let mut last = 100;
    for x in 12..=108 {
        let (top, _) = at(x).ok_or("a gap in the line")?;
        check!(top <= last);
        last = top;
    }
    check_eq!((at(5), at(115)), (None, None));
    // Up and down again: highest in the middle, as low at the right as at the left.
    form.set_items(trend, items(&["5", "50", "5"]));
    draw(&mut form);
    let (left, middle, right) = (at(14).ok_or("no left")?, at(60).ok_or("no middle")?, at(106).ok_or("no right")?);
    check!(middle.0 < 16 && left.0 > 56 && right.0 > 56);
    // All the same: a level line through the middle. One number: a dot. Not a number counts as nothing.
    form.set_items(trend, items(&["7", "7", "7"]));
    draw(&mut form);
    check_eq!((at(14).map(|rows| rows.0), at(60).map(|rows| rows.0)), (at(106).map(|rows| rows.0), at(106).map(|rows| rows.0)));
    check!(at(60).is_some_and(|rows| rows.0 > 30 && rows.1 < 46));
    form.set_items(trend, items(&["7"]));
    draw(&mut form);
    check!(at(60).is_none() && (104..=110).any(|x| at(x).is_some()));
    form.set_items(trend, items(&["many", "3", "", "18446744073709551615"]));
    draw(&mut form);
    check!(at(14).is_some_and(|rows| rows.0 > 58) && at(108).is_some_and(|rows| rows.0 < 14));
    // Nothing to click, Tab passes it by; no room: no trouble.
    let pressed = form.pointer(60, 40, true);
    check_eq!((pressed, form.pointer(60, 40, false), form.focus()), (None, None, None));
    let small = form.add(Rect::new(150, 10, 3, 3), "", Kind::Trend);
    form.set_items(small, items(&["1", "2", "3"]));
    let none = form.add(Rect::new(0, 0, 0, 0), "", Kind::Trend);
    form.set_items(none, items(&["1", "2"]));
    draw(&mut form);
    let _ = Event::Clicked(0);
    // For apps: kind 30, its text a number in each line; other text, another line.
    let mut ui = AppUi::new();
    let line = ui.add(30, [0, 0, 100, 40], "1\n5\n2\n", 0, 0).ok_or("no trend")?;
    check_eq!(ui.form.widget(line).map(|w| (w.kind, w.items.len())), Some((Kind::Trend, 3)));
    check!(ui.set_text(line, "4\n4\n"));
    check_eq!(ui.form.widget(line).map(|w| w.items.clone()), Some(items(&["4", "4"])));
    // The gallery's remembers the levels of its slider: one at first, one more with every change, 24 at most.
    let mut gallery = Gallery::new();
    check_eq!(gallery.form.widget(gallery.trend).map(|w| w.items.clone()), Some(items(&["50"])));
    gallery.event(Event::Changed(gallery.slider, 80));
    check_eq!(gallery.form.widget(gallery.trend).map(|w| w.items.clone()), Some(items(&["50", "80"])));
    for level in 0..40 {
        gallery.event(Event::Changed(gallery.slider, level));
    }
    check_eq!(gallery.form.widget(gallery.trend).map(|w| (w.items.len(), w.items.last().cloned())), Some((24, Some(String::from("39")))));
    Ok(())
}

fn ui_crumbs() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::font::GLYPH_WIDTH;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let items = |parts: &[&str]| parts.iter().map(|part| String::from(*part)).collect::<Vec<_>>();
    let surface = Surface::new(300, 60, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(300, 60);
    let crumbs = form.add(Rect::new(10, 10, 280, 20), "", Kind::Crumbs);
    form.set_items(crumbs, items(&["Hive", "Comb", "Cell"]));
    check!(form.take_dirty());
    // The colors of the letters in a stretch of columns (not the window's own).
    let colors = |form: &mut Form, from: usize, wide: usize| {
        canvas.fill_rect(Rect::new(0, 0, 300, 60), LIGHT.surface);
        form.draw(&canvas);
        let mut found: Vec<u32> = (10..30).flat_map(|y| (from..from + wide).map(move |x| (x, y))).map(|(x, y)| canvas.pixel(x, y)).filter(|color| *color != LIGHT.surface).collect();
        found.sort_unstable();
        found.dedup();
        found
    };
    // Each part as wide as its letters, three letters of room between two for the mark.
    let g = GLYPH_WIDTH;
    let (hive, mark, comb, cell) = (10, 10 + 4 * g, 10 + 7 * g, 10 + 14 * g);
    // The parts to go back to are in the accent color, where one is is plain text, the marks pale.
    check_eq!(colors(&mut form, hive, 4 * g), vec![LIGHT.accent]);
    check_eq!(colors(&mut form, mark, 3 * g), vec![LIGHT.muted]);
    check_eq!(colors(&mut form, comb, 4 * g), vec![LIGHT.accent]);
    check_eq!(colors(&mut form, cell, 4 * g), vec![LIGHT.text]);
    check_eq!(colors(&mut form, cell + 4 * g, 100), vec![]);
    // The pointer on a part: a line under it, and under no other.
    let under = |form: &mut Form, x: usize| {
        canvas.fill_rect(Rect::new(0, 0, 300, 60), LIGHT.surface);
        form.draw(&canvas);
        (10..30).filter(|y| (x..x + 4 * g).all(|x| canvas.pixel(x, *y) == LIGHT.accent)).count()
    };
    check_eq!((under(&mut form, hive), under(&mut form, comb)), (0, 0));
    form.pointer(comb + 4, 20, false);
    check_eq!((under(&mut form, hive), under(&mut form, comb), under(&mut form, cell)), (0, 1, 0));
    // A click on a part: chosen, by its place. The widget stays as it is: the program shows where one is now.
    check_eq!(form.pointer(comb + 4, 20, true), Some(Event::Chosen(crumbs, 1)));
    form.pointer(comb + 4, 20, false);
    check_eq!(form.pointer(hive + 4, 20, true), Some(Event::Chosen(crumbs, 0)));
    form.pointer(hive + 4, 20, false);
    check_eq!(form.widget(crumbs).map(|w| w.items.len()), Some(3));
    // Where one is, a mark, the room after the last: nothing; and no line under the last.
    for x in [cell + 4, mark + g, cell + 5 * g, 280] {
        check_eq!(form.pointer(x, 20, true), None);
        form.pointer(x, 20, false);
    }
    form.pointer(cell + 4, 20, false);
    check_eq!(under(&mut form, cell), 0);
    // Tab passes it by. Switched off: nothing.
    form.pointer(280, 55, false);
    form.key(Key::Tab);
    check_eq!(form.focus(), None);
    form.set_enabled(crumbs, false);
    check_eq!(form.pointer(hive + 4, 20, true), None);
    form.pointer(hive + 4, 20, false);
    form.set_enabled(crumbs, true);
    // Too long for its room: the first parts are left out, the last ones stay.
    form.set_items(crumbs, items(&["A very long name", "Another one", "Yet another", "End"]));
    // 16 + 3 + 11 + 3 + 11 + 3 + 3 letters do not fit in 280 pixels; without the first they do.
    check_eq!(colors(&mut form, 10, 11 * g), vec![LIGHT.accent]);
    check_eq!(form.pointer(10 + 4, 20, true), Some(Event::Chosen(crumbs, 1)));
    form.pointer(10 + 4, 20, false);
    // One part: where one is, nothing to click. None, or no room: no trouble.
    form.set_items(crumbs, items(&["Alone"]));
    check_eq!((colors(&mut form, 10, 5 * g), form.pointer(14, 20, true)), (vec![LIGHT.text], None));
    form.pointer(14, 20, false);
    form.set_items(crumbs, Vec::new());
    check_eq!(form.pointer(14, 20, true), None);
    form.pointer(14, 20, false);
    let small = form.add(Rect::new(0, 40, 5, 3), "", Kind::Crumbs);
    form.set_items(small, items(&["Much", "too", "long"]));
    form.draw(&canvas);
    // For apps: kind 31, its text a part in each line; a click is event 6 with the part's place.
    let mut ui = AppUi::new();
    let path = ui.add(31, [0, 0, 200, 20], "a\nb\nc", 0, 0).ok_or("no crumbs")?;
    check_eq!(ui.form.widget(path).map(|w| (w.kind, w.items.len())), Some((Kind::Crumbs, 3)));
    check!(ui.set_text(path, "a\nb"));
    check_eq!(ui.form.widget(path).map(|w| w.items.clone()), Some(items(&["a", "b"])));
    check_eq!((AppUi::code(Event::Chosen(path, 1)) >> 48, AppUi::code(Event::Chosen(path, 1)) & 0xFFFF), (6, 1));
    // The gallery's: a click on a part and the ones after it go; "Reset" brings them back.
    let mut gallery = Gallery::new();
    check_eq!(gallery.form.widget(gallery.crumbs).map(|w| w.items.len()), Some(4));
    gallery.event(Event::Chosen(gallery.crumbs, 1));
    check_eq!(gallery.form.widget(gallery.crumbs).map(|w| w.items.clone()), Some(items(&["Hive", "Comb"])));
    check!(gallery.form.noticed().is_some_and(|words| words.contains("Comb")));
    gallery.event(Event::Answered(1));
    check_eq!(gallery.form.widget(gallery.crumbs).map(|w| w.items.len()), Some(4));
    Ok(())
}

fn ui_avatar() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{avatar_color, initials, Form, Kind, AVATAR_COLORS, DARK, LIGHT};
    // The letters: the first of the first word and of the last, as capitals; one word, one letter.
    check_eq!((initials("Maya Bee").as_str(), initials("willy").as_str(), initials("  anna  maria   de wit ").as_str()), ("MB", "W", "AW"));
    check_eq!((initials("").as_str(), initials("   ").as_str(), initials("émile zola").as_str(), initials("42 bees").as_str()), ("", "", "ÉZ", "4B"));
    // The color: one of the list, the same for the same name, not the same for all.
    check!(AVATAR_COLORS.contains(&avatar_color("Maya Bee")) && avatar_color("Maya Bee") == avatar_color("Maya Bee"));
    let names = ["Maya Bee", "Willy", "Flip", "Cassandra", "Thekla", "Kurt", "Max", "Alexander"];
    check!(names.iter().any(|name| avatar_color(name) != avatar_color(names[0])));
    check!(AVATAR_COLORS.contains(&avatar_color("")));
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    // In a place of 60 x 40 the disc is 40 across, in the middle: from 20 to 60.
    let avatar = form.add(Rect::new(10, 10, 60, 40), "Maya Bee", Kind::Avatar);
    form.draw(&canvas);
    let color = avatar_color("Maya Bee");
    // Round: the color at the middle of each side, the window's own in the corners and beside the disc.
    check_eq!((canvas.pixel(21, 30), canvas.pixel(58, 30), canvas.pixel(40, 11), canvas.pixel(40, 48)), (color, color, color, color));
    check_eq!((canvas.pixel(21, 11), canvas.pixel(58, 48), canvas.pixel(12, 30), canvas.pixel(66, 30)), (LIGHT.surface, LIGHT.surface, LIGHT.surface, LIGHT.surface));
    // The letters are white, in the middle; the same in the dark theme (the disc has its own color).
    let white = |from: usize, to: usize| (22..38).flat_map(|y| (from..to).map(move |x| (x, y))).filter(|(x, y)| canvas.pixel(*x, *y) == 0xFFFFFF).count();
    check!(white(32, 40) > 8 && white(40, 48) > 8 && white(20, 30) == 0 && white(50, 60) == 0);
    form.set_theme(DARK);
    form.draw(&canvas);
    check_eq!((canvas.pixel(21, 30), canvas.pixel(12, 30)), (color, DARK.surface));
    check!(white(32, 40) > 8);
    form.set_theme(LIGHT);
    // Another name: other letters, and its own color.
    form.take_dirty();
    form.set_text(avatar, "Willy");
    check!(form.take_dirty());
    canvas.fill_rect(Rect::new(0, 0, 200, 100), LIGHT.surface);
    form.draw(&canvas);
    check_eq!(canvas.pixel(21, 30), avatar_color("Willy"));
    check!(white(36, 44) > 8 && white(22, 34) == 0);
    // Nothing to click, Tab passes it by. No name: a disc without letters. No room: no trouble.
    let pressed = form.pointer(40, 30, true);
    check_eq!((pressed, form.pointer(40, 30, false), form.focus()), (None, None, None));
    form.set_text(avatar, "");
    canvas.fill_rect(Rect::new(0, 0, 200, 100), LIGHT.surface);
    form.draw(&canvas);
    check_eq!((canvas.pixel(40, 30), white(20, 60)), (avatar_color(""), 0));
    form.add(Rect::new(100, 10, 6, 6), "Tiny One", Kind::Avatar);
    form.add(Rect::new(0, 0, 0, 0), "None", Kind::Avatar);
    form.draw(&canvas);
    // For apps: kind 32, its text the name.
    let mut ui = AppUi::new();
    let who = ui.add(32, [0, 0, 32, 32], "Flip", 0, 0).ok_or("no avatar")?;
    check_eq!((ui.form.widget(who).map(|w| w.kind), ui.text(who).as_str()), (Some(Kind::Avatar), "Flip"));
    check!(ui.set_text(who, "Kurt") && ui.text(who) == "Kurt");
    // The gallery has three.
    let gallery = Gallery::new();
    check_eq!((0..200).filter_map(|id| gallery.form.widget(id)).filter(|w| w.kind == Kind::Avatar).count(), 3);
    Ok(())
}

fn ui_meter() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT, METER_WARN};
    let surface = Surface::new(220, 60, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(220, 60);
    // 200 wide at 10, 10 and 20 high: the bar is 10 high in the middle, at 15..25.
    let meter = form.add(Rect::new(10, 10, 200, 20), "", Kind::Meter { value: 50, max: 100 });
    let look = |form: &mut Form, value: u32| {
        form.set_value(meter, value);
        canvas.fill_rect(Rect::new(0, 0, 220, 60), LIGHT.surface);
        form.draw(&canvas);
        (canvas.pixel(14, 20), canvas.pixel(205, 20))
    };
    // Half full: the accent color at the left, the track at the right; the filled part ends at the half.
    check_eq!(look(&mut form, 50), (LIGHT.accent, LIGHT.track));
    check_eq!((canvas.pixel(100, 20), canvas.pixel(118, 20), canvas.pixel(100, 12), canvas.pixel(100, 27)), (LIGHT.accent, LIGHT.track, LIGHT.surface, LIGHT.surface));
    // Three quarters and more: it warns. Nine tenths and more: red. Full: red to the end.
    check_eq!((look(&mut form, 74).0, look(&mut form, 75).0, look(&mut form, 89).0), (LIGHT.accent, METER_WARN, METER_WARN));
    check_eq!((look(&mut form, 90).0, look(&mut form, 100)), (LIGHT.danger, (LIGHT.danger, LIGHT.danger)));
    // Empty: only the track. More than the most is the most.
    check_eq!(look(&mut form, 0), (LIGHT.track, LIGHT.track));
    check_eq!((look(&mut form, 500), form.value(meter)), ((LIGHT.danger, LIGHT.danger), 100));
    // The same again: nothing to draw. Nothing to click, Tab passes it by.
    form.take_dirty();
    form.set_value(meter, 100);
    check!(!form.take_dirty());
    let pressed = form.pointer(100, 20, true);
    check_eq!((pressed, form.pointer(100, 20, false), form.focus()), (None, None, None));
    // Large numbers, a most of nothing, no room: no trouble.
    let large = form.add(Rect::new(10, 40, 100, 12), "", Kind::Meter { value: u32::MAX - 1, max: u32::MAX });
    form.add(Rect::new(120, 40, 50, 12), "", Kind::Meter { value: 0, max: 0 });
    form.add(Rect::new(180, 40, 3, 2), "", Kind::Meter { value: 1, max: 2 });
    form.draw(&canvas);
    check_eq!((canvas.pixel(14, 46), form.value(large)), (LIGHT.danger, u32::MAX - 1));
    // For apps: kind 33, a of b; `ui_set` 0 gives it another value.
    let mut ui = AppUi::new();
    let disk = ui.add(33, [0, 0, 100, 16], "", 80, 100).ok_or("no meter")?;
    check_eq!(ui.form.widget(disk).map(|w| w.kind), Some(Kind::Meter { value: 80, max: 100 }));
    check!(ui.set(disk, 0, 95) && ui.form.value(disk) == 95);
    // The gallery's tells how full the shelf of twelve jars is: 3 at first, with the stepper.
    let mut gallery = Gallery::new();
    check_eq!(gallery.form.widget(gallery.shelf).map(|w| w.kind), Some(Kind::Meter { value: 3, max: 12 }));
    gallery.form.set_value(gallery.jars, 11);
    gallery.event(Event::Changed(gallery.jars, 11));
    check_eq!(gallery.form.value(gallery.shelf), 11);
    gallery.event(Event::Answered(1));
    check_eq!(gallery.form.value(gallery.shelf), 3);
    Ok(())
}

fn ui_keys() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::font::GLYPH_WIDTH;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{key_names, Form, Kind, LIGHT};
    // The keys of a text: a plus joins keys pressed together, a space parts keys pressed one by one.
    let names = |text: &str| key_names(text).iter().map(|(name, joined)| format!("{}{name}", if *joined { "+" } else { " " })).collect::<String>();
    check_eq!((names("Ctrl+S").as_str(), names("Tab Space Esc").as_str(), names("Ctrl+Alt+Del  F1").as_str()), (" Ctrl+S", " Tab Space Esc", " Ctrl+Alt+Del F1"));
    // Nothing: no keys. A plus alone is the key with the plus; pluses with nothing between them are passed by.
    check_eq!((names("").as_str(), names("  ").as_str(), names("+").as_str(), names("Ctrl++").as_str(), names("+A++B+").as_str()), ("", "", " +", " Ctrl", " A+B"));
    let surface = Surface::new(240, 60, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(240, 60);
    let keys = form.add(Rect::new(10, 10, 220, 30), "Ctrl+S Esc", Kind::Keys);
    form.draw(&canvas);
    // Each key is a cap: 12 pixels wider than its letters, 24 high in the middle (13..37), with a line around it.
    let g = GLYPH_WIDTH;
    let (ctrl, plus, s, esc) = (10, 10 + 4 * g + 12, 10 + 4 * g + 12 + 16, 10 + 4 * g + 12 + 16 + g + 12 + 8);
    check_eq!((canvas.pixel(ctrl + 20, 13), canvas.pixel(ctrl + 3, 20), canvas.pixel(ctrl, 25)), (LIGHT.border, LIGHT.control, LIGHT.border));
    check_eq!((canvas.pixel(s + 3, 20), canvas.pixel(s + g + 11, 25), canvas.pixel(esc + 3, 20)), (LIGHT.control, LIGHT.border, LIGHT.control));
    // Round corners; under the cap a thicker edge, so it looks like a key.
    check_eq!((canvas.pixel(ctrl, 13), canvas.pixel(ctrl + 20, 36), canvas.pixel(ctrl + 20, 35), canvas.pixel(ctrl + 20, 34)), (LIGHT.surface, LIGHT.border, LIGHT.border, LIGHT.control));
    // Between two keys pressed together a plus, pale; between two pressed one by one only room.
    let inks = |from: usize, wide: usize| {
        let mut found: Vec<u32> = (13..37).flat_map(|y| (from..from + wide).map(move |x| (x, y))).map(|(x, y)| canvas.pixel(x, y)).filter(|color| *color != LIGHT.surface).collect();
        found.sort_unstable();
        found.dedup();
        found
    };
    check_eq!((inks(plus, 16), inks(s + g + 12, 8), inks(esc + 3 * g + 12, 60)), (vec![LIGHT.muted], vec![], vec![]));
    // The letters on a cap are plain text.
    check!(inks(ctrl + 6, 4 * g).contains(&LIGHT.text));
    // Nothing to click, Tab passes it by; other keys with `set_text`.
    let pressed = form.pointer(20, 25, true);
    check_eq!((pressed, form.pointer(20, 25, false), form.focus()), (None, None, None));
    form.take_dirty();
    form.set_text(keys, "F1");
    check!(form.take_dirty());
    canvas.fill_rect(Rect::new(0, 0, 240, 60), LIGHT.surface);
    form.draw(&canvas);
    check_eq!((canvas.pixel(13, 20), inks(10 + 2 * g + 12, 100)), (LIGHT.control, vec![]));
    // More keys than fit: the ones that do, whole. No keys, no room: no trouble.
    let narrow = form.add(Rect::new(10, 30, 60, 26), "Ctrl+Alt+Del", Kind::Keys);
    form.set_text(keys, "");
    form.add(Rect::new(100, 44, 4, 3), "Esc", Kind::Keys);
    canvas.fill_rect(Rect::new(0, 0, 240, 60), LIGHT.surface);
    form.draw(&canvas);
    check!((30..56).all(|y| (55..240).all(|x| canvas.pixel(x, y) == LIGHT.surface)) && canvas.pixel(13, 40) == LIGHT.control);
    // Not high enough for letters: nothing.
    form.add(Rect::new(120, 2, 100, 8), "Esc", Kind::Keys);
    form.draw(&canvas);
    check!((0..12).all(|y| (120..220).all(|x| canvas.pixel(x, y) == LIGHT.surface)));
    let _ = narrow;
    // For apps: kind 34, its text the keys.
    let mut ui = AppUi::new();
    let save = ui.add(34, [0, 0, 100, 24], "Ctrl+S", 0, 0).ok_or("no keys")?;
    check_eq!((ui.form.widget(save).map(|w| w.kind), ui.text(save).as_str()), (Some(Kind::Keys), "Ctrl+S"));
    // The gallery shows its own keys.
    let gallery = Gallery::new();
    check!((0..200).filter_map(|id| gallery.form.widget(id)).any(|w| w.kind == Kind::Keys && w.text == "Tab Space Esc"));
    Ok(())
}

fn ui_note() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gallery::Gallery;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{mix, Form, Ink, Kind, DARK, LIGHT, NOTE_TINT};
    let surface = Surface::new(240, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(240, 120);
    let note = form.add(Rect::new(10, 10, 220, 60), "Words to take note of, more than fit in one row of this box.", Kind::Note);
    let draw = |form: &mut Form| {
        canvas.fill_rect(Rect::new(0, 0, 240, 120), form.theme.surface);
        form.draw(&canvas);
    };
    // A box in a little of the accent color, with a bar of it at the left; round corners.
    draw(&mut form);
    let tint = mix(LIGHT.surface, LIGHT.accent, NOTE_TINT);
    check!(tint != LIGHT.surface && tint != LIGHT.accent);
    check_eq!((canvas.pixel(11, 40), canvas.pixel(13, 40), canvas.pixel(16, 40), canvas.pixel(225, 40)), (LIGHT.accent, LIGHT.accent, tint, tint));
    check_eq!((canvas.pixel(10, 10), canvas.pixel(229, 69), canvas.pixel(120, 10), canvas.pixel(120, 69), canvas.pixel(8, 40), canvas.pixel(231, 40)), (LIGHT.surface, LIGHT.surface, tint, tint, LIGHT.surface, LIGHT.surface));
    // The words in plain text, in rows inside the box: two of them here, none in its edges.
    let ink = |rows: core::ops::Range<usize>, columns: core::ops::Range<usize>| rows.flat_map(|y| columns.clone().map(move |x| (x, y))).filter(|(x, y)| canvas.pixel(*x, *y) == LIGHT.text).count();
    check!(ink(18..36, 24..220) > 100 && ink(36..54, 24..220) > 100);
    check_eq!((ink(10..18, 10..230), ink(10..70, 14..24), ink(10..70, 220..230)), (0, 0, 0));
    // Red for what went wrong, pale for what matters less; plain is the accent color again.
    form.take_dirty();
    form.set_ink(note, Ink::Danger);
    check!(form.take_dirty());
    draw(&mut form);
    check_eq!((canvas.pixel(11, 40), canvas.pixel(225, 40)), (LIGHT.danger, mix(LIGHT.surface, LIGHT.danger, NOTE_TINT)));
    form.set_ink(note, Ink::Muted);
    draw(&mut form);
    check_eq!((canvas.pixel(11, 40), canvas.pixel(225, 40)), (LIGHT.muted, mix(LIGHT.surface, LIGHT.muted, NOTE_TINT)));
    form.set_ink(note, Ink::Text);
    draw(&mut form);
    check_eq!(canvas.pixel(11, 40), LIGHT.accent);
    // In the dark theme a dark box.
    form.set_theme(DARK);
    draw(&mut form);
    check_eq!((canvas.pixel(11, 40), canvas.pixel(225, 40), canvas.pixel(8, 40)), (DARK.accent, mix(DARK.surface, DARK.accent, NOTE_TINT), DARK.surface));
    form.set_theme(LIGHT);
    // Nothing to click, Tab passes it by. Other words with `set_text`; rows that do not fit are left out.
    let pressed = form.pointer(100, 40, true);
    check_eq!((pressed, form.pointer(100, 40, false), form.focus()), (None, None, None));
    form.set_text(note, "One\ntwo\nthree\nfour\nfive\nsix");
    draw(&mut form);
    check_eq!((ink(64..120, 0..240), canvas.pixel(120, 69)), (0, tint));
    // No words: the box alone. No room: no trouble.
    form.set_text(note, "");
    draw(&mut form);
    check_eq!((ink(10..70, 10..230), canvas.pixel(225, 40)), (0, tint));
    form.add(Rect::new(10, 80, 12, 10), "Tiny", Kind::Note);
    form.add(Rect::new(0, 0, 0, 0), "None", Kind::Note);
    form.draw(&canvas);
    // For apps: kind 35, its text the words (long ones too); `ui_set` 10 colors it.
    let mut ui = AppUi::new();
    let long = "word ".repeat(40);
    let tip = ui.add(35, [0, 0, 200, 60], &long, 0, 0).ok_or("no note")?;
    check_eq!((ui.form.widget(tip).map(|w| w.kind), ui.text(tip).len()), (Some(Kind::Note), long.len()));
    check!(ui.set(tip, 10, 3) && ui.form.widget(tip).is_some_and(|w| w.ink == Ink::Danger) && !ui.set(tip, 10, 4));
    // The gallery has one.
    let gallery = Gallery::new();
    check!((0..200).filter_map(|id| gallery.form.widget(id)).any(|w| w.kind == Kind::Note));
    Ok(())
}

fn ui_chart() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Event, Form, Kind, LIGHT};
    let items = |lines: &[&str]| lines.iter().map(|line| String::from(*line)).collect::<Vec<_>>();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 120);
    let chart = form.add(Rect::new(10, 10, 180, 100), "", Kind::Chart);
    form.set_items(chart, items(&["a\t10", "b\t5", "c\t0"]));
    let surface = Surface::new(200, 120, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    // The floor at 90, 60 pixels for the highest; each bar 45 wide in its 60.
    // "a" is all of it (17..62, 30..90), "b" half (77..122, 60..90), "c" has none.
    check_eq!((canvas.pixel(40, 35), canvas.pixel(40, 88), canvas.pixel(14, 60), canvas.pixel(65, 60)), (LIGHT.accent, LIGHT.accent, LIGHT.surface, LIGHT.surface));
    check_eq!((canvas.pixel(100, 55), canvas.pixel(100, 65), canvas.pixel(100, 88)), (LIGHT.surface, LIGHT.accent, LIGHT.accent));
    check_eq!((canvas.pixel(160, 85), canvas.pixel(160, 90), canvas.pixel(12, 90)), (LIGHT.surface, LIGHT.border, LIGHT.border));
    // Nothing to click, and Tab passes it by.
    let event = form.pointer(40, 60, true);
    check_eq!((event, form.pointer(40, 60, false), form.focus()), (None, None, None));
    // Other bars: a small one beside a large one still shows (2 pixels).
    form.set_items(chart, items(&["big\t1000000", "small\t1"]));
    check!(form.take_dirty());
    canvas.fill_rect(Rect::new(0, 0, 200, 120), LIGHT.surface);
    form.draw(&canvas);
    check_eq!((canvas.pixel(145, 89), canvas.pixel(145, 87), canvas.pixel(55, 35)), (LIGHT.accent, LIGHT.surface, LIGHT.accent));
    // No number, not a number, very large ones, none at all, no room: no trouble.
    form.set_items(chart, items(&["only a name", "x\tmany", "y\t18446744073709551615", "z\t-3"]));
    form.draw(&canvas);
    form.set_items(chart, Vec::new());
    form.draw(&canvas);
    let small = form.add(Rect::new(0, 0, 2, 10), "", Kind::Chart);
    form.set_items(small, items(&["a\t1", "b\t2", "c\t3"]));
    form.draw(&canvas);
    let _ = Event::Clicked(0);
    // For apps: kind 22, its text a line for each bar; other text, other bars.
    let mut ui = AppUi::new();
    let bars = ui.add(22, [0, 0, 100, 60], "a\t1\nb\t2\n", 0, 0).ok_or("no chart")?;
    check_eq!(ui.form.widget(bars).map(|w| (w.kind, w.items.len())), Some((Kind::Chart, 2)));
    check!(ui.set_text(bars, "c\t3\n"));
    check_eq!(ui.form.widget(bars).map(|w| w.items.clone()), Some(items(&["c\t3"])));
    Ok(())
}

fn ui_gallery() -> TestResult {
    use crate::gallery::Gallery;
    use crate::ui::{Event, DARK, LIGHT};
    let mut g = Gallery::new();
    let (click_me, dark, enable, reset) = (g.click, g.dark, g.enable, g.reset);
    let middle = |g: &Gallery, id: usize| g.form.widget(id).map(|w| (w.rect.x + w.rect.width / 2, w.rect.y + w.rect.height / 2)).unwrap_or((0, 0));
    let click = |g: &mut Gallery, id: usize| {
        let (x, y) = middle(g, id);
        g.form.pointer(x, y, true);
        if let Some(event) = g.form.pointer(x, y, false) {
            g.event(event);
        }
    };
    let text = |g: &Gallery, id: usize| g.form.widget(id).map(|w| w.text.clone()).unwrap_or_default();
    click(&mut g, click_me);
    check_eq!(text(&g, g.count), "Clicked 1 time");
    click(&mut g, click_me);
    check_eq!(text(&g, g.count), "Clicked 2 times");
    // The slider moves the bar and the number beside it.
    g.event(Event::Changed(g.slider, 80));
    check_eq!((g.form.value(g.progress), text(&g, g.percent)), (80, String::from("80%")));
    click(&mut g, dark);
    check_eq!(g.form.theme, DARK);
    click(&mut g, dark);
    check_eq!(g.form.theme, LIGHT);
    // With its box off the slider stays where it is.
    click(&mut g, enable);
    let (x, y) = middle(&g, g.slider);
    check_eq!(g.form.pointer(x + 100, y, true), None);
    g.form.pointer(x + 100, y, false);
    check_eq!(g.form.value(g.slider), 80);
    // The second page: its widgets take the clicks now, the first page's none.
    let tabs = g.tabs;
    check_eq!(g.form.widget(g.field).map(|w| w.visible), Some(false));
    g.form.set_value(tabs, 1);
    g.event(Event::Chosen(tabs, 1));
    check_eq!((g.form.widget(g.field).map(|w| w.visible), g.form.widget(click_me).map(|w| w.visible)), (Some(true), Some(false)));
    // A line typed in the field becomes the last line of the list, and the chosen one.
    let field = g.field;
    click(&mut g, field);
    for key in [Key::Char('H'), Key::Char('i'), Key::Enter] {
        if let Some(event) = g.form.key(key) {
            g.event(event);
        }
    }
    let lines = crate::gallery::PARTS.len();
    check_eq!(g.form.widget(g.list).map(|w| w.items.len()), Some(lines + 1));
    check_eq!((g.form.value(g.list) as usize, text(&g, g.chosen), text(&g, g.field)), (lines, String::from("Chosen: Hi"), String::new()));
    g.event(Event::Submitted(g.field)); // an empty line adds nothing
    check_eq!(g.form.widget(g.list).map(|w| w.items.len()), Some(lines + 1));
    g.form.set_value(tabs, 0);
    g.event(Event::Chosen(tabs, 0));
    // Another accent color, in the light and in the dark theme.
    let (accent, honey) = (g.accent, crate::gallery::ACCENTS[2]);
    g.form.set_value(accent, 2);
    g.event(Event::Chosen(accent, 2));
    check_eq!(g.form.theme, crate::ui::Theme { accent: honey.1, ..LIGHT });
    click(&mut g, dark);
    check_eq!(g.form.theme, crate::ui::Theme { accent: honey.2, ..DARK });
    // Reset asks first: "Cancel" (Esc) changes nothing, "Reset" (Enter) does it.
    click(&mut g, reset);
    check!(g.form.popup());
    if let Some(event) = g.form.key(Key::Escape) {
        g.event(event);
    }
    check_eq!((g.form.popup(), g.clicks, g.form.value(g.slider)), (false, 2, 80));
    click(&mut g, reset);
    if let Some(event) = g.form.key(Key::Enter) {
        g.event(event);
    }
    check_eq!(g.form.theme, LIGHT);
    check_eq!((g.clicks, g.form.value(g.slider), text(&g, g.count)), (0, 50, String::from("Clicked 0 times")));
    check_eq!((g.form.widget(g.list).map(|w| w.items.len()), text(&g, g.chosen)), (Some(lines), String::from("Chosen: Buttons")));
    Ok(())
}

fn launcher_search() -> TestResult {
    use crate::launcher::{matches, PROGRAMS};
    check_eq!(matches("").len(), PROGRAMS.len()); // nothing typed: all, in order
    check_eq!(matches("")[0], 0);
    let name = |i: usize| PROGRAMS[i].0;
    check_eq!(matches("mon").iter().map(|&i| name(i)).collect::<Vec<_>>(), vec!["Monitor"]);
    check_eq!(matches("TERM").first().map(|&i| name(i)), Some("Terminal")); // any case
    // A name that starts with it comes before one that only mentions it.
    let found: Vec<&str> = matches("c").iter().map(|&i| name(i)).collect();
    check_eq!(found.first().copied(), Some("Camera"));
    check!(found.contains(&"Pictures")); // "pictures" has a c in it
    check!(matches("zzz").is_empty());
    Ok(())
}

fn timer_durations() -> TestResult {
    use crate::timer::{left_text, parse_duration};
    check_eq!(parse_duration("90"), Some(90_000));
    check_eq!(parse_duration("90s"), Some(90_000));
    check_eq!(parse_duration("5m"), Some(300_000));
    check_eq!(parse_duration("1h30m"), Some(5_400_000));
    check_eq!(parse_duration("2M30S"), Some(150_000));
    check_eq!(parse_duration("24h"), Some(86_400_000));
    for bad in ["", "0", "0s", "25h", "1m30", "m", "5x", "-5m", "1.5h", "99999999999999999999h"] {
        check_eq!(parse_duration(bad), None);
    }
    use crate::timer::{ms_until, parse_clock};
    check_eq!((parse_clock("07:30"), parse_clock("7:30"), parse_clock("23:59"), parse_clock("00:00")), (Some(450), Some(450), Some(1439), Some(0)));
    for bad in ["24:00", "7:60", "730", "7:3", ":30", "a:bc", "007:30"] {
        check_eq!(parse_clock(bad), None);
    }
    // 2026-11-20 06:00 UTC is 07:00 in Brussels (+60): 07:30 is half an hour away.
    let six_utc = 1795154400;
    check_eq!(ms_until(450, six_utc, 60), 1_800_000);
    check_eq!(ms_until(420, six_utc, 60), 86_400_000); // 07:00 is now: tomorrow
    check_eq!(ms_until(360, six_utc, 60), 23 * 3_600_000); // 06:00 is past: tomorrow
    check_eq!(ms_until(30, six_utc, -300), 23 * 3_600_000 + 30 * 60_000); // 01:00 in New York: 00:30 is tomorrow
    // Kept on disk: one line each; nonsense lines are skipped.
    use crate::timer::{decode, encode, restore_action, Restore};
    let saved = vec![(1_800_000_000u64, alloc::string::String::from("bake bread")), (1_800_000_100, alloc::string::String::new())];
    check_eq!(encode(&saved), "1800000000 bake bread\n1800000100 \n");
    check_eq!(decode(&encode(&saved)), saved);
    check_eq!(decode("x tea\n12\n\n-5 no\n7 a b c"), vec![(12, alloc::string::String::new()), (7, alloc::string::String::from("a b c"))]);
    check_eq!(encode(&[(5, alloc::string::String::from("line\nbreak"))]), "5 linebreak\n");
    // At boot: still to come, late (at most an hour), or forgotten.
    check_eq!(restore_action(1000, 940), Restore::Wait(60_000));
    check_eq!(restore_action(1000, 1000), Restore::Late);
    check_eq!(restore_action(1000, 1000 + 3600), Restore::Late);
    check_eq!(restore_action(1000, 1000 + 3601), Restore::Forget);
    // cal: November 2026 starts on a Sunday and has 30 days; today marked.
    let nov = crate::clock::month_text(2026, 11, Some(20));
    let lines: Vec<&str> = nov.lines().collect();
    check_eq!(lines[0].trim(), "November 2026");
    check_eq!(lines[1], " Mo  Tu  We  Th  Fr  Sa  Su");
    check_eq!(lines[2], "                          1"); // under "Su"
    check_eq!(lines[5], " 16  17  18  19 [20] 21  22");
    check_eq!(lines[7], " 30");
    check_eq!(lines.len(), 8);
    // February 2024 (a leap year) starts on a Thursday, ends on the 29th.
    let feb = crate::clock::month_text(2024, 2, None);
    check!(feb.lines().nth(2).is_some_and(|l| l.starts_with("              1   2"))); // under "Th"
    check!(feb.trim_end().ends_with("29") && !feb.contains("30") && !feb.contains('['));
    // On the desktop's clock.
    use crate::clock::timer_note;
    check_eq!(timer_note(240_000, "tea"), " · tea 4m");
    check_eq!(timer_note(1, ""), " · timer 1m");
    check_eq!(timer_note(5_400_000, "a very long message"), " · a very long 1h30");
    check_eq!((left_text(12_000), left_text(250_000), left_text(3_900_000), left_text(1)), (
        alloc::string::String::from("12s"),
        alloc::string::String::from("4m 10s"),
        alloc::string::String::from("1h 05m"),
        alloc::string::String::from("1s")
    ));
    Ok(())
}

fn eventlog_repeats() -> TestResult {
    use crate::eventlog::{Repeats, REPEAT_MS};
    let mut r = Repeats::new();
    check_eq!(r.check("uptime", "ok", 1000), Some(0)); // the first is written
    for i in 0..250 {
        check_eq!(r.check("uptime", "ok", 1200 + i * 200), None); // five a second: left out
    }
    check_eq!(r.check("ls", "ok", 70_000), Some(250)); // another command: written, with the count
    check_eq!(r.check("ls", "error", 70_100), Some(0)); // another outcome counts as different
    check_eq!(r.check("ls", "error", 70_200), None);
    check_eq!(r.check("ls", "error", 70_100 + REPEAT_MS), Some(1)); // a minute later: written again
    Ok(())
}

fn camera_pictures() -> TestResult {
    use crate::usb::Picture;
    use crate::webcam::{as_jpeg, mirror, pixels};
    use beenet::uvc::Kind;
    // YUY2: two pixels in four bytes; too few bytes is a damaged picture.
    let yuy = Picture { seq: 1, kind: Kind::Yuy2, width: 2, height: 1, data: vec![16, 128, 235, 128] };
    let mut img = pixels(&yuy).ok_or("no pixels")?;
    check_eq!(img.pixels, vec![0x000000, 0xFFFFFF]);
    mirror(&mut img);
    check_eq!(img.pixels, vec![0xFFFFFF, 0x000000]);
    check!(pixels(&Picture { data: vec![1, 2], ..yuy.clone() }).is_none());
    // Motion JPEG without Huffman tables (as cameras send it): shown, and
    // saved with the standard tables written in.
    let whole = beenet::jpeg::encode(16, 8, 90, |x, _| if x < 8 { 0xFF0000 } else { 0x0000FF });
    let mut bare = whole[..2].to_vec();
    let mut at = 2;
    while whole[at + 1] != 0xDA {
        let len = u16::from_be_bytes([whole[at + 2], whole[at + 3]]) as usize;
        if whole[at + 1] != 0xC4 {
            bare.extend_from_slice(&whole[at..at + 2 + len]);
        }
        at += 2 + len;
    }
    bare.extend_from_slice(&whole[at..]);
    let mjpeg = Picture { seq: 2, kind: Kind::Mjpeg, width: 16, height: 8, data: bare };
    let img = pixels(&mjpeg).ok_or("the camera JPEG did not decode")?;
    check_eq!((img.width, img.height), (16, 8));
    check!(img.pixels[0] >> 16 > 0xC0 && img.pixels[15] & 0xFF > 0xC0); // red left, blue right
    check_eq!(as_jpeg(&mjpeg, &img), whole);
    check!(pixels(&Picture { data: vec![0xFF, 0xD8, 0xFF], ..mjpeg }).is_none());
    Ok(())
}

fn usb_descriptors() -> TestResult {
    use crate::usb::{class_name, parse_config, HidInterface, Kind};
    // A keyboard as QEMU's describes itself: configuration, interface, HID, endpoint.
    let keyboard: &[u8] = &[
        9, 2, 34, 0, 1, 1, 0, 0xA0, 50, // configuration 1, 34 bytes in all
        9, 4, 0, 0, 1, 3, 1, 1, 0, // interface 0: HID, boot, keyboard
        9, 0x21, 0x11, 1, 0, 1, 0x22, 63, 0, // HID descriptor
        7, 5, 0x81, 3, 8, 0, 10, // endpoint 1 in, interrupt, 8 bytes, every 10 ms
    ];
    let config = parse_config(keyboard);
    check_eq!(config.value, 1);
    check_eq!(config.classes, vec![(3, 1, 1)]);
    let want = HidInterface { number: 0, kind: Kind::Keyboard, endpoint: 0x81, max_packet: 8, interval: 10 };
    check_eq!(config.interfaces, vec![want]);
    // A keyboard with a second interface (media keys, no boot protocol) and a mouse behind it.
    let mut combo = keyboard.to_vec();
    combo.extend_from_slice(&[9, 4, 1, 0, 1, 3, 0, 0, 0, 7, 5, 0x82, 3, 4, 0, 10]);
    combo.extend_from_slice(&[9, 4, 2, 0, 1, 3, 1, 2, 0, 7, 5, 0x03, 3, 4, 0, 10, 7, 5, 0x83, 2, 4, 0, 10, 7, 5, 0x84, 3, 4, 0, 7]);
    let config = parse_config(&combo);
    check_eq!(config.classes, vec![(3, 1, 1), (3, 0, 0), (3, 1, 2)]);
    check_eq!(config.interfaces.len(), 2);
    // Of the mouse's endpoints: not the outgoing one, not the bulk one.
    check_eq!(config.interfaces[1], HidInterface { number: 2, kind: Kind::Mouse, endpoint: 0x84, max_packet: 4, interval: 7 });
    // Cut short anywhere: no panic, and never more than the whole gives.
    for len in 0..combo.len() {
        let part = parse_config(&combo[..len]);
        check!(part.interfaces.len() <= 2 && part.classes.len() <= 3);
        check!(part.interfaces.iter().all(|i| config.interfaces.contains(i)));
    }
    check_eq!(parse_config(&combo[..33]).interfaces.len(), 0); // the endpoint is cut off
    // Lengths that lie.
    check_eq!(parse_config(&[9, 2, 9, 0, 1, 1, 0, 0, 0, 0, 4]).classes.len(), 0); // a descriptor of length 0
    check_eq!(parse_config(&[9, 2, 9, 0, 1, 1, 0, 0, 0, 1, 4]).classes.len(), 0); // length 1
    check_eq!(parse_config(&[9, 2, 9, 0, 1, 1, 0, 0, 0, 200, 4, 0, 0]).classes.len(), 0); // longer than the data
    check_eq!(parse_config(&[9, 4, 0, 0, 1, 3, 1, 1, 0]).value, 0); // not a configuration at all
    check_eq!(parse_config(&[2, 2]).value, 0);
    let mut zero_packet = keyboard.to_vec();
    zero_packet[31] = 0;
    check_eq!(parse_config(&zero_packet).interfaces.len(), 0); // an endpoint that carries nothing
    // A device that lists interfaces without end.
    let mut many = vec![9, 2, 9, 0, 1, 1, 0, 0, 0];
    for i in 0..200u8 {
        many.extend_from_slice(&[9, 4, i, 0, 1, 3, 1, 1, 0, 7, 5, 0x81, 3, 8, 0, 10]);
    }
    check!(parse_config(&many).classes.len() <= 16 && parse_config(&many).interfaces.len() <= 16);
    check_eq!((class_name(3, 1, 1), class_name(3, 1, 2), class_name(9, 0, 0), class_name(8, 6, 0x50)), ("keyboard", "mouse", "hub", "storage"));
    // A camera: alternate settings of its streaming interface are walked
    // past and counted once (a skipped step here once looped for ever).
    let camera: &[u8] = &[
        9, 2, 52, 0, 2, 1, 0, 0x80, 50, //
        9, 4, 0, 0, 1, 0x0E, 1, 0, 0, // video control
        9, 4, 1, 0, 0, 0x0E, 2, 0, 0, // video streaming, alt 0
        9, 4, 1, 1, 1, 0x0E, 2, 0, 0, // alt 1
        7, 5, 0x81, 5, 0x00, 0x14, 1, // isochronous, 3 x 1024 bytes
        9, 4, 2, 0, 0, 1, 1, 0, 0, // a microphone
    ];
    let config = parse_config(camera);
    check_eq!(config.classes, vec![(0x0E, 1, 0), (0x0E, 2, 0), (1, 1, 0)]);
    check!(config.interfaces.is_empty());
    check_eq!(class_name(0x0E, 1, 0), "camera");
    Ok(())
}

fn usbdisk_parts() -> TestResult {
    use crate::usbdisk::*;
    check_eq!(handle(3), "usb3");
    for good in ["backup", "a", "2024-photos", "work_2", "0123456789abcdef"] {
        check!(valid_name(good));
    }
    for bad in ["", "Backup", "my disk", "-x", "_x", "a/b", "..", "0123456789abcdefg", "caf\u{e9}", "a.b"] {
        check!(!valid_name(bad));
    }
    // The names travel in a sector of their own, one for each entry of
    // the table; anything else there is no name.
    let none: [Option<String>; 4] = [None, None, None, None];
    let names = [String::from("backup"), String::from("backup-2")];
    let label = label_encode(&names);
    check_eq!(label_decode(&label), [Some(String::from("backup")), Some(String::from("backup-2")), None, None]);
    check_eq!(label_decode(&[0u8; 512]), none);
    let mut bad = label;
    bad[16] = 200; // a length that lies: that name is none, the other stays
    check_eq!(label_decode(&bad), [None, Some(String::from("backup-2")), None, None]);
    let mut bad = label;
    bad[17] = b'/';
    check_eq!(label_decode(&bad)[0], None);
    let mut bad = label;
    bad[0] = b'X';
    check_eq!(label_decode(&bad), none);
    // The longest name with "-3" fits; a disk of b517 (one name) still reads.
    let long = part_names("0123456789abcdef", 3);
    check_eq!(long[2], "0123456789abcdef-3");
    check_eq!(label_decode(&label_encode(&long))[2], Some(long[2].clone()));
    let mut old = [0u8; 512];
    old[..8].copy_from_slice(b"BEEDISK1");
    old[8] = 6;
    old[9..15].copy_from_slice(b"backup");
    check_eq!(label_decode(&old), [Some(String::from("backup")), None, None, None]);
    old[8] = 17;
    check_eq!(label_decode(&old), none);
    check_eq!(part_names("a", 1), [String::from("a")]);
    check_eq!(part_names("a", 3), [String::from("a"), String::from("a-2"), String::from("a-3")]);
    // One partition for files over all of it, a megabyte in, in whole megabytes.
    let one = layout(2048 + 100_000, 1, 0).ok_or("no layout")?;
    check_eq!(one.parts, [(0x7F, 2048, 98_304)]);
    let sector = table(&one);
    check_eq!(beefs::find_beefs_partition(&sector), Some((2048, 98_304)));
    check_eq!(beefs::mbr_partitions(&sector).map(|p| p[1]), Some((0, 0, 0)));
    // Three for files and 64 MiB of memory at the end: nothing overlaps, nothing is past the end.
    let sectors = 1000 * 2048 + 77;
    let four = layout(sectors, 3, 64).ok_or("no layout")?;
    check_eq!(four.parts.len(), 4);
    check_eq!(four.files().count(), 3);
    check_eq!(four.parts[3], (crate::swap::PARTITION_TYPE, 1000 * 2048 - 64 * 2048, 64 * 2048));
    check!(four.parts.windows(2).all(|w| w[0].1 + w[0].2 <= w[1].1));
    check!(four.parts.iter().all(|p| p.1 % 2048 == 0 && p.2 % 2048 == 0 && p.1 + p.2 <= sectors));
    check_eq!(four.parts[0], (0x7F, 2048, 311 * 2048));
    let sector = table(&four);
    check_eq!(crate::swap::find_partition(&sector, sectors), Some((936 * 2048, 64 * 2048)));
    check_eq!(beefs::mbr_partitions(&sector).map(|p| p[2]), Some((0x7F, 2048 + 2 * 311 * 2048, 311 * 2048)));
    // What does not fit, or is not asked properly.
    check_eq!(layout(4095, 1, 0), None); // under a megabyte of room
    check_eq!(layout(100, 1, 0), None);
    check_eq!(layout(sectors, 0, 0), None);
    check_eq!(layout(sectors, 4, 0), None);
    check_eq!(layout(sectors, 1, 3), None); // swap needs 4 MiB
    check_eq!(layout(sectors, 1, 999), None);
    check_eq!(layout(sectors, 3, 997), None);
    check!(layout(sectors, 1, 998).is_some());
    check_eq!(layout(sectors, 1, u64::MAX), None);
    // BeeFS and the table count in 32 bits: 2 TiB of a larger disk.
    let huge = layout(1 << 40, 1, 0).ok_or("no layout")?;
    check_eq!(huge.parts[0].1 + huge.parts[0].2, (u32::MAX as u64) / 2048 * 2048);
    check_eq!(free_name("usb1", |_| false), Some(String::from("usb1")));
    check_eq!(free_name("usb1", |n| n == "usb1" || n == "usb1-2"), Some(String::from("usb1-3")));
    check_eq!(free_name("usb1", |_| true), None);
    // The disks left alone: one per line, no doubles, the oldest go first.
    let list = known_add("", "046d:c34b:S1:1000");
    check_eq!(list, "046d:c34b:S1:1000\n");
    check!(known_has(&list, "046d:c34b:S1:1000") && !known_has(&list, "046d:c34b:S1:100") && !known_has(&list, ""));
    let list = known_add(&known_add(&list, "b"), "046d:c34b:S1:1000");
    check_eq!(list, "b\n046d:c34b:S1:1000\n");
    check_eq!(known_add(&list, ""), list);
    check_eq!(known_add(&list, "two\nlines"), list);
    check_eq!(known_remove(&list, "b"), "046d:c34b:S1:1000\n");
    check_eq!(known_remove(&list, "nothing"), list);
    let mut long = String::new();
    for n in 0..100 {
        long = known_add(&long, &format!("disk{n}"));
    }
    check_eq!(long.lines().count(), 64);
    check!(known_has(&long, "disk99") && !known_has(&long, "disk35") && known_has(&long, "disk36"));
    Ok(())
}

fn diskui_pages() -> TestResult {
    use crate::diskui::{bar, memory_steps, Act, Ready, Setup};
    use crate::input::Key;
    use crate::ui::Event;
    use crate::usbdisk::{State, View};
    // Memory extension in steps: half the disk at most, a GiB a step on a large one.
    check_eq!(memory_steps(64 * 2048), (4, 8));
    check_eq!(memory_steps(256 * 2048), (8, 16));
    check_eq!(memory_steps(931 * 1024 * 2048), (1024, 64));
    check_eq!(memory_steps(6 * 2048), (4, 0));
    check_eq!(memory_steps(0), (4, 0));
    // The bar: every part shows, however small; the gap has the window's color.
    let pixels = bar(&[(1_000_000, 0x111111), (1, 0x222222), (500_000, 0x333333)], 200, 10, 0xFFFFFF);
    check_eq!(pixels.len(), 2000);
    let row = &pixels[5 * 200..6 * 200];
    check_eq!(row.iter().filter(|p| **p == 0x222222).count(), 6);
    check_eq!(row.iter().filter(|p| **p == 0xFFFFFF).count(), 4);
    check!(row[0] == 0x111111 && row[199] == 0x333333);
    check!(row.iter().filter(|p| **p == 0x111111).count() > row.iter().filter(|p| **p == 0x333333).count());
    check_eq!(pixels[0], 0xFFFFFF); // a round corner
    check!(bar(&[], 200, 10, 7).iter().all(|p| *p == 7));
    check!(bar(&[(0, 1)], 200, 10, 7).iter().all(|p| *p == 7));
    check!(bar(&[(1, 1), (1, 2)], 10, 10, 7).iter().all(|p| *p == 7));
    // The set-up page of a disk with something on it: nothing is asked
    // for before the box is ticked and the name is a name.
    let mut view = View {
        uid: 1,
        port: 3,
        model: String::from("Stick"),
        sectors: 256 * 2048,
        state: State::New(String::from("partitions of another system")),
        parts: Vec::new(),
        memory_mib: None,
        memory_on: false,
        memory_elsewhere: false,
        empty: false,
    };
    let mut setup = Setup::new(&view);
    check_eq!(setup.choice(), (String::from("usb3"), 1, 0));
    check!(!setup.ready());
    check_eq!(setup.event(Event::Clicked(setup.format)), Act::Nothing);
    check!(!setup.form.popup());
    let agree = setup.agree.ok_or("no box to tick")?;
    setup.form.set_value(agree, 1);
    check!(setup.ready());
    setup.form.set_value(setup.files, 3);
    setup.form.set_value(setup.memory, 2);
    setup.form.set_text(setup.name, " Photos ");
    check_eq!(setup.choice(), (String::from("photos"), 3, 16));
    // The legend names what will be made.
    check_eq!(setup.event(Event::Edited(setup.name)), Act::Nothing);
    let legend = setup.form.widget(setup.legend).map(|w| w.text.clone()).unwrap_or_default();
    check!(legend.contains("photos-3") && legend.contains("memory 16 MiB"));
    // "Format" asks first; only "Erase and format" (the second button) does it.
    check_eq!(setup.event(Event::Clicked(setup.format)), Act::Nothing);
    check!(setup.form.popup());
    check_eq!(setup.form.key(Key::Escape), Some(Event::Answered(0)));
    check_eq!(setup.event(Event::Answered(0)), Act::Nothing);
    check_eq!(setup.event(Event::Answered(1)), Act::Format { name: String::from("photos"), files: 3, memory_mib: 16 });
    setup.form.set_text(setup.name, "my disk");
    check!(!setup.ready());
    check_eq!(setup.event(Event::Clicked(setup.format)), Act::Nothing);
    check_eq!(setup.event(Event::Clicked(setup.leave)), Act::Leave);
    // An empty disk has no box to tick.
    view.empty = true;
    let setup = Setup::new(&view);
    check!(setup.agree.is_none() && setup.ready());
    // A disk in use: its files, its memory extension.
    view.state = State::Mounted(alloc::vec![String::from("photos")]);
    view.parts = alloc::vec![(String::from("photos"), beefs::FsStats { block_size: 512, total_blocks: 1000, free_blocks: 400, total_inodes: 10, free_inodes: 9 })];
    view.memory_mib = Some(16);
    let mut ready = Ready::new(&view);
    check_eq!(ready.event(Event::Clicked(ready.open)), Act::Open(String::from("/disks/photos")));
    check_eq!(ready.event(Event::Clicked(ready.eject)), Act::Eject);
    check_eq!(ready.event(Event::Clicked(ready.close)), Act::Close);
    let switch = ready.memory.ok_or("no switch")?;
    check_eq!(ready.event(Event::Toggled(switch, true)), Act::Memory(true));
    view.memory_mib = None;
    check!(Ready::new(&view).memory.is_none());
    Ok(())
}

fn usbdisk_format_and_paths() -> TestResult {
    use crate::storage::{disk_dir, disk_route};
    use crate::usbdisk::{format_blocks, format_device, label_decode, layout, part_names, PART_START};
    use alloc::rc::Rc;
    use beefs::Partition;
    use core::cell::RefCell;

    /// A disk in memory that can be handed out twice, as a USB disk can.
    #[derive(Clone)]
    struct Shared(Rc<RefCell<RamDisk>>, Rc<RefCell<(u32, u32)>>);
    impl BlockDevice for Shared {
        fn block_count(&self) -> u64 {
            self.0.borrow().block_count()
        }
        fn read_block(&mut self, index: u64, buf: &mut beefs::Block) -> Result<(), beefs::FsError> {
            self.0.borrow_mut().read_block(index, buf)
        }
        fn write_block(&mut self, index: u64, buf: &beefs::Block) -> Result<(), beefs::FsError> {
            self.1.borrow_mut().0 += 1;
            self.0.borrow_mut().write_block(index, buf)
        }
        fn write_blocks(&mut self, first: u64, bufs: &[beefs::Block]) -> Result<(), beefs::FsError> {
            self.1.borrow_mut().1 += 1;
            self.0.borrow_mut().write_blocks(first, bufs)
        }
    }
    let counts = Rc::new(RefCell::new((0, 0)));
    let mut disk = Shared(Rc::new(RefCell::new(RamDisk::new(3 * 1024 * 1024))), counts.clone());
    // Somebody's old partition table: gone afterwards.
    let mut old = [0xEEu8; 512];
    (old[510], old[511]) = (0x55, 0xAA);
    check!(disk.write_block(0, &old).is_ok());
    *counts.borrow_mut() = (0, 0);
    let mut steps = Vec::new();
    let names = [String::from("backup")];
    let one = layout(3 * 2048, 1, 0).ok_or("no layout")?;
    check!(format_device(disk.clone(), &names, &one, |percent| steps.push(percent)).is_ok());
    check_eq!(steps.last().copied(), Some(100));
    check!(steps.windows(2).all(|w| w[0] < w[1]));
    // The tables went to the disk in runs, not block by block.
    let (single, runs) = *counts.borrow();
    check!(runs >= 1 && (single as u64) < format_blocks(4096) && single <= 12);
    let mut sector = [0u8; 512];
    check!(disk.read_block(1, &mut sector).is_ok());
    check_eq!(label_decode(&sector)[0], Some(String::from("backup")));
    let (part, partitioned) = Partition::beefs_or_whole(disk.clone()).map_err(|_| "no partition")?;
    check!(partitioned && part.start() == PART_START && part.block_count() == 3 * 2048 - PART_START);
    let mut fs = FileSystem::mount(part).map_err(|_| "it does not mount")?;
    check!(fs.write_file("/hello.txt", b"hi").is_ok());
    check_eq!(fs.read_file("/hello.txt").ok(), Some(b"hi".to_vec()));
    drop(fs);
    // Again, as two disks for files and 4 MiB of memory: each mounts and
    // keeps its own files; the memory's sectors are not written to.
    let mut big = Shared(Rc::new(RefCell::new(RamDisk::new(9 * 1024 * 1024))), counts.clone());
    let mark = [0xA5u8; 512];
    check!(big.write_block(5 * 2048, &mark).is_ok() && big.write_block(9 * 2048 - 1, &mark).is_ok());
    let two = layout(9 * 2048, 2, 4).ok_or("no layout")?;
    check_eq!(two.parts, [(0x7F, 2048, 2 * 2048), (0x7F, 3 * 2048, 2 * 2048), (crate::swap::PARTITION_TYPE, 5 * 2048, 4 * 2048)]);
    let names = part_names("work", 2);
    steps.clear();
    check!(format_device(big.clone(), &names, &two, |percent| steps.push(percent)).is_ok());
    check_eq!(steps.last().copied(), Some(100));
    check!(steps.windows(2).all(|w| w[0] < w[1]));
    check!(big.read_block(1, &mut sector).is_ok());
    check_eq!(label_decode(&sector), [Some(String::from("work")), Some(String::from("work-2")), None, None]);
    check!(big.read_block(0, &mut sector).is_ok());
    check_eq!(crate::swap::find_partition(&sector, 9 * 2048), Some((5 * 2048, 4 * 2048)));
    for (n, (first, len)) in two.files().enumerate() {
        let part = Partition::new(big.clone(), first, len).map_err(|_| "no partition")?;
        let mut fs = FileSystem::mount(part).map_err(|_| "a partition does not mount")?;
        check!(fs.write_file("/which.txt", &[b'0' + n as u8]).is_ok());
    }
    for (n, (first, len)) in two.files().enumerate() {
        let part = Partition::new(big.clone(), first, len).map_err(|_| "no partition")?;
        let mut fs = FileSystem::mount(part).map_err(|_| "a partition does not mount")?;
        check_eq!(fs.read_file("/which.txt").ok(), Some(alloc::vec![b'0' + n as u8]));
    }
    check!(big.read_block(5 * 2048, &mut sector).is_ok() && sector == mark);
    check!(big.read_block(9 * 2048 - 1, &mut sector).is_ok() && sector == mark);
    // A layout for a larger disk, or names that do not match it: refused
    // before anything is written.
    let mut tiny = Shared(Rc::new(RefCell::new(RamDisk::new(1024 * 1024 + 4096))), counts.clone());
    check!(tiny.write_block(0, &old).is_ok());
    check_eq!(format_device(tiny.clone(), &names[..1], &one, |_| {}), Err(beefs::FsError::DeviceTooSmall));
    check_eq!(format_device(big.clone(), &names[..1], &two, |_| {}), Err(beefs::FsError::DeviceTooSmall));
    check!(tiny.read_block(0, &mut sector).is_ok() && sector == old);
    // Paths: what is under /disks/NAME is on that disk.
    check_eq!(disk_dir("backup"), "/disks/backup");
    check_eq!(disk_route("/disks/backup"), Some((String::from("backup"), String::from("/"))));
    check_eq!(disk_route("/disks/backup/a/b.txt"), Some((String::from("backup"), String::from("/a/b.txt"))));
    check_eq!(disk_route("/disks/backup/a/../../other/x"), Some((String::from("other"), String::from("/x"))));
    check_eq!(disk_route("/disks/backup/.."), None);
    check_eq!(disk_route("/disks"), None);
    check_eq!(disk_route("/disks/"), None);
    check_eq!(disk_route("/diskspace/x"), None);
    check_eq!(disk_route("/data/disks/x"), None);
    Ok(())
}

fn usb_reports() -> TestResult {
    use crate::usb::{keyboard_changes, mouse_report, repeat_key, usage_to_scancode};
    // USB key numbers -> the scancodes of the PS/2 keyboard.
    check_eq!(usage_to_scancode(0x04), Some((false, 0x1E))); // a
    check_eq!(usage_to_scancode(0x1D), Some((false, 0x2C))); // z
    check_eq!(usage_to_scancode(0x1E), Some((false, 0x02))); // 1
    check_eq!(usage_to_scancode(0x27), Some((false, 0x0B))); // 0
    check_eq!(usage_to_scancode(0x28), Some((false, 0x1C))); // Enter
    check_eq!(usage_to_scancode(0x2C), Some((false, 0x39))); // Space
    check_eq!(usage_to_scancode(0x38), Some((false, 0x35))); // /
    check_eq!(usage_to_scancode(0x3A), Some((false, 0x3B))); // F1
    check_eq!(usage_to_scancode(0x52), Some((true, 0x48))); // Up
    check_eq!(usage_to_scancode(0x4C), Some((true, 0x53))); // Delete
    check_eq!(usage_to_scancode(0x64), Some((false, 0x56))); // the key next to left Shift
    check_eq!((usage_to_scancode(0), usage_to_scancode(1), usage_to_scancode(0xFF)), (None, None, None));
    check!((0..=255u8).filter_map(usage_to_scancode).all(|(_, code)| code > 0 && code < 0x80));
    // Press a, add Shift, let go of a, let go of Shift.
    let none = [0u8; 8];
    let a = [0, 0, 0x04, 0, 0, 0, 0, 0];
    let shift_a = [0x02, 0, 0x04, 0, 0, 0, 0, 0];
    let shift = [0x02, 0, 0, 0, 0, 0, 0, 0];
    check_eq!(keyboard_changes(&none, &a), vec![0x1E]);
    check_eq!(keyboard_changes(&a, &shift_a), vec![0x2A]);
    check_eq!(keyboard_changes(&shift_a, &shift), vec![0x9E]);
    check_eq!(keyboard_changes(&shift, &none), vec![0xAA]);
    check_eq!(keyboard_changes(&a, &a), Vec::<u8>::new());
    // Two keys, in any place of the report; releases come before presses.
    let ab = [0, 0, 0x04, 0x05, 0, 0, 0, 0];
    let ba = [0, 0, 0x05, 0x04, 0, 0, 0, 0];
    let bc = [0, 0, 0x05, 0x06, 0, 0, 0, 0];
    check_eq!(keyboard_changes(&ab, &ba), Vec::<u8>::new());
    check_eq!(keyboard_changes(&ab, &bc), vec![0x9E, 0x2E]);
    // Keys with a prefix: right Alt (AltGr) and the arrow keys.
    check_eq!(keyboard_changes(&none, &[0x40, 0, 0x52, 0, 0, 0, 0, 0]), vec![0xE0, 0x38, 0xE0, 0x48]);
    check_eq!(keyboard_changes(&[0x40, 0, 0x52, 0, 0, 0, 0, 0], &none), vec![0xE0, 0xB8, 0xE0, 0xC8]);
    // "Too many keys" and unknown keys change nothing.
    check_eq!(keyboard_changes(&a, &[0, 0, 1, 1, 1, 1, 1, 1]), Vec::<u8>::new());
    check_eq!(keyboard_changes(&none, &[0, 0, 0xF0, 0, 0, 0, 0, 0]), Vec::<u8>::new());
    // The key that repeats: the newest one; modifiers alone do not repeat.
    check_eq!((repeat_key(&none), repeat_key(&shift), repeat_key(&a), repeat_key(&ab)), (None, None, Some(0x04), Some(0x05)));
    // Mouse: buttons, right, down; movement is signed.
    check_eq!(mouse_report(&[1, 5, 0xFB]), Some((1, 5, -5)));
    check_eq!(mouse_report(&[0xFF, 0x80, 0x7F, 9, 9]), Some((7, -128, 127)));
    check_eq!((mouse_report(&[]), mouse_report(&[1, 2])), (None, None));
    Ok(())
}

fn xhci_rings() -> TestResult {
    use crate::xhci::{control_trbs, default_max_packet, endpoint_interval, is_xhci, port_write, IsoRing, Ring, Trb, RING_TRBS};
    check!(is_xhci(0x0C, 0x03, 0x30) && !is_xhci(0x0C, 0x03, 0x20) && !is_xhci(0x0C, 0x05, 0x30));
    // A ring: each TRB gets the cycle bit; the last place links back and flips it.
    let mut ring = Ring::new().ok_or("no page for a ring")?;
    check_eq!(ring.addr() % 4096, 0);
    check!(ring.addr() < 1 << 32);
    let first = ring.push(Trb::new(9, 0x1122_3344_5566_7788, 0xABCD, 1 << 5));
    check_eq!(first, ring.addr());
    check_eq!(ring.peek(0), Trb { param: 0x1122_3344_5566_7788, status: 0xABCD, control: 9 << 10 | 1 << 5 | 1 });
    for i in 1..RING_TRBS - 1 {
        check_eq!(ring.push(Trb::new(1, i as u64, 0, 0)), ring.addr() + i as u64 * 16);
    }
    let link = ring.peek(RING_TRBS - 1);
    check_eq!((link.kind(), link.param, link.control & 3), (6, ring.addr(), 3)); // link, toggle, cycle 1
    check_eq!(ring.push(Trb::new(1, 0x77, 0, 1)), ring.addr()); // second lap: at the start again
    check_eq!(ring.peek(0).control & 1, 0); // with the cycle bit flipped
    check_eq!(ring.peek(0).param, 0x77);
    // A camera's ring of several pages: each page links on to the next, the
    // last one back to the first (and only that link flips the cycle bit).
    let mut iso = IsoRing::new(3).ok_or("no pages for a ring")?;
    check_eq!(iso.capacity(), 3 * (RING_TRBS - 1));
    let mut addrs = Vec::new();
    for i in 0..iso.capacity() + 2 {
        addrs.push(iso.push(Trb::new(5, i as u64, 3072, 1 << 31)));
    }
    check_eq!(addrs[0], iso.addr());
    check_eq!(addrs[iso.capacity()], iso.addr()); // second lap
    check!(addrs[RING_TRBS - 1] != addrs[RING_TRBS - 2] + 16); // the next page
    let (p0, p1, p2) = (iso.peek(0, RING_TRBS - 1), iso.peek(1, RING_TRBS - 1), iso.peek(2, RING_TRBS - 1));
    check_eq!((p0.kind(), p0.param, p0.control & 3), (6, addrs[RING_TRBS - 1], 1));
    check_eq!((p1.kind(), p1.param, p1.control & 3), (6, addrs[2 * (RING_TRBS - 1)], 1));
    check_eq!((p2.kind(), p2.param, p2.control & 3), (6, iso.addr(), 3));
    check_eq!(iso.peek(0, 0).control & 1, 0); // second lap: cycle flipped
    check_eq!(iso.peek(0, 2).control & 1, 1); // not reached again yet
    check_eq!(iso.peek(1, 0).control, 5 << 10 | 1 << 31 | 1);
    // GET_DESCRIPTOR(device, 18 bytes): setup, data in, status out.
    let trbs = control_trbs(0x80, 6, 0x0100, 0, 0x5000, 18);
    check_eq!(trbs.len(), 3);
    check_eq!((trbs[0].kind(), trbs[0].param, trbs[0].status), (2, 0x0012_0000_0100_0680, 8));
    check_eq!(trbs[0].control >> 16 & 3, 3); // data comes in
    check!(trbs[0].control & 1 << 6 != 0); // the request is in the TRB itself
    check_eq!((trbs[1].kind(), trbs[1].param, trbs[1].status, trbs[1].control >> 16 & 1), (3, 0x5000, 18, 1));
    check_eq!((trbs[2].kind(), trbs[2].control >> 16 & 1, trbs[2].control >> 5 & 1), (4, 0, 1));
    // SET_CONFIGURATION(1): no data, status in.
    let trbs = control_trbs(0x00, 9, 1, 0, 0x5000, 0);
    check_eq!(trbs.len(), 2);
    check_eq!((trbs[0].control >> 16 & 3, trbs[1].kind(), trbs[1].control >> 16 & 1), (0, 4, 1));
    // Data going out: status comes in.
    let trbs = control_trbs(0x21, 9, 0x0200, 0, 0x5000, 1);
    check_eq!((trbs[0].control >> 16 & 3, trbs[1].control >> 16 & 1, trbs[2].control >> 16 & 1), (2, 0, 1));
    // How often to ask: 10 ms at low speed is 2^6 * 125 µs; high speed counts differently.
    check_eq!((endpoint_interval(2, 10), endpoint_interval(1, 1), endpoint_interval(2, 255), endpoint_interval(2, 0)), (6, 3, 10, 3));
    check_eq!((endpoint_interval(3, 7), endpoint_interval(3, 0), endpoint_interval(4, 200)), (6, 0, 15));
    check_eq!((default_max_packet(2), default_max_packet(1), default_max_packet(3), default_max_packet(4)), (8, 8, 64, 512));
    // Writing a port register never repeats "enabled" (that would switch the
    // port off) or a "changed" flag (that would clear it) by accident.
    let status = 1 | 1 << 1 | 1 << 9 | 3 << 10 | 1 << 17 | 1 << 21;
    check_eq!(port_write(status, 1 << 4), 1 << 9 | 1 << 4);
    check_eq!(port_write(status, 1 << 21), 1 << 9 | 1 << 21);
    Ok(())
}

fn wm_resize() -> TestResult {
    use crate::gfx::Rect;
    use crate::wm::{frame_size, Desktop, MouseEffect, GRIP};
    let screen = Rect::new(0, 0, 640, 480);
    let mut desk = Desktop::new();
    desk.set_cell(8, 16);
    let (w, h) = frame_size(40 * 8, 10 * 16);
    let id = desk.open("Files", Rect::new(50, 60, w, h));
    let fixed = desk.open("Terminal", Rect::new(300, 300, w, h));
    desk.set_resizable(fixed, false);
    check!(desk.window(fixed).and_then(|w| w.grip()).is_none());
    desk.raise(id);
    let grip = desk.window(id).and_then(|w| w.grip()).ok_or("no grip")?;
    check_eq!((grip.x + GRIP, grip.y + GRIP), (50 + w - 2, 60 + h - 2));
    // Press on the grip, pull 100 x 50 pixels: 12 more columns, 3 more lines.
    desk.mouse(0, 0, 0, screen);
    desk.mouse(0, -5000, -5000, screen);
    desk.mouse(0, (grip.x + 2) as i32, (grip.y + 2) as i32, screen);
    check_eq!(desk.mouse(1, 0, 0, screen), MouseEffect::Nothing);
    check_eq!(desk.mouse(1, 100, 50, screen), MouseEffect::WindowMoved);
    check_eq!(desk.window(id).map(|w| w.frame), Some(Rect::new(50, 60, frame_size(52 * 8, 13 * 16).0, frame_size(52 * 8, 13 * 16).1)));
    check_eq!(desk.mouse(0, 0, 0, screen), MouseEffect::Resized(id));
    check_eq!(desk.mouse(0, 0, 0, screen), MouseEffect::Nothing);
    // The yellow box left of the close box folds the window up to its
    // title bar (no content, no grip) and unfolds it again.
    let fold = desk.window(id).and_then(|w| w.collapse_box()).ok_or("no collapse box")?;
    let close = desk.window(id).and_then(|w| w.close_box()).ok_or("no close box")?;
    check!(fold.x + fold.width < close.x && fold.y == close.y);
    let height = desk.window(id).ok_or("gone")?.frame.height;
    let at = desk.pointer().ok_or("no pointer")?;
    desk.mouse(0, fold.x as i32 + 2 - at.x as i32, fold.y as i32 + 2 - at.y as i32, screen);
    check_eq!(desk.mouse(1, 0, 0, screen), MouseEffect::WindowMoved);
    let folded = desk.window(id).ok_or("gone")?;
    check_eq!(folded.frame.height, crate::wm::Window::collapsed_height());
    check_eq!(folded.content().height, 0);
    check!(folded.grip().is_none());
    desk.mouse(0, 0, 0, screen);
    check_eq!(desk.mouse(1, 0, 0, screen), MouseEffect::WindowMoved);
    check_eq!(desk.window(id).ok_or("gone")?.frame.height, height);
    desk.mouse(0, 0, 0, screen);
    // A scroll bar when the program shows only part: the thumb's size and
    // place follow what is shown; a click above or below it pages.
    check!(!desk.set_scroll(id, Some((0, 10, 10)))); // all fits: no bar
    check!(desk.window(id).and_then(|w| w.scroll_bar()).is_none());
    check!(desk.set_scroll(id, Some((0, 10, 40))));
    let bar = desk.window(id).and_then(|w| w.scroll_bar()).ok_or("no scroll bar")?;
    let thumb = desk.window(id).and_then(|w| w.scroll_thumb()).ok_or("no thumb")?;
    check_eq!((thumb.y, thumb.height), (bar.y, bar.height / 4));
    desk.set_scroll(id, Some((30, 10, 40)));
    let thumb = desk.window(id).and_then(|w| w.scroll_thumb()).ok_or("no thumb")?;
    check_eq!(thumb.y + thumb.height, bar.y + bar.height); // the last page: at the end
    let at = desk.pointer().ok_or("no pointer")?;
    desk.mouse(0, (bar.x + 4) as i32 - at.x as i32, (bar.y + 2) as i32 - at.y as i32, screen);
    check_eq!(desk.mouse(1, 0, 0, screen), MouseEffect::Scroll { id, up: true });
    desk.mouse(0, 0, 0, screen);
    check!(desk.set_scroll(id, None));
    // Tiling ("dwindle"): one window takes it all, two lie side by side,
    // a third splits the right one; gaps of 8, whole characters, no overlap.
    use crate::wm::{tile_frames, GAP};
    let area = Rect::new(0, 30, 1920, 1050);
    let one = tile_frames(1, area, (8, 16));
    check_eq!((one[0].x, one[0].y), (GAP, 30 + GAP));
    check!(one[0].x + one[0].width <= 1920 - GAP && one[0].y + one[0].height <= 1080 - GAP);
    let three = tile_frames(3, area, (8, 16));
    check!(three[0].x + three[0].width + GAP <= three[1].x);
    check_eq!(three[1].x, three[2].x);
    check!(three[1].y + three[1].height + GAP <= three[2].y);
    for f in three.iter() {
        let (extra_w, extra_h) = frame_size(0, 0);
        check_eq!(((f.width - extra_w) % 8, (f.height - extra_h) % 16), (0, 0));
    }
    check!(tile_frames(0, area, (8, 16)).is_empty());
    check_eq!(tile_frames(9, Rect::new(0, 0, 100, 100), (8, 16)).len(), 9); // tiny: still one each, no panic
    // Keyboard (Super keys): the neighbour in a direction, swapping in the
    // tiling order, filling the screen and back.
    use crate::wm::Dir;
    let mut tiled = Desktop::new();
    tiled.set_cell(8, 16);
    let a = tiled.open("a", Rect::new(0, 0, 100, 100));
    let b = tiled.open("b", Rect::new(0, 0, 100, 100));
    let c = tiled.open("c", Rect::new(0, 0, 100, 100));
    tiled.tile(area); // a left; b top right; c bottom right
    // b (top right) and c (bottom right) lie about equally far: either will do.
    check!(matches!(tiled.neighbour(a, Dir::Right), Some(x) if x == b || x == c));
    check_eq!(tiled.neighbour(b, Dir::Down), Some(c));
    check_eq!(tiled.neighbour(c, Dir::Left), Some(a));
    check_eq!(tiled.neighbour(a, Dir::Left), None);
    check!(tiled.swap(a, c));
    tiled.tile(area);
    let (fa, fc) = (tiled.window(a).ok_or("a")?.frame, tiled.window(c).ok_or("c")?.frame);
    check!(fa.y > fc.y && fc.x < fa.x); // c now on the left, a bottom right
    let before = tiled.window(b).ok_or("b")?.frame;
    let full = tiled.toggle_full(b, area).ok_or("full")?;
    check!(full.width > before.width && full.height > before.height);
    check_eq!(tiled.top(), Some(b));
    check_eq!(tiled.toggle_full(b, area), Some(before));
    // Workspaces: a window sent to workspace 2 is out of sight (no focus,
    // not tiled); showing 2 brings it, and only it, back.
    check_eq!(tiled.workspace(), 1);
    check!(tiled.send_to(b, 2));
    check!(tiled.top() != Some(b));
    tiled.tile(area); // a and c share the screen now: side by side, as high
    check_eq!(tiled.window(a).ok_or("a")?.frame.height, tiled.window(c).ok_or("c")?.frame.height);
    check!(tiled.switch_to(2));
    check_eq!(tiled.top(), Some(b));
    check!(tiled.neighbour(b, Dir::Left).is_none()); // alone here
    tiled.tile(area);
    check_eq!(tiled.window(b).ok_or("b")?.frame, tile_frames(1, area, (8, 16))[0]);
    check!(!tiled.switch_to(2));
    check!(tiled.switch_to(3));
    check_eq!(tiled.top(), None); // an empty workspace: nothing has the focus
    tiled.switch_to(1);
    check!(tiled.top() == Some(a) || tiled.top() == Some(c));
    // A double-click on a title bar (two presses within 600 ms; only with
    // a clock): fill the screen. Slower presses are not one.
    let mut dc = Desktop::new();
    let w = dc.open("w", Rect::new(100, 100, 300, 200));
    dc.mouse(0, 0, 0, screen);
    let at = dc.pointer().ok_or("no pointer")?;
    dc.mouse(0, 150 - at.x as i32, 105 - at.y as i32, screen); // on the title bar
    dc.set_time(1000);
    dc.mouse(1, 0, 0, screen);
    dc.mouse(0, 0, 0, screen);
    dc.set_time(1200);
    check_eq!(dc.mouse(1, 0, 0, screen), MouseEffect::TitleDoubleClick(w));
    dc.mouse(0, 0, 0, screen);
    dc.set_time(5000);
    dc.mouse(1, 0, 0, screen);
    dc.mouse(0, 0, 0, screen);
    dc.set_time(5800);
    check!(dc.mouse(1, 0, 0, screen) != MouseEffect::TitleDoubleClick(w));
    // Never smaller than 20 x 4 characters, never past the screen's edge.
    let start = desk.window(id).ok_or("gone")?.frame;
    check_eq!(desk.resized_frame(start, -5000, -5000, screen), Rect::new(50, 60, frame_size(20 * 8, 4 * 16).0, frame_size(20 * 8, 4 * 16).1));
    let big = desk.resized_frame(start, 5000, 5000, screen);
    check!(big.x + big.width <= 640 && big.y + big.height <= 480);
    check_eq!((big.width - frame_size(0, 0).0) % 8, 0);
    Ok(())
}

fn wm_mouse() -> TestResult {
    use crate::display::PixelFormat::*;
    use crate::fbcon::FbCon;
    use crate::gfx::{Canvas, Rect};
    use crate::wm::{self, Desktop, MouseEffect};
    let mut t = TestScreen::new(640, 480, 0, Xrgb8888);
    let canvas = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
    let screen = canvas.bounds();
    let frame = wm::terminal_frame(640, 480, 1).ok_or("no window at 640x480")?;
    let mut desk = Desktop::new();
    desk.open("Terminal", frame);
    let inside = desk.window(0).ok_or("no window")?.content();
    let mut cells = vec![0u16; 8000];
    let mut term = FbCon::in_area(canvas, inside, &mut cells, 1);
    desk.draw(&canvas);
    term.clear();
    term.write_str("hello");
    term.sync_cursor();
    // No pointer until the mouse moves; then it starts in the middle.
    check!(desk.pointer().is_none());
    desk.draw_pointer(&canvas);
    check_eq!(desk.mouse(0, 0, 0, screen), MouseEffect::PointerMoved(Rect::new(320, 240, 12, 19)));
    check_eq!(desk.mouse(0, 0, 0, screen), MouseEffect::Nothing);
    check_eq!(desk.mouse(0, -20, 10, screen), MouseEffect::PointerMoved(Rect::new(320, 240, 12, 19)));
    check_eq!(desk.pointer().map(|p| (p.x, p.y)), Some((300, 250)));
    // It stops at the edges of the screen.
    desk.mouse(0, -5000, -5000, screen);
    check_eq!(desk.pointer().map(|p| (p.x, p.y)), Some((0, 0)));
    desk.mouse(0, i32::MAX, i32::MAX, screen);
    check_eq!(desk.pointer().map(|p| (p.x, p.y)), Some((639, 479)));
    // Drawn at the edge it is cut off, not written outside.
    desk.draw_pointer(&canvas);
    check_eq!(t.rgb(639, 479), 0x000000);
    check!(t.untouched_outside());
    // Over the terminal: black edge, white inside; moving away repairs the text.
    desk.mouse(0, -5000, -5000, screen);
    desk.mouse(0, inside.x as i32, inside.y as i32, screen);
    desk.draw_pointer(&canvas);
    check_eq!((t.rgb(inside.x, inside.y + 5), t.rgb(inside.x + 1, inside.y + 5)), (0x000000, 0xFFFFFF));
    check!(!t.shows_at(inside.x, inside.y, 'h', 0xAAAAAA, 0));
    let MouseEffect::PointerMoved(old) = desk.mouse(0, 200, 100, screen) else { return Err(String::from("the pointer did not move")) };
    desk.draw(&canvas.clipped(old));
    term.redraw_in(old);
    check!(t.shows_at(inside.x, inside.y, 'h', 0xAAAAAA, 0) && t.shows_at(inside.x + 8, inside.y, 'e', 0xAAAAAA, 0));
    check_eq!(t.rgb(0, 0), wm::BACKGROUND);
    // A repair only touches its rectangle.
    canvas.fill_rect(screen, 0x123456);
    desk.draw(&canvas.clipped(Rect::new(0, 0, 10, 10)));
    term.redraw_in(Rect::new(0, 0, 10, 10));
    // (7,5): background just before the first workspace box (at 8,6).
    check_eq!((t.rgb(7, 5), t.rgb(10, 9), t.rgb(9, 10), t.rgb(inside.x, inside.y)), (wm::BACKGROUND, 0x123456, 0x123456, 0x123456));
    canvas.glyph(100, 100, b'A', 0xFFFFFF, 0, 1);
    canvas.fill_rect(Rect::new(100, 100, 8, 16), 0x123456);
    canvas.clipped(Rect::new(104, 100, 100, 100)).glyph(100, 100, b'M', 0xFFFFFF, 0, 1); // only its right half
    check_eq!(t.rgb(103, 108), 0x123456);
    check!((104..108).any(|x| t.rgb(x, 108) != 0x123456));
    desk.draw(&canvas);
    term.redraw();
    // A click inside the window grabs nothing.
    desk.mouse(0, -5000, -5000, screen);
    desk.mouse(0, (inside.x + 50) as i32, (inside.y + 50) as i32, screen);
    desk.mouse(1, 0, 0, screen);
    check!(matches!(desk.mouse(1, 30, 30, screen), MouseEffect::PointerMoved(_)));
    check_eq!(desk.window(0).map(|w| w.frame), Some(frame));
    desk.mouse(0, 0, 0, screen);
    // Pressing on the title bar and moving drags the window along.
    desk.mouse(0, -5000, -5000, screen);
    desk.mouse(0, (frame.x + 100) as i32, (frame.y + 10) as i32, screen);
    check_eq!(desk.mouse(1, 0, 0, screen), MouseEffect::Nothing);
    check_eq!(desk.mouse(1, -7, 5, screen), MouseEffect::WindowMoved);
    let moved = desk.window(0).ok_or("no window")?;
    check_eq!(moved.frame, Rect::new(frame.x - 7, frame.y + 5, frame.width, frame.height));
    let area = moved.content();
    check!(term.move_to(area.x, area.y));
    desk.draw(&canvas);
    term.redraw();
    check!(t.shows_at(inside.x - 7, inside.y + 5, 'h', 0xAAAAAA, 0));
    check_eq!(t.rgb(frame.x - 7 + 100, frame.y + 5 + 3), wm::TITLE_BAR);
    // Dragged far away it stops at the edge of the screen, whole.
    check_eq!(desk.mouse(1, 5000, 5000, screen), MouseEffect::WindowMoved);
    check_eq!(desk.window(0).map(|w| w.frame), Some(Rect::new(640 - frame.width, 480 - frame.height, frame.width, frame.height)));
    check_eq!(desk.mouse(1, -5000, -5000, screen), MouseEffect::WindowMoved);
    check_eq!(desk.window(0).map(|w| (w.frame.x, w.frame.y)), Some((0, 0)));
    // Letting go ends it: the window stays where it is.
    desk.mouse(0, 0, 0, screen);
    check!(matches!(desk.mouse(0, 50, 50, screen), MouseEffect::PointerMoved(_)));
    check_eq!(desk.window(0).map(|w| (w.frame.x, w.frame.y)), Some((0, 0)));
    // The console refuses a place where it does not fit.
    check!(!term.move_to(600, 0) && !term.move_to(0, 470) && !term.move_to(usize::MAX, 5));
    check!(t.untouched_outside());
    // A new desktop takes the pointer over, inside its own screen.
    let old_pointer = desk.pointer();
    let mut small = Desktop::new();
    small.set_pointer(old_pointer, Rect::new(0, 0, 20, 20));
    check_eq!(small.pointer().map(|p| (p.x, p.y)), Some((19, 19)));
    Ok(())
}

fn hive_link() -> TestResult {
    use crate::aibridge::Settings;
    use beenet::hive;
    // The hash, inside the kernel as well (beenet's own tests run on the host).
    check_eq!(hive::hex(&beenet::sha256::sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    check_eq!(
        hive::hex(&beenet::sha256::hmac(b"Jefe", b"what do ya want for nothing?")),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    let key = hive::key_bytes("abcde-fghij-kmnpq-rstuv").ok_or("not a key")?;
    let (a, b) = ("00112233445566778899aabbccddeeff", "ffeeddccbbaa99887766554433221100");
    check_eq!(hive::proof(&key, "os", a, b), "c6a12e0fb9bfc1849ceef735bb0e27218e7150f4366bd88dab638b76d0ccb894");
    // The settings file, there and back.
    let settings = Settings::new("192.168.1.10", 4560, "hp", key).ok_or("settings refused")?;
    let text = settings.to_text();
    check_eq!(text, "host 192.168.1.10\nport 4560\nname hp\nkey abcde-fghij-kmnpq-rstuv\n");
    check_eq!(Settings::parse(&text), Some(settings.clone()));
    check_eq!(Settings::parse("name hp\nkey ABCDE-FGHIJ-KMNPQ-RSTUV\n\nhost 192.168.1.10\nsomething else\n"), Some(settings));
    // Anything missing or wrong: no link at all, rather than a half one.
    for bad in [
        "",
        "host 192.168.1.10\nname hp\n",
        "host 192.168.1.10\nkey abcde-fghij-kmnpq-rstuv\n",
        "name hp\nkey abcde-fghij-kmnpq-rstuv\n",
        "host 192.168.1.10\nname hp\nkey abcde-fghij-klmno-pqrst\n",
        "host 192.168.1.10\nname HP\nkey abcde-fghij-kmnpq-rstuv\n",
        "host 192.168.1.10\nport 0\nname hp\nkey abcde-fghij-kmnpq-rstuv\n",
        "host 192.168.1.10\nport 99999\nname hp\nkey abcde-fghij-kmnpq-rstuv\n",
        "host bad/host\nname hp\nkey abcde-fghij-kmnpq-rstuv\n",
    ] {
        check_eq!((bad, Settings::parse(bad)), (bad, None));
    }
    check!(Settings::new("", 4560, "hp", key).is_none() && Settings::new("host name", 4560, "hp", key).is_none());
    check!(Settings::new("pc.lan", 1, "hp", key).is_some());
    Ok(())
}

fn install_layout() -> TestResult {
    use crate::install::{erase_sentence, first_sector, layout, sentence_matches, size_text, DATA_PARTITION_TYPE};
    const MIB: u64 = 2048;
    // Boot is always the same; os is half of the rest up to 256 MiB; data the rest up to 4 GiB.
    let parts = layout(96 * MIB).ok_or("no layout for 96 MiB")?;
    check_eq!(parts[0], (0xEF, 2048, 16 * MIB));
    check_eq!(parts[1], (0x7F, 17 * MIB, 39 * MIB));
    check_eq!(parts[2], (DATA_PARTITION_TYPE, 56 * MIB, 40 * MIB));
    let big = layout(500_000 * MIB).ok_or("no layout for a large disk")?;
    check_eq!((big[1].2, big[2].2), (256 * MIB, 4096 * MIB));
    check!(layout(u64::MAX).is_some() && layout(1 << 33).is_some()); // beyond 2 TiB: the start is used
    for sectors in [33 * MIB, 40 * MIB, 64 * MIB, 1000 * MIB, 5000 * MIB, u32::MAX as u64, u64::MAX] {
        let p = layout(sectors).ok_or(format!("no layout for {sectors} sectors"))?;
        check!(p[0].1 + p[0].2 == p[1].1 && p[1].1 + p[1].2 == p[2].1); // one after the other
        check!(p[2].1 + p[2].2 <= sectors.min(u32::MAX as u64)); // inside the disk and the table's reach
        check!(p.iter().all(|x| x.1 % MIB == 0 && x.2 % MIB == 0 && x.2 >= 8 * MIB));
    }
    for too_small in [0, 1, 17 * MIB, 32 * MIB, 33 * MIB - 1] {
        check_eq!((too_small, layout(too_small)), (too_small, None));
    }
    // The first sector: the image's boot code, our table, the signature.
    let mut image: beefs::Block = [0xAB; 512];
    image[446..510].fill(0x11);
    let sector = first_sector(&image, &parts);
    check!(sector[..446].iter().all(|b| *b == 0xAB));
    check_eq!((sector[510], sector[511]), (0x55, 0xAA));
    let table = beefs::mbr_partitions(&sector).ok_or("no table")?;
    check_eq!(&table[..3], &parts[..]);
    check_eq!(table[3], (0, 0, 0));
    check_eq!((sector[446], sector[462], sector[478]), (0x80, 0, 0)); // only boot is active
    // The sentence that erases a disk.
    check_eq!((size_text(96 * MIB), size_text(2047 * MIB), size_text(476_940 * MIB)), (String::from("96 MiB"), String::from("2047 MiB"), String::from("465 GiB")));
    let sentence = erase_sentence(476_940 * MIB, "WDC  WD5000AAKX-60U6AA0 ");
    check_eq!(sentence, "erase 465 GiB WDC WD5000AAKX-60U6AA0");
    check!(sentence_matches("erase 465 GiB WDC WD5000AAKX-60U6AA0", &sentence));
    check!(sentence_matches("  ERASE 465 gib  wdc wd5000aakx-60u6aa0 ", &sentence));
    for wrong in ["", "yes", "erase", "erase 465 GiB", "erase 466 GiB WDC WD5000AAKX-60U6AA0", "erase 465 GiB WDC WD5000AAKX-60U6AA", "erase465 GiB WDC WD5000AAKX-60U6AA0"] {
        check!(!sentence_matches(wrong, &sentence));
    }
    check_eq!(erase_sentence(64 * MIB, ""), "erase 64 MiB");
    // Not an install image: wrong size, or no boot partition where it belongs.
    check!(!crate::install::is_image(&[]) && !crate::install::is_image(&[0u8; 512]) && !crate::install::is_image(&vec![0u8; 4096]));
    check_eq!(crate::install::build_in(b"#slots good=a trial=- state=ok      build=000042\ndefault_entry: 1\n"), Some(42));
    check_eq!(crate::install::build_in(b"timeout: 0"), None);
    // A boot area that cannot be read as FAT is written whole.
    check_eq!(crate::install::used_ranges(&[0u8; 2048]), vec![(1, 17 * MIB - 1)]);
    // Where the kernel in a slot ends (an update writes only that far).
    use crate::install::elf_end;
    let mut elf32 = [0u8; 512];
    elf32[..5].copy_from_slice(b"\x7fELF\x01");
    elf32[0x1C..0x20].copy_from_slice(&0x34u32.to_le_bytes()); // program headers
    elf32[0x20..0x24].copy_from_slice(&2_302_672u32.to_le_bytes()); // section headers
    elf32[0x2A] = 32;
    elf32[0x2C] = 2;
    elf32[0x2E] = 40;
    elf32[0x30] = 10;
    elf32[0x34 + 4..0x34 + 8].copy_from_slice(&0x1000u32.to_le_bytes()); // a segment at 4 KiB,
    elf32[0x34 + 16..0x34 + 20].copy_from_slice(&0x1000u32.to_le_bytes()); // 4 KiB long
    check_eq!(elf_end(&elf32), Some(2_303_072)); // the section headers come last
    elf32[0x54 + 4..0x54 + 8].copy_from_slice(&0x30_0000u32.to_le_bytes()); // a segment past them
    elf32[0x54 + 16..0x54 + 20].copy_from_slice(&0x100u32.to_le_bytes());
    check_eq!(elf_end(&elf32), Some(0x30_0100));
    let mut elf64 = [0u8; 512];
    elf64[..5].copy_from_slice(b"\x7fELF\x02");
    elf64[0x28..0x30].copy_from_slice(&5000u64.to_le_bytes());
    elf64[0x3A] = 64;
    elf64[0x3C] = 3;
    check_eq!(elf_end(&elf64), Some(5192));
    check_eq!(elf_end(&[0u8; 512]), None); // zeros: no kernel there
    check_eq!(elf_end(&elf64[..40]), None);
    elf64[0x28..0x30].copy_from_slice(&u64::MAX.to_le_bytes()); // nonsense: no answer, no panic
    check_eq!(elf_end(&elf64), None);
    elf32[0x2C] = 200; // program headers past the sector
    check_eq!(elf_end(&elf32), None);
    Ok(())
}

fn install_inspect() -> TestResult {
    use crate::install::{first_sector, inspect, layout, Contents};
    let disk = |mib: usize| RamDisk::new(mib << 20);
    let unchanged = |a: &mut RamDisk, b: &mut RamDisk| -> bool {
        let (mut x, mut y) = ([0u8; 512], [0u8; 512]);
        (0..a.block_count()).all(|i| a.read_block(i, &mut x).is_ok() && b.read_block(i, &mut y).is_ok() && x == y)
    };
    // Empty.
    let mut d = disk(2);
    check_eq!(inspect(&mut d), Ok(Contents::Empty));
    // Something in the first sectors, no table.
    d.write_block(5, &[7; 512]).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Other(String::from("data without a partition table"))));
    // An empty table with boot code is not empty either.
    let mut d = disk(2);
    let mut sector = [0u8; 512];
    sector[0] = 0xEB;
    sector[510..].copy_from_slice(&[0x55, 0xAA]);
    d.write_block(0, &sector).map_err(|e| format!("{e}"))?;
    check!(matches!(inspect(&mut d), Ok(Contents::Other(_))));
    // Another system: a Linux partition, a Windows one, a GPT disk.
    let entry = |kind: u8, start: u32, len: u32| {
        let mut e = [0u8; 16];
        e[4] = kind;
        e[8..12].copy_from_slice(&start.to_le_bytes());
        e[12..16].copy_from_slice(&len.to_le_bytes());
        e
    };
    let with_table = |entries: &[[u8; 16]]| {
        let mut s = [0u8; 512];
        for (i, e) in entries.iter().enumerate() {
            s[446 + i * 16..462 + i * 16].copy_from_slice(e);
        }
        s[510..].copy_from_slice(&[0x55, 0xAA]);
        s
    };
    let mut d = disk(2);
    d.write_block(0, &with_table(&[entry(0x83, 2048, 2000)])).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Other(String::from("partitions of another system (1 partition, type 83)"))));
    d.write_block(0, &with_table(&[entry(0x07, 2048, 1000), entry(0x83, 3048, 1000)])).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Other(String::from("partitions of another system (2 partitions, type 07 83)"))));
    d.write_block(0, &with_table(&[entry(0xEE, 1, 4000)])).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Other(String::from("a GPT partition table (1 partition, type ee)"))));
    // Our boot partition next to somebody else's: still another system.
    d.write_block(0, &with_table(&[entry(0xEF, 2048, 32768), entry(0x83, 34816, 100)])).map_err(|e| format!("{e}"))?;
    check!(matches!(inspect(&mut d), Ok(Contents::Other(_))));
    // BeeFS over the whole disk.
    let mut d = FileSystem::format(disk(2)).map_err(|e| format!("{e}"))?.into_device();
    check_eq!(inspect(&mut d), Ok(Contents::BeeFsDisk));
    // Ours: the table install writes, with and without a data partition; the build from the boot settings.
    let mut d = disk(40);
    let parts = layout(d.block_count()).ok_or("no layout")?;
    d.write_block(0, &first_sector(&[0; 512], &parts)).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Installed { build: None, data: true }));
    let mut conf = [b' '; 512];
    let state = b"#slots good=a trial=- state=ok      build=000042\ndefault_entry: 1\n";
    conf[..state.len()].copy_from_slice(state);
    d.write_block(2048 + 300, &conf).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Installed { build: Some(42), data: true }));
    d.write_block(0, &with_table(&[entry(0xEF, 2048, 32768), entry(0x7F, 34816, 1000)])).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Installed { build: Some(42), data: false }));
    // An install that stopped before the table was written: a FAT boot partition, no first sector.
    let mut d = disk(2);
    let mut fat = [0u8; 512];
    fat[54..59].copy_from_slice(b"FAT16");
    fat[510..].copy_from_slice(&[0x55, 0xAA]);
    d.write_block(2048, &fat).map_err(|e| format!("{e}"))?;
    d.write_block(3, &[1; 512]).map_err(|e| format!("{e}"))?;
    check_eq!(inspect(&mut d), Ok(Contents::Unfinished));
    // Looking never writes.
    let mut before = disk(2);
    let mut after = disk(2);
    for (i, fill) in [(0u64, 0x55u8), (1, 0xAA), (2048, 0x11), (4000, 0x77)] {
        before.write_block(i, &[fill; 512]).map_err(|e| format!("{e}"))?;
        after.write_block(i, &[fill; 512]).map_err(|e| format!("{e}"))?;
    }
    check!(inspect(&mut after).is_ok());
    check!(unchanged(&mut before, &mut after));
    // A disk too small to have the sectors we look at.
    let mut tiny = RamDisk::new(512);
    check_eq!(inspect(&mut tiny), Ok(Contents::Empty));
    Ok(())
}

fn install_fat() -> TestResult {
    use crate::fat::{Fat16, File, Memory, CONF, KERNEL_A, KERNEL_B};
    // A small FAT16 partition at sector 8: 1 reserved sector, 1 table of 2
    // sectors, 16 root entries (1 sector), 2 sectors per cluster.
    const START: u64 = 8;
    let mut d = RamDisk::new(256 * 512);
    let mut boot = [0u8; 512];
    boot[11..13].copy_from_slice(&512u16.to_le_bytes());
    boot[13] = 2;
    boot[14..16].copy_from_slice(&1u16.to_le_bytes());
    boot[16] = 1;
    boot[17..19].copy_from_slice(&16u16.to_le_bytes());
    boot[22..24].copy_from_slice(&2u16.to_le_bytes());
    d.write_block(START, &boot).map_err(|e| format!("{e}"))?;
    let entry = |name: &[u8; 11], cluster: u16, size: u32| {
        let mut e = [0u8; 32];
        e[..11].copy_from_slice(name);
        e[26..28].copy_from_slice(&cluster.to_le_bytes());
        e[28..32].copy_from_slice(&size.to_le_bytes());
        e
    };
    let mut root = [0u8; 512];
    root[0] = 0xE5; // a deleted file
    root[32 + 11] = 0x0F; // part of a long name
    root[32] = 0x41;
    root[64..96].copy_from_slice(&entry(CONF, 2, 100));
    root[96..128].copy_from_slice(&entry(KERNEL_A, 3, 2500)); // clusters 3 -> 5 -> 4
    root[128..160].copy_from_slice(&entry(b"CIRCLE  ELF", 6, 9000)); // 6 -> 7 -> 6 ...
    root[160..192].copy_from_slice(&entry(b"OUTSIDE ELF", 9000, 600));
    root[192..224].copy_from_slice(&entry(b"SHORT   ELF", 8, 5000)); // the chain ends too early
    d.write_block(START + 3, &root).map_err(|e| format!("{e}"))?;
    let mut table = [0u8; 512];
    let mut link = |from: usize, to: u16| table[from * 2..from * 2 + 2].copy_from_slice(&to.to_le_bytes());
    link(2, 0xFFFF);
    link(3, 5);
    link(5, 4);
    link(4, 0xFFFF);
    link(6, 7);
    link(7, 6);
    link(8, 0xFFFF);
    d.write_block(START + 1, &table).map_err(|e| format!("{e}"))?;

    let fat = Fat16::open(&mut d, START, 248).ok_or("the partition was not recognised")?;
    let data = START + 4; // after the boot sector, the table and the root directory
    check_eq!((fat.sector_of(2), fat.sector_of(3), fat.sector_of(1), fat.sector_of(0)), (Some(data), Some(data + 2), None, None));
    check_eq!(fat.sector_of(60_000), None);
    check_eq!(fat.find(&mut d, CONF), Some(File { first_cluster: 2, size: 100 }));
    check_eq!(fat.find(&mut d, KERNEL_B), None);
    let kernel = fat.find(&mut d, KERNEL_A).ok_or("kernel-a not found")?;
    // 2500 bytes: 5 sectors, following the chain 3, 5, 4.
    check_eq!(fat.sectors(&mut d, &kernel), Some(vec![data + 2, data + 3, data + 6, data + 7, data + 4]));
    check_eq!(fat.sectors(&mut d, &File { first_cluster: 2, size: 0 }), Some(vec![]));
    // Damaged chains give nothing rather than sectors that belong to something else.
    for name in [b"CIRCLE  ELF", b"OUTSIDE ELF", b"SHORT   ELF"] {
        let file = fat.find(&mut d, name).ok_or("a test file is missing")?;
        check_eq!((name, fat.sectors(&mut d, &file)), (name, None));
    }
    check_eq!(fat.sectors(&mut d, &File { first_cluster: 3, size: u64::MAX }), None);
    // Not FAT16: zero fields, a partition smaller than its own tables, one off the disk.
    check!(Fat16::open(&mut d, 100, 100).is_none());
    check!(Fat16::open(&mut d, START, 3).is_none());
    check!(Fat16::open(&mut d, 10_000, 100).is_none());
    check!(Fat16::open(&mut d, START, u64::MAX).is_none());
    // Memory as a read-only disk.
    let bytes = [9u8; 1024 + 100];
    let mut memory = Memory(&bytes);
    let mut block = [0u8; 512];
    check_eq!(memory.block_count(), 2);
    check!(memory.read_block(1, &mut block).is_ok() && block == [9u8; 512]);
    check!(memory.read_block(2, &mut block).is_err() && memory.read_block(u64::MAX, &mut block).is_err());
    check!(memory.write_block(0, &block).is_err());
    Ok(())
}

fn install_memory_and_paths() -> TestResult {
    use crate::storage::route;
    use crate::{allocator, bootmods};
    // The heap takes what is left of a free area around the bootloader's files.
    check_eq!(allocator::without(0x10_0000, 0x800_0000, None), [(0x10_0000, 0x800_0000), (0, 0)]);
    check_eq!(allocator::without(0x10_0000, 0x800_0000, Some((0x20_0000, 0x130_0123))), [(0x10_0000, 0x20_0000), (0x130_1000, 0x800_0000)]);
    check_eq!(allocator::without(0x10_0000, 0x800_0000, Some((0x10_0000, 0x200_0000))), [(0x10_0000, 0x10_0000), (0x200_0000, 0x800_0000)]);
    check_eq!(allocator::without(0x10_0000, 0x800_0000, Some((0x900_0000, 0xA00_0000))), [(0x10_0000, 0x800_0000), (0, 0)]);
    let [below, above] = allocator::without(0x10_0000, 0x800_0000, Some((0x0, 0xFFFF_0000)));
    check!(below.1 <= below.0 && above.1 <= above.0.max(above.1) && above.0 >= 0x800_0000); // nothing left
    let [below, above] = allocator::without(0x10_0000, 0x800_0000, Some((0x30_0800, 0x30_0801)));
    check!(below.1 <= 0x30_0800 && above.0 >= 0x30_0801);
    // The bootloader's list of files: entries that make no sense are left out.
    let list: [u32; 16] = [
        0x20_0000, 0x130_0000, 0, 0, // a good one
        0x500, 0x900, 0, 0, // in low memory
        0x200_0000, 0x200_0000, 0, 0, // empty
        0x300_0000, 0x200_0000, 0, 0, // end before start
    ];
    let read = |addr: u64| list.get(((addr - 0x1000) / 4) as usize).copied().unwrap_or(0xFFFF_FFFF);
    check_eq!(bootmods::parse(1 << 3, 4, 0x1000, read), ([(0x20_0000, 0x130_0000), (0, 0), (0, 0), (0, 0)], 1));
    check_eq!(bootmods::parse(0, 4, 0x1000, read).1, 0); // the flag is not set
    check_eq!(bootmods::parse(1 << 3, 0, 0x1000, read).1, 0);
    check_eq!(bootmods::parse(1 << 3, 4, 0, read).1, 0);
    check!(bootmods::parse(1 << 3, u32::MAX, 0x1000, read).1 <= 4); // a count that lies
    // Paths: /data and below go to the data partition, when there is one.
    check_eq!(route("/data", true), (true, String::from("/")));
    check_eq!(route("/data/notes.txt", true), (true, String::from("/notes.txt")));
    check_eq!(route("/data/a/../b", true), (true, String::from("/b")));
    check_eq!(route("/data/..", true), (false, String::from("/")));
    check_eq!(route("/data/../system/x", true), (false, String::from("/system/x")));
    check_eq!(route("/database", true), (false, String::from("/database")));
    check_eq!(route("/system/data", true), (false, String::from("/system/data")));
    check_eq!(route("/", true), (false, String::from("/")));
    check_eq!(route("/data/notes.txt", false), (false, String::from("/data/notes.txt")));
    Ok(())
}

fn remote_work() -> TestResult {
    use crate::bootslots::Phase;
    use crate::display::PixelFormat::*;
    use crate::hivectl::before_prompt;
    use crate::update::wanted;
    // A kernel on offer is fetched unless we know it already.
    check_eq!(wanted(48, 47, (Phase::Ok, 47)), Ok(()));
    check_eq!(wanted(46, 47, (Phase::Ok, 47)), Ok(())); // an older one too: the host decides
    check!(wanted(47, 47, (Phase::Ok, 40)).is_err()); // it is running
    check!(wanted(48, 47, (Phase::Ok, 48)).is_err()); // installed (the other slot runs for now)
    check!(wanted(48, 47, (Phase::Failed, 48)).is_err()); // tried and failed: not again
    check_eq!(wanted(49, 47, (Phase::Failed, 48)), Ok(())); // the next one is tried
    check!(wanted(49, 47, (Phase::Pending, 48)).is_err() && wanted(49, 47, (Phase::Armed, 48)).is_err());
    // A command is done when the output ends with the shell's prompt.
    check_eq!(before_prompt("hello\nbee:/$ "), Some("hello\n"));
    check_eq!(before_prompt("bee:/data/work$ "), Some(""));
    check_eq!(before_prompt("a\nb\nbee:/x$ "), Some("a\nb\n"));
    for not_yet in ["", "hello\n", "hello", "bee:/$", "bee:/$ x", "bee:/$ \n", "xbee:/$ ", "bee:/a b$ ", "see bee:/$ "] {
        check_eq!((not_yet, before_prompt(not_yet)), (not_yet, None));
    }
    // Reading pixels back: what was encoded comes out again (565 loses the low bits).
    for rgb in [0x000000, 0xFFFFFF, 0xA8D0F0, 0x123456, 0xFF0000, 0x00FF00, 0x0000FF] {
        check_eq!(Xrgb8888.decode(Xrgb8888.encode(rgb)), rgb);
        check_eq!(Xbgr8888.decode(Xbgr8888.encode(rgb)), rgb);
        check_eq!(Rgb888.decode(Rgb888.encode(rgb)), rgb);
        let back = Rgb565.decode(Rgb565.encode(rgb));
        check!((0..3).all(|i| ((back >> (i * 8)) & 0xFF).abs_diff((rgb >> (i * 8)) & 0xFF) <= 8));
    }
    check_eq!((Rgb565.decode(0xFFFF), Rgb565.decode(0)), (0xFFFFFF, 0));
    let mut t = TestScreen::new(16, 8, 3, Rgb888);
    let canvas = crate::gfx::Canvas::new(t.pixels.as_mut_ptr(), t.mode);
    canvas.fill_rect(crate::gfx::Rect::new(2, 1, 3, 2), 0xA8D0F0);
    check_eq!((canvas.pixel(2, 1), canvas.pixel(4, 2), canvas.pixel(5, 2)), (0xA8D0F0, 0xA8D0F0, 0xEEEEEE));
    check_eq!((canvas.pixel(16, 0), canvas.pixel(0, 8), canvas.pixel(usize::MAX, usize::MAX)), (0, 0, 0));
    // Characters of the screen font back to text.
    for c in ['a', 'Z', '~', ' ', 'é', 'ü', '§', '■', 'ñ'] {
        check_eq!(crate::vga::from_cp437(crate::vga::cp437(c)), c);
    }
    check_eq!((crate::vga::from_cp437(0), crate::vga::from_cp437(0x7F), crate::vga::from_cp437(0xB0)), (' ', ' ', ' '));
    Ok(())
}

fn crash_then() -> TestResult {
    use crate::crash::{then, Then};
    // Someone is at the machine: the message stays on the screen.
    check_eq!(then(false, false, 0), Then::Halt);
    check_eq!(then(false, false, 3_600_000), Then::Halt);
    // A kernel on trial restarts whenever it crashes: that is the rollback.
    check_eq!(then(true, false, 0), Then::Restart);
    check_eq!(then(true, true, 5_000), Then::Restart);
    // Driven from the host: restart, but not in a loop right after starting.
    check_eq!(then(false, true, 59_999), Then::Halt);
    check_eq!(then(false, true, 60_000), Then::Restart);
    Ok(())
}

fn gfx_fast_paths() -> TestResult {
    use crate::display::PixelFormat::{Rgb888, Xbgr8888, Xrgb8888};
    use crate::gfx::{Canvas, Rect};
    // 4-byte pixels are drawn a line at a time, 3-byte pixels one by one:
    // the same drawing must give the same picture on both, guard bytes
    // between the lines included.
    let draw = |canvas: &Canvas| {
        canvas.fill_rect(Rect::new(3, 2, 50, 30), 0x123456);
        canvas.fill_rect(Rect::new(60, 40, 100, 100), 0xA8D0F0); // partly outside
        canvas.fill_rect(Rect::new(0, 0, 0, 10), 0xFFFFFF); // empty
        for scale in 1..=4 {
            canvas.glyph(1 + scale * 9, 3 * scale, b'A' + scale as u8, 0xFFFF55, 0x0000AA, scale);
        }
        canvas.glyph(64 - 8, 48 - 16, b'Z', 0xFFFFFF, 0x000000, 1); // last place that fits
        canvas.glyph(64 - 7, 0, b'!', 0xFFFFFF, 0x000000, 1); // does not fit: not drawn
        canvas.clipped(Rect::new(10, 10, 5, 5)).glyph(8, 8, b'#', 0xFF0000, 0x00FF00, 1); // cut: slow path
        canvas.clipped(Rect::new(20, 20, 9, 9)).fill_rect(Rect::new(0, 0, 64, 48), 0x555555);
    };
    let mut reference = TestScreen::new(64, 48, 1, Rgb888);
    let slow = Canvas::new(reference.pixels.as_mut_ptr(), reference.mode);
    draw(&slow);
    for format in [Xrgb8888, Xbgr8888] {
        let mut t = TestScreen::new(64, 48, 5, format);
        let fast = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
        draw(&fast);
        for y in 0..48 {
            for x in 0..64 {
                check_eq!(fast.pixel(x, y), slow.pixel(x, y));
            }
            // The 5 spare bytes after each line are untouched.
            let end = y * t.mode.pitch as usize + 64 * 4;
            check!(t.pixels[end..end + 5].iter().all(|b| *b == 0xEE));
        }
        let size = t.mode.bytes() as usize;
        check!(t.pixels[size..].iter().all(|b| *b == 0xEE));
    }
    Ok(())
}

fn screen_in_memory() -> TestResult {
    use crate::console::show_due;
    use crate::display::PixelFormat::{Rgb565, Xrgb8888};
    use crate::gfx::{Canvas, Rect};
    // Rectangles: what must be copied is the union of what was drawn.
    let (a, b, none) = (Rect::new(10, 20, 5, 5), Rect::new(12, 2, 30, 20), Rect::new(7, 7, 0, 9));
    check_eq!(a.union(&b), Rect::new(10, 2, 32, 23));
    check_eq!((a.union(&none), none.union(&a), none.union(&none).is_empty()), (a, a, true));
    check!(a.overlaps(&b) && !a.overlaps(&Rect::new(15, 20, 5, 5)) && !a.overlaps(&none));
    // The console says which part of its canvas it drew on.
    let mut cells = [0u16; 80 * 30];
    let mut back = TestScreen::new(640, 480, 0, Xrgb8888);
    let mut con = crate::fbcon::FbCon::new(back.pixels.as_mut_ptr(), back.mode, &mut cells);
    con.clear();
    check_eq!(con.take_dirty(), Rect::new(0, 0, 640, 480));
    check!(con.take_dirty().is_empty());
    con.set_pos(3, 10);
    con.write_str("hi");
    con.sync_cursor();
    check_eq!(con.take_dirty(), Rect::new(0, 0, 8, 16).union(&Rect::new(80, 48, 24, 16))); // old cursor, text, new cursor
    // Copying that part to the screen: exactly those pixels arrive.
    let mut front = TestScreen::new(640, 480, 0, Xrgb8888);
    let (from, to) = (Canvas::new(back.pixels.as_mut_ptr(), back.mode), Canvas::new(front.pixels.as_mut_ptr(), front.mode));
    to.copy_from(&from, Rect::new(80, 48, 16, 16));
    check!(front.shows(3, 10, 'h', Color::LightGray, Color::Black) && front.shows(3, 11, 'i', Color::LightGray, Color::Black));
    check_eq!((front.pixel(79, 48), front.pixel(96, 48), front.pixel(80, 47), front.pixel(80, 64)), (0xEEEEEEEE, 0xEEEEEEEE, 0xEEEEEEEE, 0xEEEEEEEE));
    // A part that sticks out is cut off; another pixel format is refused.
    to.copy_from(&from, Rect::new(632, 470, 100, 100));
    check_eq!((front.pixel(639, 479), front.pixel(631, 479)), (0, 0xEEEEEEEE));
    check!(front.pixels[front.mode.bytes() as usize..].iter().all(|b| *b == 0xEE));
    let mut other = TestScreen::new(640, 480, 0, Rgb565);
    Canvas::new(other.pixels.as_mut_ptr(), other.mode).copy_from(&from, Rect::new(0, 0, 640, 480));
    check!(other.pixels.iter().all(|b| *b == 0xEE));
    // When a batch is due: at once if forced or during boot or a crash,
    // else 20 ms after the last one.
    check!(show_due(true, false, 100, 100) && show_due(false, true, 100, 100));
    check!(!show_due(false, false, 119, 100) && show_due(false, false, 120, 100));
    check!(!show_due(false, false, 5, 100)); // a clock that went back: wait
    Ok(())
}

fn wm_windows() -> TestResult {
    use crate::display::PixelFormat::{Rgb565, Xrgb8888};
    use crate::gfx::{Canvas, Rect, Surface};
    use crate::wm::{self, Desktop, MouseEffect};
    let screen = Rect::new(0, 0, 640, 480);
    let mut desk = Desktop::new();
    let (a, b, c) = (
        desk.open("A", Rect::new(20, 20, 300, 200)),
        desk.open("B", Rect::new(100, 100, 300, 200)),
        desk.open("C", Rect::new(400, 300, 200, 150)),
    );
    // Numbers stay with their windows while the order changes.
    check_eq!((a, b, c, desk.top()), (0, 1, 2, Some(c)));
    check!(desk.raise(a) && !desk.raise(a) && !desk.raise(77));
    check_eq!((desk.top(), desk.window(b).map(|w| w.title.as_str())), (Some(a), Some("B")));
    // Alt+Tab: the window at the back comes up, so every window gets a turn.
    let mut seen = Vec::new();
    for _ in 0..3 {
        check!(desk.cycle());
        seen.push(desk.top());
    }
    check_eq!(seen, [Some(b), Some(c), Some(a)]);
    // A click on a window that lies lower brings it up; on the top window
    // the order stays. (Inside a window the click is also for its program:
    // see the test of mouse clicks.)
    let in_b = desk.window(b).ok_or("b")?.content();
    check_eq!(desk.mouse(0, 0, 0, screen), MouseEffect::PointerMoved(Rect::new(320, 240, wm::POINTER_WIDTH, wm::POINTER_HEIGHT)));
    // 350,180: only B is there
    check_eq!(desk.mouse(1, 30, -60, screen), MouseEffect::Click { id: b, x: 350 - in_b.x, y: 180 - in_b.y, raised: true });
    check_eq!(desk.top(), Some(b));
    check_eq!(desk.mouse(0, 0, 0, screen), MouseEffect::Nothing);
    check_eq!(desk.mouse(1, 0, 0, screen), MouseEffect::Click { id: b, x: 350 - in_b.x, y: 180 - in_b.y, raised: false });
    check_eq!(desk.top(), Some(b));
    desk.mouse(0, 0, 0, screen);
    // On its title bar: it comes up, and that is all.
    check!(desk.raise(a));
    desk.mouse(0, 0, -75, screen); // 350,105
    check_eq!((desk.mouse(1, 0, 0, screen), desk.top()), (MouseEffect::Raised, Some(b)));
    desk.mouse(0, 0, 0, screen);
    desk.mouse(0, 0, 75, screen);
    // Where A and B overlap, the click goes to the one on top (B) ...
    desk.mouse(0, -150, -30, screen); // 200,150
    check_eq!(desk.mouse(1, 0, 0, screen), MouseEffect::Click { id: b, x: 200 - in_b.x, y: 150 - in_b.y, raised: false });
    check_eq!(desk.top(), Some(b));
    desk.mouse(0, 0, 0, screen);
    // ... and on the desktop itself to nobody.
    desk.mouse(0, 300, 100, screen); // 500,250
    check_eq!((desk.mouse(1, 0, 0, screen), desk.top()), (MouseEffect::Nothing, Some(b)));
    desk.mouse(0, 0, 0, screen);
    // The close box of a lower window: it comes up and asks to be closed.
    let close = desk.window(c).and_then(|w| w.close_box()).ok_or("no close box")?;
    let p = desk.pointer().ok_or("no pointer")?;
    desk.mouse(0, close.x as i32 + 2 - p.x as i32, close.y as i32 + 2 - p.y as i32, screen);
    check_eq!((desk.mouse(1, 0, 0, screen), desk.top()), (MouseEffect::Close(c), Some(c)));
    // Moving with the button still down does not drag it: the box is no handle.
    check_eq!(desk.mouse(1, 5, 5, screen), MouseEffect::PointerMoved(Rect::new(close.x + 2, close.y + 2, wm::POINTER_WIDTH, wm::POINTER_HEIGHT)));
    desk.mouse(0, 0, 0, screen);
    check!(desk.close(c) && !desk.close(c) && desk.window(c).is_none());
    check_eq!(desk.top(), Some(b));
    check_eq!(desk.open("D", Rect::new(0, 0, 50, 50)), 3); // numbers are not used again
    check!(desk.close(3));
    // A window too narrow for a close box has none.
    check!(wm::Window { title: String::new(), frame: Rect::new(0, 0, 20, 60), resizable: true, collapsed: None, scroll: None, saved: None, workspace: 1, floating: false }.close_box().is_none());
    check_eq!(wm::frame_size(640, 400), (640 + 12, 400 + 12 + 24));

    // Contents: each window's picture is put in after its frame, back to
    // front, so a window on top covers what lies below.
    let mut t = TestScreen::new(640, 480, 0, Xrgb8888);
    let canvas = Canvas::new(t.pixels.as_mut_ptr(), t.mode);
    let (red, green) = (Surface::new(40, 30, Xrgb8888).ok_or("surface")?, Surface::new(40, 30, Xrgb8888).ok_or("surface")?);
    red.canvas().fill_rect(Rect::new(0, 0, 40, 30), 0xFF0000);
    green.canvas().fill_rect(Rect::new(0, 0, 40, 30), 0x00FF00);
    let mut order = Vec::new();
    desk.draw_with(&canvas, None, |id, window| {
        order.push(id);
        let at = window.content();
        canvas.blit(&(if id == a { red.canvas() } else { green.canvas() }), at.x, at.y);
    });
    check_eq!(order, [a, b]);
    let (in_a, in_b) = (desk.window(a).ok_or("a")?.content(), desk.window(b).ok_or("b")?.content());
    check_eq!((t.rgb(in_a.x, in_a.y), t.rgb(in_a.x + 39, in_a.y + 29), t.rgb(in_a.x + 40, in_a.y + 29)), (0xFF0000, 0xFF0000, wm::CONTENT));
    check_eq!((t.rgb(in_b.x, in_b.y), t.rgb(in_b.x + 39, in_b.y + 29)), (0x00FF00, 0x00FF00));
    check_eq!(t.rgb(150, 101), 0x1F3A5F); // B's border lies over A's content
    check_eq!((t.rgb(0, 0), t.rgb(639, 479)), (wm::BACKGROUND, wm::BACKGROUND));
    // A picture that sticks out of the canvas is cut off; one in another
    // pixel format is refused; one without pixels cannot be made.
    canvas.blit(&red.canvas(), 620, 465);
    check_eq!((t.rgb(639, 479), t.rgb(619, 479), t.rgb(620, 464)), (0xFF0000, wm::BACKGROUND, wm::BACKGROUND));
    check!(t.pixels[t.mode.bytes() as usize..].iter().all(|b| *b == 0xEE));
    canvas.clipped(Rect::new(0, 0, 5, 5)).blit(&green.canvas(), 3, 3);
    check_eq!((t.rgb(3, 3), t.rgb(4, 4), t.rgb(5, 4), t.rgb(4, 5)), (0x00FF00, 0x00FF00, wm::BACKGROUND, wm::BACKGROUND));
    let other = Surface::new(8, 8, Rgb565).ok_or("surface")?;
    other.canvas().fill_rect(Rect::new(0, 0, 8, 8), 0xFFFFFF);
    canvas.blit(&other.canvas(), 0, 0);
    check_eq!(t.rgb(0, 0), wm::BACKGROUND);
    check!(Surface::new(0, 10, Xrgb8888).is_none() && Surface::new(10, 0, Xrgb8888).is_none());
    check!(Surface::new(usize::MAX, 2, Xrgb8888).is_none());
    Ok(())
}

fn text_editor() -> TestResult {
    use crate::input::Key;
    use crate::textedit::{Action, Editor};
    let keys = |e: &mut Editor, keys: &[Key]| keys.iter().for_each(|k| check_none(e.key(*k, 10)));
    fn check_none(action: Action) {
        assert!(action == Action::None);
    }
    let typed = |e: &mut Editor, text: &str| text.chars().for_each(|c| check_none(e.key(Key::Char(c), 10)));
    let row_text = |cells: &[u16]| cells.iter().map(|c| crate::vga::from_cp437(*c as u8)).collect::<String>();

    // A file is shown as it is and written back as it was.
    let mut e = Editor::new("one\ntwo\n");
    check_eq!((e.text().as_str(), e.modified(), e.position()), ("one\ntwo\n", false, (1, 1)));
    check_eq!(Editor::new("").text(), "\n"); // a new file: one empty line
    check_eq!(Editor::new("a\r\nb").text(), "a\nb\n"); // DOS line ends go, a missing last one comes
    // Ctrl+F: the status line asks; Enter goes to the next match (any case),
    // Ctrl+G to the one after, round past the end; Esc stops; nothing changes.
    let mut f = Editor::new("bees and honey\nmore Honey here\nend");
    keys(&mut f, &[Key::Ctrl('f')]);
    typed(&mut f, "honey");
    let (lines, _) = f.render("x", 60, 4);
    check!(row_text(&lines[0]).starts_with(" Find: honey_"));
    keys(&mut f, &[Key::Enter]);
    check_eq!(f.position(), (1, 10));
    keys(&mut f, &[Key::Ctrl('g')]);
    check_eq!(f.position(), (2, 6));
    keys(&mut f, &[Key::Ctrl('g')]);
    check_eq!(f.position(), (1, 10)); // from the top again
    keys(&mut f, &[Key::Ctrl('f')]);
    typed(&mut f, "bumblebee");
    keys(&mut f, &[Key::Enter]);
    check_eq!(f.position(), (1, 10)); // not found: the cursor stays
    let (lines, _) = f.render("x", 60, 4);
    check!(row_text(&lines[0]).contains("not found"));
    keys(&mut f, &[Key::Ctrl('f'), Key::Char('z'), Key::Escape]);
    check_eq!((f.position(), f.modified()), ((1, 10), false));
    keys(&mut f, &[Key::Resized]); // a new window size is no key
    check_eq!(f.modified(), false);
    // Ctrl+Z: a word typed goes back in one step, Enter and Backspace in one
    // each; back at the start the text counts as not changed again.
    let mut u = Editor::new("hi\n");
    keys(&mut u, &[Key::End]);
    typed(&mut u, " there");
    keys(&mut u, &[Key::Enter, Key::Backspace, Key::Backspace]);
    check_eq!(u.text(), "hi ther\n");
    keys(&mut u, &[Key::Ctrl('z')]);
    check_eq!(u.text(), "hi there\n");
    keys(&mut u, &[Key::Ctrl('z')]);
    check_eq!(u.text(), "hi there\n\n");
    keys(&mut u, &[Key::Ctrl('z')]);
    check_eq!(u.text(), "hi there\n");
    keys(&mut u, &[Key::Ctrl('z')]);
    check_eq!((u.text().as_str(), u.modified(), u.position()), ("hi\n", false, (1, 3)));
    keys(&mut u, &[Key::Ctrl('z')]); // nothing more: it says so
    check_eq!(u.text(), "hi\n");
    let (lines, _) = u.render("x", 60, 4);
    check!(row_text(&lines[0]).contains("nothing to undo"));
    // Ctrl+K cuts (in a row: whole lines gather), Ctrl+U pastes, also in
    // another editor (the clipboard is shared).
    let mut c = Editor::new("one\ntwo\nthree\n");
    keys(&mut c, &[Key::Ctrl('k'), Key::Ctrl('k'), Key::Ctrl('k'), Key::Ctrl('k')]); // "one", its end, "two", its end
    check_eq!(c.text(), "three\n");
    keys(&mut c, &[Key::Down, Key::End, Key::Ctrl('u')]);
    check_eq!(c.text(), "threeone\ntwo\n\n");
    let mut other = Editor::new("x\n");
    keys(&mut other, &[Key::Ctrl('u')]);
    check_eq!(other.text(), "one\ntwo\nx\n");
    keys(&mut other, &[Key::Ctrl('z')]);
    check_eq!(other.text(), "x\n");
    keys(&mut other, &[Key::End, Key::Ctrl('k'), Key::Right, Key::Ctrl('k')]); // a cut after another key starts afresh
    check_eq!(other.text(), "x\n");

    // Typing, Enter in the middle of a line, Backspace and Delete across lines.
    keys(&mut e, &[Key::End]);
    typed(&mut e, "!!");
    check_eq!((e.text().as_str(), e.modified(), e.position()), ("one!!\ntwo\n", true, (1, 6)));
    keys(&mut e, &[Key::Left, Key::Left, Key::Enter]);
    check_eq!((e.text().as_str(), e.position()), ("one\n!!\ntwo\n", (2, 1)));
    keys(&mut e, &[Key::Backspace]);
    check_eq!((e.text().as_str(), e.position()), ("one!!\ntwo\n", (1, 4)));
    keys(&mut e, &[Key::Delete, Key::Delete, Key::Delete]);
    check_eq!((e.text().as_str(), e.position()), ("onetwo\n", (1, 4)));
    keys(&mut e, &[Key::Delete, Key::Delete, Key::Delete, Key::Delete, Key::Backspace, Key::Backspace, Key::Backspace, Key::Backspace]);
    check_eq!((e.text().as_str(), e.position()), ("\n", (1, 1))); // nothing left to remove: no harm

    // Moving: line ends wrap, a shorter line pulls the cursor in, pages.
    let mut e = Editor::new("long line\nab\n\nlast");
    keys(&mut e, &[Key::End, Key::Down]);
    check_eq!(e.position(), (2, 3));
    keys(&mut e, &[Key::Right]);
    check_eq!(e.position(), (3, 1));
    keys(&mut e, &[Key::Left, Key::Home, Key::Left]);
    check_eq!(e.position(), (1, 10));
    keys(&mut e, &[Key::Up, Key::Up, Key::PageDown]);
    check_eq!(e.position(), (4, 5));
    keys(&mut e, &[Key::Down, Key::Right, Key::PageUp]);
    check_eq!((e.position(), e.modified()), ((1, 5), false));

    // Tab goes to the next multiple of four; Enter keeps the indent; Ctrl+K cuts.
    let mut e = Editor::new("");
    typed(&mut e, "a");
    keys(&mut e, &[Key::Tab]);
    typed(&mut e, "b");
    check_eq!(e.text(), "a   b\n");
    let mut e = Editor::new("    if x {");
    keys(&mut e, &[Key::End, Key::Enter]);
    typed(&mut e, "y");
    check_eq!((e.text().as_str(), e.position()), ("    if x {\n    y\n", (2, 6)));
    keys(&mut e, &[Key::Up, Key::Home, Key::Right, Key::Right, Key::Ctrl('k')]);
    check_eq!(e.text(), "  \n    y\n");
    keys(&mut e, &[Key::Ctrl('k')]);
    check_eq!(e.text(), "      y\n");

    // Saving and leaving: Ctrl+Q with changes asks first; any other key takes the question back.
    let mut e = Editor::new("x");
    check_eq!(e.key(Key::Ctrl('q'), 10), Action::Quit);
    typed(&mut e, "y");
    check_eq!(e.key(Key::Ctrl('q'), 10), Action::None);
    let (lines, _) = e.render("f.txt", 80, 5);
    check!(row_text(&lines[0]).starts_with(" changes not saved: Ctrl+Q again"));
    check_eq!(lines[0][0] >> 8, 0x4F);
    keys(&mut e, &[Key::Right]);
    check_eq!(e.key(Key::Ctrl('q'), 10), Action::None);
    check_eq!(e.key(Key::Ctrl('q'), 10), Action::Quit);
    check_eq!(e.key(Key::Ctrl('s'), 10), Action::Save);
    e.saved(Err("the file could not be written"));
    check!(e.modified() && row_text(&e.render("f.txt", 80, 5).0[0]).starts_with(" NOT saved: the file could not be written"));
    e.saved(Ok(3));
    check!(!e.modified() && row_text(&e.render("f.txt", 80, 5).0[0]).starts_with(" saved, 3 bytes"));
    check_eq!(e.key(Key::Ctrl('q'), 10), Action::Quit);

    // What the window shows: the status line, then the text, scrolled so
    // that the cursor is in view, every line exactly as wide as the window.
    let text: String = (1..=30).map(|n| alloc::format!("line {n} is here\n")).collect();
    let mut e = Editor::new(&text);
    let (lines, cursor) = e.render("notes.txt", 20, 6);
    check_eq!((lines.len(), cursor), (6, (1, 0)));
    check!(lines.iter().all(|l| l.len() == 20));
    check_eq!((row_text(&lines[0]).as_str(), lines[0][19] >> 8), (" notes.txt  line 1 o", 0x70));
    check_eq!((row_text(&lines[1]).as_str(), row_text(&lines[5]).as_str(), lines[1][0] >> 8), ("line 1 is here      ", "line 5 is here      ", 0x07));
    keys(&mut e, &[Key::PageDown, Key::PageDown]);
    let (lines, cursor) = e.render("notes.txt", 20, 6);
    check_eq!((e.position(), cursor, row_text(&lines[5]).trim_end()), ((21, 1), (5, 0), "line 21 is here"));
    keys(&mut e, &[Key::Up, Key::Up, Key::Up, Key::Up, Key::Up]);
    let (lines, cursor) = e.render("notes.txt", 20, 6);
    check_eq!((cursor, row_text(&lines[1]).trim_end()), ((1, 0), "line 16 is here"));
    // A long line scrolls sideways.
    let mut e = Editor::new("0123456789abcdefghijklmnopqrstuvwxyz");
    keys(&mut e, &[Key::End]);
    let (lines, cursor) = e.render("f", 10, 3);
    check_eq!((row_text(&lines[1]).as_str(), cursor), ("rstuvwxyz ", (1, 9)));
    keys(&mut e, &[Key::Home]);
    check_eq!(row_text(&e.render("f", 10, 3).0[1]), "0123456789");
    // Past the end of the text the window is empty; a window of nothing does not break it.
    let mut e = Editor::new("only");
    let (lines, _) = e.render("f", 8, 4);
    check_eq!((row_text(&lines[1]).as_str(), row_text(&lines[2]).as_str(), row_text(&lines[3]).as_str()), ("only    ", "        ", "        "));
    check_eq!(e.render("f", 0, 0).0.len(), 2);
    Ok(())
}

fn remote_keys() -> TestResult {
    use crate::hivectl::{parse_keys, MAX_KEYS};
    use crate::input::Key::*;
    check_eq!(parse_keys(""), Some(vec![]));
    check_eq!(parse_keys("ls é\n"), Some(vec![Char('l'), Char('s'), Char(' '), Char('é'), Enter]));
    check_eq!(
        parse_keys("a{enter}{ctrl+s}{alt+tab}{up}{pagedown}{lbrace}}{esc}"),
        Some(vec![Char('a'), Enter, Ctrl('s'), NextWindow, Up, PageDown, Char('{'), Char('}'), Escape])
    );
    check_eq!(parse_keys("{tab}{backspace}{delete}{down}{left}{right}{home}{end}{pageup}"), Some(vec![Tab, Backspace, Delete, Down, Left, Right, Home, End, PageUp]));
    use crate::input::SuperKey;
    check_eq!(
        parse_keys("{super+enter}{super+shift+left}{super+W}{super+f}"),
        Some(vec![Super(SuperKey::Enter, false), Super(SuperKey::Left, true), Super(SuperKey::Char('w'), false), Super(SuperKey::Char('f'), false)])
    );
    // Not keys: unknown names, Ctrl with anything but one small letter, a brace left open.
    for bad in ["{super+}", "{super+shift+}", "{super+tab}", "{nosuchkey}", "{}", "{ctrl+}", "{ctrl+S}", "{ctrl+ab}", "{ctrl+1}", "abc{enter", "{", "{Enter}"] {
        check_eq!((bad, parse_keys(bad)), (bad, None));
    }
    // Bounded.
    check_eq!(parse_keys(&"x".repeat(MAX_KEYS)).map(|k| k.len()), Some(MAX_KEYS));
    check_eq!(parse_keys(&"x".repeat(MAX_KEYS + 1)), None);
    Ok(())
}

fn file_manager() -> TestResult {
    use crate::filemgr::{join, parent, valid_name, Action, Browser, Entry};
    use crate::input::Key;
    let entry = |name: &str, folder: bool, size: u64| Entry { name: String::from(name), folder, size };
    let row_text = |cells: &[u16]| cells.iter().map(|c| crate::vga::from_cp437(*c as u8)).collect::<String>();
    let typed = |b: &mut Browser, text: &str| text.chars().for_each(|c| assert!(b.key(Key::Char(c), 5) == Action::None));

    // Paths.
    check_eq!((join("/", "a").as_str(), join("/data", "a").as_str(), join("/data/", "a").as_str()), ("/a", "/data/a", "/data/a"));
    check_eq!((parent("/").as_str(), parent("/a").as_str(), parent("/a/b").as_str(), parent("/a/b/").as_str()), ("/", "/", "/a", "/a"));
    check!(valid_name("notes.txt") && valid_name("a b") && valid_name("..."));
    check!(!valid_name("") && !valid_name(".") && !valid_name("..") && !valid_name("a/b") && !valid_name(&"x".repeat(61)));

    // Folders first, then by name whatever the case.
    let mut b = Browser::new();
    let files = || vec![entry("zeta.txt", false, 10), entry("Beta", true, 0), entry("alpha.txt", false, 1234), entry("apps", true, 0)];
    b.show("/data", files(), None);
    let (lines, cursor) = b.render(40, 8);
    check_eq!((lines.len(), cursor), (8, (0, 39)));
    check!(lines.iter().all(|l| l.len() == 40));
    check_eq!(row_text(&lines[0]).trim_end(), " /data  (1 of 4)");
    check_eq!(row_text(&lines[1]).trim_end(), "   <folder>  apps/");
    check_eq!(row_text(&lines[2]).trim_end(), "   <folder>  Beta/");
    check_eq!(row_text(&lines[3]).trim_end(), "       1234  alpha.txt");
    check_eq!(row_text(&lines[4]).trim_end(), "         10  zeta.txt");
    check_eq!((row_text(&lines[5]).trim_end(), row_text(&lines[7]).trim_end()), ("", " Enter open  e edit  Backspace up  v ico"));
    // The chosen line stands out; folders have their own color.
    check_eq!((lines[1][0] >> 8, lines[2][0] >> 8, lines[3][0] >> 8, lines[0][0] >> 8), (0x1F, 0x09, 0x07, 0x70));

    // Choosing and opening.
    check_eq!(b.key(Key::Enter, 5), Action::Go(String::from("/data/apps")));
    check_eq!(b.key(Key::Down, 5), Action::None);
    check_eq!(b.key(Key::Down, 5), Action::None);
    check_eq!(b.chosen().map(|e| e.name.as_str()), Some("alpha.txt"));
    check_eq!(b.key(Key::Enter, 5), Action::Open(String::from("/data/alpha.txt")));
    // c copies, x cuts, p pastes in the folder shown: next to the original a
    // copy gets another name; a folder is moved, not copied.
    check_eq!(b.key(Key::Char('p'), 5), Action::None); // nothing yet: it says so
    check_eq!(b.key(Key::Char('c'), 5), Action::None);
    check_eq!(
        b.key(Key::Char('p'), 5),
        Action::Paste { from: String::from("/data/alpha.txt"), to: String::from("/data/copy of alpha.txt"), cut: false }
    );
    b.show("/data/apps", vec![], None);
    check_eq!(b.key(Key::Char('p'), 5), Action::Paste { from: String::from("/data/alpha.txt"), to: String::from("/data/apps/alpha.txt"), cut: false });
    b.show("/data", files(), Some("Beta"));
    check_eq!(b.key(Key::Char('c'), 5), Action::None); // a folder: not copied
    check!(row_text(&b.render(60, 8).0[0]).contains("only files are copied"));
    check_eq!(b.key(Key::Char('x'), 5), Action::None);
    b.show("/data/apps", vec![], None);
    check_eq!(b.key(Key::Char('p'), 5), Action::Paste { from: String::from("/data/Beta"), to: String::from("/data/apps/Beta"), cut: true });
    check_eq!(b.key(Key::Char('p'), 5), Action::None); // a move happens once
    b.show("/data", files(), Some("alpha.txt"));
    check_eq!(b.key(Key::Char('e'), 5), Action::Edit(String::from("/data/alpha.txt")));
    b.key(Key::PageDown, 5);
    b.key(Key::Down, 5);
    check_eq!(b.chosen().map(|e| e.name.as_str()), Some("zeta.txt"));
    b.key(Key::Home, 5);
    b.key(Key::Up, 5);
    check_eq!(b.chosen().map(|e| e.name.as_str()), Some("apps"));
    check_eq!(b.key(Key::Backspace, 5), Action::Go(String::from("/")));
    // Coming out of a folder the bar is on it; in the root there is no way up.
    b.show("/", vec![entry("system", true, 0), entry("data", true, 0), entry("a.txt", false, 1)], Some("data"));
    check_eq!((b.folder(), b.chosen().map(|e| e.name.as_str())), ("/", Some("data")));
    check_eq!(b.key(Key::Backspace, 5), Action::None);
    check_eq!(b.key(Key::Enter, 5), Action::Go(String::from("/data")));
    check_eq!((b.key(Key::Char('u'), 5), b.key(Key::Char('q'), 5)), (Action::Go(String::from("/")), Action::Quit));

    // Deleting asks first; anything but y leaves it.
    b.show("/data", files(), Some("zeta.txt"));
    check_eq!(b.key(Key::Char('d'), 5), Action::None);
    let (lines, _) = b.render(60, 8);
    check_eq!((row_text(&lines[0]).trim_end(), lines[0][0] >> 8), (" Delete zeta.txt? y: yes, any other key: no", 0x4F));
    check_eq!(b.key(Key::Enter, 5), Action::None);
    check_eq!(row_text(&b.render(60, 8).0[0]).trim_end(), " nothing was deleted");
    check_eq!(b.key(Key::Delete, 5), Action::None);
    check_eq!(b.key(Key::Char('y'), 5), Action::Delete(String::from("/data/zeta.txt")));
    // The list is one shorter: the bar stays on the last line.
    b.show("/data", files().into_iter().filter(|e| e.name != "zeta.txt").collect(), None);
    check_eq!(b.chosen().map(|e| e.name.as_str()), Some("alpha.txt"));

    // A new folder: the name is typed in the status line, with the cursor after it.
    check_eq!(b.key(Key::Char('n'), 5), Action::None);
    typed(&mut b, "pix/");
    check_eq!(b.key(Key::Backspace, 5), Action::None);
    typed(&mut b, "cs");
    let (lines, cursor) = b.render(60, 8);
    check_eq!((row_text(&lines[0]).trim_end(), cursor), (" Name of the new folder: pics", (0, 29)));
    check_eq!(b.key(Key::Enter, 5), Action::MakeFolder(String::from("/data/pics")));
    // Escape drops the question; an empty name too; a bad one is refused.
    b.key(Key::Char('n'), 5);
    typed(&mut b, "x");
    check_eq!((b.key(Key::Escape, 5), b.key(Key::Char('q'), 5)), (Action::None, Action::Quit));
    b.key(Key::Char('n'), 5);
    check_eq!((b.key(Key::Enter, 5), b.key(Key::Char('q'), 5)), (Action::None, Action::Quit));
    b.key(Key::Char('n'), 5);
    typed(&mut b, "..");
    check_eq!(b.key(Key::Enter, 5), Action::None);
    check_eq!(row_text(&b.render(60, 8).0[0]).trim_end(), " not a usable name (no '/', not '.' or '..')");
    // Renaming starts from the old name.
    check_eq!(b.key(Key::Char('r'), 5), Action::None);
    check_eq!(row_text(&b.render(60, 8).0[0]).trim_end(), " New name for alpha.txt: alpha.txt");
    for _ in 0..9 {
        b.key(Key::Backspace, 5);
    }
    typed(&mut b, "beta.md");
    check_eq!(b.key(Key::Enter, 5), Action::Rename(String::from("/data/alpha.txt"), String::from("/data/beta.md")));

    // An empty folder: nothing to open, rename or delete; a long list scrolls with the bar.
    b.show("/empty", Vec::new(), None);
    check_eq!(row_text(&b.render(40, 6).0[0]).trim_end(), " /empty  (empty)");
    for key in [Key::Enter, Key::Char('r'), Key::Char('d'), Key::Down, Key::End, Key::PageDown] {
        check_eq!(b.key(key, 5), Action::None);
    }
    check_eq!(b.key(Key::Char('q'), 5), Action::Quit);
    b.show("/many", (0..50).map(|n| entry(&alloc::format!("f{n:02}"), false, n)).collect(), None);
    b.key(Key::PageDown, 4);
    b.key(Key::PageDown, 4);
    let (lines, _) = b.render(30, 6); // 4 entries fit
    check_eq!((row_text(&lines[1]).trim_end(), row_text(&lines[4]).trim_end(), lines[4][0] >> 8), ("          5  f05", "          8  f08", 0x1F));
    b.key(Key::End, 4);
    check_eq!(row_text(&b.render(30, 6).0[4]).trim_end(), "         49  f49");
    check_eq!(b.render(0, 0).0.len(), 3);
    Ok(())
}

fn mouse_clicks() -> TestResult {
    use crate::display::PixelFormat::Xrgb8888;
    use crate::filemgr::{Action, Browser, Entry};
    use crate::gfx::{Canvas, Rect};
    use crate::input::Key;
    use crate::wm::{self, Desktop, MouseEffect};
    let screen = Rect::new(0, 0, 640, 480);
    let mut desk = Desktop::new();
    // Buttons in a row at the top; one that does not fit is left out.
    let places = desk.set_buttons(&["Terminal", "Files", "Notes"], 640);
    check_eq!(places, [Rect::new(100, 6, 80, 24), Rect::new(188, 6, 56, 24), Rect::new(252, 6, 56, 24)]);
    check_eq!(Desktop::new().set_buttons(&["Terminal", "Files", "Notes"], 250).len(), 2);
    let (a, b) = (desk.open("A", Rect::new(20, 60, 300, 200)), desk.open("B", Rect::new(200, 100, 300, 200)));
    let mut t = TestScreen::new(640, 480, 0, Xrgb8888);
    desk.draw(&Canvas::new(t.pixels.as_mut_ptr(), t.mode));
    check_eq!((t.rgb(100, 6), t.rgb(102, 8), t.rgb(99, 6), t.rgb(180, 6), t.rgb(184, 10)), (0x1F3A5F, wm::TITLE_BAR, wm::BACKGROUND, wm::BACKGROUND, wm::BACKGROUND));
    check!(t.shows_at(108, 10, 'T', 0xFFFFFF, wm::TITLE_BAR) && t.shows_at(196, 10, 'F', 0xFFFFFF, wm::TITLE_BAR));
    // The desktop's colors follow the look. Light and blue: as it was.
    use crate::wm::Palette;
    check_eq!((Palette::of(false, wm::TITLE_BAR), wm::blend(0x102030, 0xF0E0D0, 0), wm::blend(0x102030, 0xF0E0D0, 256), wm::blend(0x000000, 0xFFFFFF, 999), wm::blend(0x000000, 0x804020, 128)), (Palette::PLAIN, 0x102030, 0xF0E0D0, 0xFFFFFF, 0x402010));
    // Dark: a dark background, and white text stays readable on the bars
    // (the bar's brightness, as the eye weighs red, green and blue, is under
    // 112 of 255), and the bar of the window in front differs clearly from
    // the others', for every accent color.
    for (accent, _) in crate::settings::ACCENTS {
        for dark in [false, true] {
            let colors = Palette::of(dark, accent);
            let parts = |c: u32| [(c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF];
            let light = |c: u32| parts(c).iter().sum::<u32>();
            let bright = |c: u32| (299 * parts(c)[0] + 587 * parts(c)[1] + 114 * parts(c)[2]) / 1000;
            check!(bright(colors.title_bar) < 112 && light(colors.border) < 0x120);
            check!(bright(colors.title_bar).abs_diff(bright(colors.title_bar_unfocused)) >= 20);
            check_eq!((dark, light(colors.background) < 0x90), (dark, dark));
            check!(colors.title_bar != colors.background && colors.shadow != colors.title_bar);
        }
    }
    // Drawn with another palette: the background, the buttons, the focused
    // window's bar; and the window that is not in front has the other bar.
    let green = Palette::of(true, 0x2E8B57);
    desk.palette = green;
    desk.draw(&Canvas::new(t.pixels.as_mut_ptr(), t.mode));
    check_eq!((t.rgb(100, 6), t.rgb(102, 8), t.rgb(99, 6), t.rgb(0, 479)), (green.border, green.title_bar, green.background, green.background));
    check_eq!((t.rgb(22 + 150, 63), t.rgb(202 + 150, 103), t.rgb(200 + 300 + 3, 100 + 200 + 3)), (green.title_bar_unfocused, green.title_bar, green.shadow));
    check!(t.shows_at(108, 10, 'T', 0xFFFFFF, green.title_bar));
    desk.palette = Palette::PLAIN;
    desk.draw(&Canvas::new(t.pixels.as_mut_ptr(), t.mode));

    // Move the pointer to a place and press and let go there.
    let click = |desk: &mut Desktop, x: usize, y: usize| {
        desk.mouse(0, 0, 0, screen);
        let p = desk.pointer().unwrap_or_else(|| panic!("no pointer"));
        desk.mouse(0, x as i32 - p.x as i32, y as i32 - p.y as i32, screen);
        let effect = desk.mouse(1, 0, 0, screen);
        desk.mouse(0, 0, 0, screen);
        effect
    };
    // On a button: start what it stands for. Next to it, on the desktop: nothing.
    check_eq!(click(&mut desk, 110, 10), MouseEffect::Launch(0));
    check_eq!(click(&mut desk, 300, 29), MouseEffect::Launch(2));
    check_eq!(click(&mut desk, 184, 10), MouseEffect::Nothing);
    check_eq!(click(&mut desk, 600, 400), MouseEffect::Nothing);
    // Inside the top window: where, counted from the top left of its content.
    let inside = desk.window(b).ok_or("b")?.content();
    check_eq!(click(&mut desk, inside.x, inside.y), MouseEffect::Click { id: b, x: 0, y: 0, raised: false });
    check_eq!(click(&mut desk, inside.x + 17, inside.y + 40), MouseEffect::Click { id: b, x: 17, y: 40, raised: false });
    // In a window that lies lower: it comes up, and the click counts.
    let inside_a = desk.window(a).ok_or("a")?.content();
    check_eq!(click(&mut desk, inside_a.x + 5, inside_a.y + 100), MouseEffect::Click { id: a, x: 5, y: 100, raised: true });
    check_eq!(desk.top(), Some(a));
    // On the frame around the content (the padding, the title bar): no click for the program.
    check_eq!(click(&mut desk, inside_a.x - 2, inside_a.y + 5), MouseEffect::Nothing);
    check_eq!(click(&mut desk, 30, 65), MouseEffect::Nothing);
    // A window over a button gets the click, not the button.
    let c = desk.open("C", Rect::new(90, 0, 200, 100));
    check!(matches!(click(&mut desk, 110, 10), MouseEffect::Nothing | MouseEffect::Click { .. }));
    check_eq!(desk.top(), Some(c));

    // The file manager: a click on an entry puts the bar there, a second one opens it.
    let entry = |name: &str, folder: bool| Entry { name: String::from(name), folder, size: 1 };
    let mut files = Browser::new();
    files.show("/", vec![entry("docs", true), entry("a.txt", false), entry("b.txt", false)], None);
    files.render(40, 8);
    check_eq!(files.key(Key::Click(3, 3), 6), Action::None);
    check_eq!(files.chosen().map(|e| e.name.as_str()), Some("b.txt"));
    check_eq!(files.key(Key::Click(30, 3), 6), Action::Open(String::from("/b.txt")));
    // What opens what: by the ending, in any case.
    use crate::filemgr::{opener, Opener};
    check_eq!(opener("/data/Photo.PNG"), Opener::Picture);
    check_eq!(opener("clip.gif"), Opener::Picture);
    check_eq!(opener("/song.wav"), Opener::Sound);
    check_eq!(opener("/notes.txt"), Opener::Text);
    check_eq!(opener("/wav"), Opener::Text);
    check_eq!(opener("/a.wav.txt"), Opener::Text);
    check_eq!(files.key(Key::Click(0, 1), 6), Action::None);
    check_eq!(files.key(Key::Click(0, 1), 6), Action::Go(String::from("/docs")));
    // On the status line, below the list, or on the line of keys: nothing.
    for (col, row) in [(0, 0), (5, 4), (5, 7), (0, 200)] {
        check_eq!(files.key(Key::Click(col, row), 6), Action::None);
        check_eq!(files.chosen().map(|e| e.name.as_str()), Some("docs"));
    }
    // The editor: a click puts the cursor there, within the text.
    let mut edit = crate::textedit::Editor::new("first\nsecond line\nthird");
    edit.render("f", 40, 10);
    edit.key(Key::Click(3, 2), 9);
    check_eq!(edit.position(), (2, 4));
    edit.key(Key::Click(30, 1), 9);
    check_eq!(edit.position(), (1, 6)); // past the end of the line: at its end
    edit.key(Key::Click(2, 9), 9);
    check_eq!(edit.position(), (3, 3)); // below the text: on the last line
    edit.key(Key::Click(0, 0), 9);
    check_eq!((edit.position(), edit.modified()), ((3, 3), false)); // the status line is not text
    Ok(())
}

fn cpu_facts() -> TestResult {
    use crate::cpu::{clean_name, features, madt_processors, Raw, MAX_PROCESSORS};
    check_eq!(clean_name(b"  Intel(R) Core(TM)   i5-4590 CPU @ 3.30GHz\0\0junk"), "Intel(R) Core(TM) i5-4590 CPU @ 3.30GHz");
    check_eq!((clean_name(b"").as_str(), clean_name(&[0xFF, b'A', 7, b'B']).as_str()), ("", "AB"));
    // This very processor: it has a name, and sse2 (every 64-bit one does).
    check!(!crate::cpu::name().is_empty());
    check!(features(crate::cpu::raw()).contains(&"sse2"));
    check_eq!(features(Raw { one: (0, 0), seven_ebx: 0 }), Vec::<&str>::new());
    check_eq!(features(Raw { one: (1 << 28 | 1 << 31, 1 << 26), seven_ebx: 1 << 5 }), ["sse2", "avx", "avx2", "vm"]);

    // A table of processors: header (44 bytes), then entries.
    let mut table = vec![0u8; 44];
    let mut entry = |kind: u8, body: &[u8]| {
        table.push(kind);
        table.push(body.len() as u8 + 2);
        table.extend_from_slice(body);
    };
    entry(0, &[0, 0, 1, 0, 0, 0]); // processor 0, APIC 0, enabled
    entry(1, &[0; 10]); // an I/O APIC: not a processor
    entry(0, &[1, 2, 1, 0, 0, 0]); // APIC 2, enabled
    entry(0, &[2, 4, 0, 0, 0, 0]); // APIC 4: not usable
    entry(0, &[3, 6, 2, 0, 0, 0]); // APIC 6: can be switched on
    entry(9, &[0, 0, 0x00, 0x01, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0]); // x2APIC 256, enabled
    entry(9, &[0, 0, 0x01, 0x01, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0]); // x2APIC 257: not usable
    check_eq!(madt_processors(&table), [0, 2, 6, 256]);
    // Cut off anywhere, it gives the entries that are whole and reads nothing beyond.
    for len in 0..table.len() {
        let found = madt_processors(&table[..len]);
        check!(found.len() <= 4 && [0u32, 2, 6, 256].starts_with(&found));
    }
    // An entry with a length that cannot be ends the list; a huge table is cut off.
    let mut bad = table.clone();
    bad[45] = 0;
    check_eq!(madt_processors(&bad), Vec::<u32>::new());
    bad[45] = 1;
    check_eq!(madt_processors(&bad), Vec::<u32>::new());
    let mut many = vec![0u8; 44];
    for i in 0..1000u32 {
        many.extend_from_slice(&[0, 8, i as u8, i as u8, 1, 0, 0, 0]);
    }
    check_eq!(madt_processors(&many).len(), MAX_PROCESSORS);
    check!(!crate::cpu::processors().is_empty());
    Ok(())
}

fn smp_jobs() -> TestResult {
    use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::SeqCst};
    // On however many processors are in use (one, unless `cpu start` was given).
    check!(crate::smp::running() >= 1);
    let counts: Vec<AtomicU32> = (0..1000).map(|_| AtomicU32::new(0)).collect();
    let sum = AtomicUsize::new(0);
    for round in 0..20 {
        crate::smp::run(counts.len(), &|n| {
            counts[n].fetch_add(1, SeqCst);
            sum.fetch_add(n, SeqCst);
        });
        check!(counts.iter().all(|c| c.load(SeqCst) == round + 1));
    }
    check_eq!(sum.load(SeqCst), 20 * (999 * 1000 / 2));
    // No pieces: nothing runs. One piece: it gets number 0.
    crate::smp::run(0, &|_| panic!("a job without pieces ran"));
    let only = AtomicUsize::new(usize::MAX);
    crate::smp::run(1, &|n| only.store(n, SeqCst));
    check_eq!(only.load(SeqCst), 0);
    // A job inside a piece (as a copy from the timer interrupt may be)
    // runs on that processor alone, and every piece of both runs once.
    let inner = AtomicUsize::new(0);
    crate::smp::run(8, &|_| crate::smp::run(10, &|n| { inner.fetch_add(n + 1, SeqCst); }));
    check_eq!(inner.load(SeqCst), 8 * 55);
    Ok(())
}

fn smp_choice() -> TestResult {
    let choice = crate::smp::choice;
    // Nothing said: they start.
    check!(choice("", None) && choice("test slot=a", None));
    // What was saved: only "auto off" keeps them waiting.
    check!(!choice("test", Some("auto off")) && !choice("", Some("auto off\n")));
    check!(choice("", Some("auto on\n")) && choice("", Some("")) && choice("", Some("off")));
    // A boot flag wins over what was saved.
    check!(choice("test smp=on", Some("auto off")) && !choice("smp=off", Some("auto on")) && !choice("smp=off", None));
    check!(choice("nosmp=off smps=off", None));
    Ok(())
}

fn web_start_page() -> TestResult {
    use crate::web::{start_page_update, START_PAGE};
    check_eq!(start_page_update(None), Some(START_PAGE)); // none yet: written
    check_eq!(start_page_update(Some(START_PAGE.as_bytes())), None); // current: kept
    // A page its user changed (even by a word) is never replaced.
    let edited = START_PAGE.replace("On this machine", "On this machine test");
    check_eq!(start_page_update(Some(edited.as_bytes())), None);
    check_eq!(start_page_update(Some(b"")), None);
    check!(START_PAGE.contains("https://") && !START_PAGE.contains("not checked"));
    Ok(())
}

fn web_viewer() -> TestResult {
    use crate::web::{resolve, Action, Viewer};
    use alloc::string::ToString;
    // Where links lead: on the disk, and on the web.
    check_eq!(resolve("/site/a/index.html", "b.html"), Ok("/site/a/b.html".to_string()));
    check_eq!(resolve("/site/a/index.html", "../top.html#x"), Ok("/site/top.html".to_string()));
    check_eq!(resolve("/site/a/index.html", "/../../etc"), Ok("/etc".to_string()));
    check_eq!(resolve("http://h:8080/a/b/c.html", "../d.html?q=1"), Ok("http://h:8080/a/d.html?q=1".to_string()));
    check_eq!(resolve("http://h/a/", "/x"), Ok("http://h/x".to_string()));
    check_eq!(resolve("http://h/a/", "http://other.org"), Ok("http://other.org/".to_string()));
    check_eq!(resolve("http://h/a/", "//cdn.org/s"), Ok("http://cdn.org/s".to_string()));
    check_eq!(resolve("http://h/", "https://secure.org/"), Ok("https://secure.org/".to_string()));
    check_eq!(resolve("https://h/a/b.html", "c.html"), Ok("https://h/a/c.html".to_string()));
    check_eq!(resolve("https://h/a/", "//cdn.org/s"), Ok("https://cdn.org/s".to_string()));
    check!(resolve("http://h/", "mailto:someone@example.org").is_err());
    check!(resolve("/a.html", "javascript:void(0)").is_err());
    // What is typed: a path, an address, or words to search for.
    let typed = crate::web::typed_address;
    check_eq!(typed("/site/a.html"), Ok("/site/a.html".to_string()));
    check_eq!(typed("example.org/x"), Ok("http://example.org/x".to_string()));
    check_eq!(typed("10.0.2.2:8080"), Ok("http://10.0.2.2:8080/".to_string()));
    check_eq!(typed("localhost"), Ok("http://localhost/".to_string()));
    check_eq!(typed("honey bees"), Ok("http://frogfind.com/?q=honey%20bees".to_string()));
    check_eq!(typed("rust"), Ok("http://frogfind.com/?q=rust".to_string()));
    check_eq!(typed("what is 2+2? "), Ok("http://frogfind.com/?q=what%20is%202%2B2%3F".to_string()));
    check_eq!(typed("https://en.wikipedia.org/wiki/Bee"), Ok("https://en.wikipedia.org/wiki/Bee".to_string()));
    check!(crate::web::looks_like_html("http://h/", "<!DOCTYPE html><p>x"));
    check!(!crate::web::looks_like_html("http://h/", "just text, 1 < 2"));
    check!(!crate::web::looks_like_html("/notes.txt", "<p>shown as it is</p>"));

    let mut v = Viewer::new();
    let mut body = String::from("<title>Start</title><h1>Top</h1><p><a href=one.html>One</a> and <a href='https://x/'>Secure</a>");
    for i in 0..40 {
        body.push_str(&alloc::format!("<p>line {i}</p>"));
    }
    body.push_str("<p><a href=/last.html>Last</a>");
    v.show("/site/index.html", &body, false, false);
    let (w, h) = (40, 12);
    let lines = v.lines(w);
    check_eq!(v.title(), "Start");
    check_eq!(v.address(), "/site/index.html");
    check_eq!(lines[0].as_str(), "Top");
    check_eq!(lines[2].as_str(), "One and Secure");
    check_eq!(v.link(0), Some("one.html"));
    // Enter without a link chosen does nothing; Tab picks the first one.
    check_eq!(v.key(Key::Enter, w, h), Action::None);
    check_eq!(v.key(Key::Tab, w, h), Action::None);
    check_eq!(v.key(Key::Enter, w, h), Action::Open("/site/one.html".to_string()));
    // The second link is a secure page: it opens like any other.
    check_eq!(v.key(Key::Tab, w, h), Action::None);
    check_eq!(v.key(Key::Enter, w, h), Action::Open("https://x/".to_string()));
    // `f` reads a page from the web through the reader; this one is on the disk.
    check_eq!(v.key(Key::Char('f'), w, h), Action::None);
    let (cells, _) = v.render(w, h);
    let status: String = cells[0].iter().map(|c| (*c & 0xFF) as u8 as char).collect();
    check!(status.starts_with(" f reads a page from the web"));
    // The third link is far down: Tab scrolls to it.
    check_eq!(v.key(Key::Tab, w, h), Action::None);
    let (cells, _) = v.render(w, h);
    let shown: Vec<String> = cells.iter().map(|l| l.iter().map(|c| (*c & 0xFF) as u8 as char).collect::<String>()).collect();
    check!(shown.iter().any(|l| l.starts_with("Last")));
    check_eq!(v.key(Key::Enter, w, h), Action::Open("/last.html".to_string()));
    // Scrolling stays within the page.
    check_eq!(v.key(Key::Home, w, h), Action::None);
    check_eq!(v.key(Key::Up, w, h), Action::None);
    let (cells, _) = v.render(w, h);
    check_eq!(cells[1][0] & 0xFF, b'T' as u16);
    // A click on a link follows it (row 3 of the window is line 2 of the page).
    check_eq!(v.key(Key::Click(1, 3), w, h), Action::Open("/site/one.html".to_string()));
    check_eq!(v.key(Key::Click(5, 3), w, h), Action::None); // " and " is no link
    // Going on and coming back.
    check_eq!(v.key(Key::Backspace, w, h), Action::None); // nothing to go back to
    v.show("/site/one.html", "<p>Page one <a href=index.html>home</a>", false, false);
    check_eq!(v.key(Key::Backspace, w, h), Action::Back("/site/index.html".to_string()));
    v.show("/site/index.html", &body, true, false);
    check_eq!(v.key(Key::Backspace, w, h), Action::None); // the way back was used up
    // `g` asks for an address; one without http:// is a web address.
    check_eq!(v.key(Key::Char('g'), w, h), Action::None);
    for c in "example.org/x".chars() {
        check_eq!(v.key(Key::Char(c), w, h), Action::None);
    }
    let (_, cursor) = v.render(w, h);
    check_eq!(cursor, (0, 8 + 13));
    check_eq!(v.key(Key::Enter, w, h), Action::Open("http://example.org/x".to_string()));
    check_eq!(v.key(Key::Char('r'), w, h), Action::Reload("/site/index.html".to_string()));
    check_eq!(v.key(Key::Char('q'), w, h), Action::Quit);
    // Plain text is shown as it is, and a narrow window gets the page anew.
    v.show("/notes.txt", "a <b>  c\nnext", false, false);
    check_eq!(v.lines(40), alloc::vec!["a <b>  c".to_string(), "next".to_string()]);
    check_eq!(v.lines(10).len(), 2);
    Ok(())
}

fn text_tools() -> TestResult {
    use crate::textops::*;
    check_eq!(sort_lines("pear\napple\npear\nfig", false, false), "apple\nfig\npear\npear\n");
    check_eq!(sort_lines("pear\napple\npear\nfig", true, true), "pear\nfig\napple\n");
    check_eq!(sort_lines("", false, false), "");
    let text = "one\ntwo\nthree\nfour\n";
    check_eq!(head(text, 2), "one\ntwo\n");
    check_eq!(head(text, 9), text);
    check_eq!(head(text, 0), "");
    check_eq!(tail(text, 2), "three\nfour\n");
    check_eq!(tail(text, 4), text);
    check_eq!(tail(text, 9), text);
    check_eq!(tail("a\nb", 1), "b");
    check_eq!(tail("", 3), "");
    check_eq!(count(text), (4, 4, 19));
    check_eq!(count("no end"), (1, 2, 6));
    check_eq!(count(""), (0, 0, 0));
    check_eq!(count("\n\n"), (2, 0, 2));
    let found: Vec<(usize, &str)> = grep("Bee\nbee hive\nwasp\n", "bee", false).collect();
    check_eq!(found, alloc::vec![(2, "bee hive")]);
    let found: Vec<(usize, &str)> = grep("Bee\nbee hive\nwasp\n", "BEE", true).collect();
    check_eq!(found, alloc::vec![(1, "Bee"), (2, "bee hive")]);
    check!(contains("anything", "", true) && !contains("", "x", true));
    check!(is_binary(b"ab\0c") && !is_binary(b"text\n"));
    check_eq!(parse_count(&["f"]), Some((10, "f")));
    check_eq!(parse_count(&["-n", "3", "f"]), Some((3, "f")));
    check_eq!(parse_count(&["-5", "f"]), Some((5, "f")));
    check_eq!(parse_count(&["-n", "x", "f"]), None);
    check_eq!(parse_count(&[]), None);
    Ok(())
}

fn do_plan() -> TestResult {
    use crate::doplan::{parse, refused, MAX_COMMANDS};
    let lines = |l: &[&str]| l.iter().map(|s| String::from(*s)).collect::<Vec<String>>();
    let (cmds, notes) = parse(&lines(&["I will make the folder.", "$ mkdir /photos", "  $ echo hi > /photos/a.txt", "$ ", "$x", "", "Done."]));
    check_eq!(cmds, lines(&["mkdir /photos", "echo hi > /photos/a.txt"]));
    check_eq!(notes, lines(&["I will make the folder.", "$x", "", "Done."]));
    // Bounded: at most MAX_COMMANDS, no control characters, no endless lines.
    let many: Vec<String> = (0..30).map(|i| alloc::format!("$ echo {i}")).collect();
    check_eq!(parse(&many).0.len(), MAX_COMMANDS);
    check!(parse(&lines(&["$ echo a\u{1b}[2J"])).0.is_empty());
    check!(parse(&[alloc::format!("$ echo {}", "x".repeat(300))]).0.is_empty());
    // What a plan may never run.
    for cmd in ["install sata0 --erase", "update", "reboot", "shutdown", "crash", "ai off", "remote on", "httpd on", "net off", "do it again", "cpu auto off", "desktop off", "layout us"] {
        check!(refused(cmd).is_some());
    }
    for cmd in ["mkdir /a", "echo hi > /a/b.txt", "ls", "cpu", "cpu test", "desktop", "rm /a/b.txt", "grep -i x /"] {
        check!(refused(cmd).is_none());
    }
    Ok(())
}

fn monitor_render() -> TestResult {
    use crate::monitor::{bar, bytes, render, Sample};
    check_eq!(bar(0, 100, 10), "[..........]");
    check_eq!(bar(50, 100, 10), "[#####.....]");
    check_eq!(bar(100, 100, 10), "[##########]");
    check_eq!(bar(500, 100, 10), "[##########]");
    check_eq!(bar(5, 0, 4), "[....]");
    check_eq!(bytes(512), "512 B");
    check_eq!(bytes(1536), "1.5 KiB");
    check_eq!(bytes(3 << 20), "3.0 MiB");
    let before = Sample { micros: 1_000_000, tsc: 1000, busy: alloc::vec![0, 100], heap_size: 1 << 20, ..Sample::default() };
    let now = Sample {
        micros: 2_000_000,
        tsc: 2000,
        busy: alloc::vec![1000, 350],
        heap_used: 256 << 10,
        heap_size: 1 << 20,
        rx_bytes: 2048,
        tx_bytes: 0,
        threads: alloc::vec![(String::from("main"), String::from("running")), (String::from("net"), String::from("waiting"))],
        ..Sample::default()
    };
    let lines: Vec<String> = render(&before, &now, 60).into_iter().map(|(text, _)| text).collect();
    check!(lines.iter().all(|l| l.chars().count() <= 60));
    check!(lines.iter().any(|l| l == " Processors: 3 in use"));
    check!(lines.iter().any(|l| l.starts_with("  cpu 1  [") && l.ends_with("100% on jobs")));
    check!(lines.iter().any(|l| l.starts_with("  cpu 2  [") && l.ends_with(" 25% on jobs")));
    check!(lines.iter().any(|l| l.contains("256.0 KiB of 1.0 MiB")));
    check!(lines.iter().any(|l| l.starts_with("  in  2.0 KiB/s  (2.0 KiB so far)   out 0 B/s")));
    check!(lines.iter().any(|l| l == " Threads: 2"));
    check!(lines.iter().any(|l| l.starts_with("  net ") && l.ends_with("waiting")));
    // A narrow window: nothing wider than it.
    check!(render(&before, &now, 20).iter().all(|(l, _)| l.chars().count() <= 30));
    Ok(())
}

fn time_zones() -> TestResult {
    use crate::time::{local, offset, parse_zone, zone_name, Zone};
    check_eq!(parse_zone("utc"), Some(Zone::Utc));
    check_eq!(parse_zone(" CET\n"), Some(Zone::Cet));
    check_eq!(parse_zone("+05:30"), Some(Zone::Fixed(330)));
    check_eq!(parse_zone("-3"), Some(Zone::Fixed(-180)));
    check_eq!(parse_zone("+00:00"), Some(Zone::Utc));
    for bad in ["", "+", "+15", "+14:30", "+1:60", "5", "CETT", "+a:00", "+123"] {
        check_eq!(parse_zone(bad), None);
    }
    check_eq!(zone_name(Zone::Fixed(-570)), "UTC-09:30");
    check_eq!(zone_name(Zone::Cet), "CET");
    // What is saved comes back.
    for zone in [Zone::Utc, Zone::Cet, Zone::Fixed(330), Zone::Fixed(-570)] {
        check_eq!(parse_zone(&zone_name(zone)), Some(zone));
    }
    // EU summer time 2026: from 29 March 01:00 UTC to 25 October 01:00 UTC.
    let spring = crate::time::days_from_civil(2026, 3, 29) as u64 * 86400 + 3600;
    let autumn = crate::time::days_from_civil(2026, 10, 25) as u64 * 86400 + 3600;
    check_eq!(offset(Zone::Cet, spring - 1).0, 60);
    check_eq!(offset(Zone::Cet, spring).0, 120);
    check_eq!(offset(Zone::Cet, autumn - 1), (120, String::from("CEST")));
    check_eq!(offset(Zone::Cet, autumn), (60, String::from("CET")));
    // 2026-11-18 19:05:31 UTC
    let t = crate::time::days_from_civil(2026, 11, 18) as u64 * 86400 + 19 * 3600 + 5 * 60 + 31;
    check_eq!(local(Zone::Cet, t), "2026-11-18 20:05:31 CET");
    check_eq!(local(Zone::Utc, t), "2026-11-18 19:05:31 UTC");
    check_eq!(local(Zone::Fixed(330), t), "2026-11-19 00:35:31 UTC+05:30");
    check_eq!(crate::clock::text(Zone::Cet, t), "Wed 18 Nov 20:05");
    check_eq!(crate::clock::text(Zone::Utc, 0), "Thu 1 Jan 00:00");
    // On the desktop: right of the buttons, and only where it fits.
    let mut desk = crate::wm::Desktop::new();
    desk.set_buttons(&["Terminal"], 640);
    let first = desk.set_clock("Wed 18 Nov 20:05");
    check!(first.is_some_and(|r| r.x + r.width <= 640 && r.x > 180));
    check_eq!(desk.set_clock("Wed 18 Nov 20:05"), None); // nothing changed
    check!(desk.set_clock("Wed 18 Nov 20:06").is_some());
    let mut narrow = crate::wm::Desktop::new();
    narrow.set_buttons(&["Terminal", "Files"], 300);
    check_eq!(narrow.set_clock("Wed 18 Nov 20:05"), None); // does not fit
    Ok(())
}

fn pictures() -> TestResult {
    use crate::image::{decode, encode_bmp, fit, Image};
    // A BMP written here comes back the same (3 pixels wide: the lines need padding).
    let colors = [0xFF0000, 0x00FF00, 0x0000FF, 0x123456, 0xFFFFFF, 0x000000];
    let bmp = encode_bmp(3, 2, |x, y| colors[y * 3 + x]);
    check_eq!(bmp.len(), 54 + 12 * 2);
    check_eq!(decode(&bmp), Ok(Image { width: 3, height: 2, pixels: colors.to_vec() }));
    // Stored from the bottom (positive height), as most programs write it.
    let mut bottom_up = bmp.clone();
    bottom_up[22..26].copy_from_slice(&2i32.to_le_bytes());
    check_eq!(decode(&bottom_up).map(|i| i.pixels), Ok(alloc::vec![0x123456, 0xFFFFFF, 0x000000, 0xFF0000, 0x00FF00, 0x0000FF]));
    // PPM with a comment.
    let ppm = b"P6\n# made by hand\n2 1\n255\n\xff\x00\x00\x00\x00\xff";
    check_eq!(decode(ppm), Ok(Image { width: 2, height: 1, pixels: alloc::vec![0xFF0000, 0x0000FF] }));
    // Damaged or cut off anywhere: an error, never a crash.
    for end in 0..bmp.len() {
        check!(decode(&bmp[..end]).is_err());
    }
    for end in 0..ppm.len() {
        check!(decode(&ppm[..end]).is_err());
    }
    check!(decode(b"GIF89a").is_err());
    check!(decode(b"P6 5000 5000 255 ").is_err()); // too large
    check!(decode(b"P6 2 1 65535 ").is_err());
    let mut huge = bmp.clone();
    huge[18..22].copy_from_slice(&100_000i32.to_le_bytes());
    check!(decode(&huge).is_err());
    let mut negative = bmp.clone();
    negative[18..22].copy_from_slice(&(-3i32).to_le_bytes());
    check!(decode(&negative).is_err());
    // Fitting: as large as fits, at most twice the size.
    check_eq!(fit(1920, 1080, 640, 480), (640, 360, 33));
    check_eq!(fit(100, 50, 640, 480), (200, 100, 200));
    check_eq!(fit(640, 480, 640, 480), (640, 480, 100));
    check_eq!(fit(10_000, 1, 100, 100), (100, 1, 1));
    check_eq!(fit(0, 5, 100, 100), (0, 0, 0));
    // A PNG (palette, 4 bits) made by ImageMagick, through the same door as the others.
    // A JPEG made on every processor (rows of blocks) is the same as one made in order.
    let jpg: &[u8] = include_bytes!("../../beenet/testdata/jphoto.jpg");
    let parallel = decode(jpg).map_err(String::from)?;
    let (w, h, serial) = beenet::jpeg::decode(jpg).map_err(String::from)?;
    check_eq!((parallel.width, parallel.height), (w, h));
    check!(parallel.pixels == serial);
    check_eq!(crate::image::dimensions(jpg), Some((160, 120)));
    check_eq!(crate::filemgr::opener("/photos/Bee.JPG"), crate::filemgr::Opener::Picture);
    // An MJPEG video (ffmpeg): its frames are pictures for the same decoder.
    let clip: &[u8] = include_bytes!("../../beenet/testdata/clip.avi");
    let avi = beenet::avi::parse(clip).map_err(String::from)?;
    check!(avi.is_mjpeg() && avi.frames.len() == 10 && avi.sound.is_some());
    let frame = decode(avi.frame(clip, 9).unwrap_or(&[])).map_err(String::from)?;
    check_eq!((frame.width, frame.height), (64, 48));
    check_eq!(crate::filemgr::opener("/films/Bees.AVI"), crate::filemgr::Opener::Video);
    let png = decode(include_bytes!("../../beenet/testdata/pal.png")).map_err(String::from)?;
    check_eq!((png.width, png.height), (37, 23));
    check!(decode(&include_bytes!("../../beenet/testdata/pal.png")[..100]).is_err());
    // A PNG made on every processor (pieces compressed apart) reads back the same.
    let colors = |x: usize, y: usize| if (x / 9 + y / 7) % 3 == 0 { 0x203040 } else { ((x * 7) as u32 & 0xFF) << 16 | ((y * 3) as u32 & 0xFF) << 8 | (x ^ y) as u32 & 0xFF };
    let png = crate::image::encode_png(173, 61, &colors);
    let back = decode(&png).map_err(String::from)?;
    check_eq!((back.width, back.height), (173, 61));
    check!(back.pixels.iter().enumerate().all(|(i, p)| *p == colors(i % 173, i / 173)));
    check!(png.len() < 173 * 61 * 3 / 2);
    // An animated GIF (ImageMagick): the first frame, through the same door.
    let gif = decode(include_bytes!("../../beenet/testdata/anim.gif")).map_err(String::from)?;
    check_eq!((gif.width, gif.height), (40, 30));
    check_eq!(gif.pixels[0], 0x000080); // navy
    check_eq!(beenet::gif::decode(include_bytes!("../../beenet/testdata/anim.gif")).map(|g| g.frames.len()), Ok(5));
    Ok(())
}

fn wallpaper() -> TestResult {
    use crate::image::cover_pixel;
    // Same shape: one to one, corners to corners.
    check_eq!(cover_pixel(100, 50, 200, 100, 0, 0), (0, 0));
    check_eq!(cover_pixel(100, 50, 200, 100, 199, 99), (99, 49));
    // A square picture on a wide screen: scaled to the width, the top and
    // bottom cut off evenly.
    check_eq!(cover_pixel(100, 100, 200, 100, 0, 0), (0, 25));
    check_eq!(cover_pixel(100, 100, 200, 100, 199, 99), (99, 74));
    // A tall screen: the sides are cut off.
    check_eq!(cover_pixel(100, 100, 100, 200, 0, 0), (25, 0));
    // Every pixel of the screen comes from inside the picture.
    for (w, h, rw, rh) in [(3, 7, 640, 480), (1920, 1080, 800, 600), (1, 1, 5, 5), (640, 480, 1, 1)] {
        for (x, y) in [(0, 0), (rw - 1, 0), (0, rh - 1), (rw - 1, rh - 1)] {
            let (sx, sy) = cover_pixel(w, h, rw, rh, x, y);
            check!(sx < w && sy < h);
        }
    }
    // Drawn behind the windows.
    let format = crate::display::PixelFormat::Xrgb8888;
    let (Some(screen), Some(paper)) = (crate::gfx::Surface::new(320, 240, format), crate::gfx::Surface::new(320, 240, format)) else {
        return Err(String::from("no memory for the test"));
    };
    paper.canvas().fill_rect(paper.canvas().bounds(), 0x336699);
    let mut desk = crate::wm::Desktop::new();
    desk.open("Window", crate::gfx::Rect::new(100, 100, 100, 80));
    desk.draw_with(&screen.canvas(), Some(&paper.canvas()), |_, _| {});
    check_eq!(screen.canvas().pixel(5, 5), 0x336699);
    check!(screen.canvas().pixel(150, 150) != 0x336699); // the window covers it
    desk.draw_with(&screen.canvas(), None, |_, _| {});
    check_eq!(screen.canvas().pixel(5, 5), crate::wm::BACKGROUND);
    Ok(())
}

fn vnc_parts() -> TestResult {
    use crate::vnc::{changed_tiles, Keys, TILE};
    let mut keys = Keys::default();
    check_eq!(keys.event(true, b'a' as u32), Some(Key::Char('a')));
    check_eq!(keys.event(false, b'a' as u32), None); // letting go types nothing
    check_eq!(keys.event(true, 0xE9), Some(Key::Char('é'))); // no layout applies
    check_eq!(keys.event(true, 0xFF0D), Some(Key::Enter));
    // Control held: letters become Ctrl+letter, until it is let go.
    check_eq!(keys.event(true, 0xFFE3), None);
    check_eq!(keys.event(true, b'C' as u32), Some(Key::Ctrl('c')));
    check_eq!(keys.event(true, b'1' as u32), Some(Key::Char('1')));
    check_eq!(keys.event(false, 0xFFE3), None);
    check_eq!(keys.event(true, b'c' as u32), Some(Key::Char('c')));
    // Alt+Tab: the next window.
    check_eq!(keys.event(true, 0xFFE9), None);
    check_eq!(keys.event(true, 0xFF09), Some(Key::NextWindow));
    check_eq!(keys.event(false, 0xFFE9), None);
    check_eq!(keys.event(true, 0xFF09), Some(Key::Tab));
    check_eq!(keys.event(true, 0xFFBE), None); // F1: nothing yet
    // Super (0xFFEB): the desktop's shortcuts; with Shift too. Shift+Page Up looks back.
    use crate::input::SuperKey;
    check_eq!(keys.event(true, 0xFFEB), None);
    check_eq!(keys.event(true, 0x20), Some(Key::Super(SuperKey::Char(' '), false)));
    check_eq!(keys.event(true, b'2' as u32), Some(Key::Super(SuperKey::Char('2'), false)));
    check_eq!(keys.event(true, 0xFFE1), None);
    check_eq!(keys.event(true, 0xFF53), Some(Key::Super(SuperKey::Right, true)));
    check_eq!(keys.event(false, 0xFFEB), None);
    check_eq!(keys.event(true, 0xFF55), Some(Key::ScrollBack(true)));
    check_eq!(keys.event(false, 0xFFE1), None);
    check_eq!(keys.event(true, 0xFF55), Some(Key::PageUp));
    // Tiles: everything the first time, then only what changed.
    let (w, h) = (150, 70); // 3 x 2 tiles, the last ones narrower
    let old = alloc::vec![0u32; w * h];
    check_eq!(changed_tiles(&[], &old, w, h).len(), 6);
    check!(changed_tiles(&old, &old, w, h).is_empty());
    let mut new = old.clone();
    new[66 * w + 149] = 0xFFFFFF; // bottom right corner
    check_eq!(changed_tiles(&old, &new, w, h), alloc::vec![(2 * TILE, TILE, w - 2 * TILE, h - TILE)]);
    new[0] = 1;
    check_eq!(changed_tiles(&old, &new, w, h).len(), 2);
    Ok(())
}

fn accounts() -> TestResult {
    use crate::users::{format_all, hash_password, needs_admin, parse, valid_name, User};
    let alice = User::new("alice", &["admin"], "0123456789abcdef", "s3cret-bee");
    let bob = User::new("bob", &[], "fedcba9876543210", "hunter22");
    check!(alice.password_ok("s3cret-bee") && !alice.password_ok("s3cret-bef") && !alice.password_ok(""));
    check!(alice.is_admin() && !bob.is_admin());
    // The same password with another salt gives another hash; the password itself is never in the file.
    check!(hash_password("0123456789abcdef", "x") != hash_password("0123456789abcdee", "x"));
    let text = format_all(&[alice.clone(), bob.clone()]);
    check!(!text.contains("s3cret") && !text.contains("hunter"));
    check_eq!(parse(&text), alloc::vec![alice.clone(), bob.clone()]);
    // Damaged or doubled lines give nobody anything.
    let damaged = alloc::format!("{text}eve:admin:nothex!!nothex!!:00\nalice:admin:0123456789abcdef:{}\nBad:admin:0123456789abcdef:{}\njunk\n", "0".repeat(64), "0".repeat(64));
    check_eq!(parse(&damaged).len(), 2);
    check!(valid_name("bart") && valid_name("a-b_9") && !valid_name("Bart") && !valid_name("9lives") && !valid_name("") && !valid_name("a:b"));
    check!(!valid_name("seventeen-letters"));
    // What needs an admin: changing the system; looking does not.
    for (cmd, args) in [("reboot", &[][..]), ("install", &[]), ("useradd", &["x"]), ("vnc", &["on"]), ("net", &["off"]), ("passwd", &["bob"]), ("timezone", &["CET"]), ("cpu", &["auto", "off"])] {
        check!(needs_admin(cmd, args));
    }
    for (cmd, args) in [("vnc", &[][..]), ("net", &[]), ("ls", &["/"]), ("passwd", &[]), ("cpu", &["test"]), ("display", &["speed"]), ("whoami", &[]), ("timezone", &[])] {
        check!(!needs_admin(cmd, args));
    }
    // Who may change what: your home, the shared rest; /system and others'
    // homes only for admins; reading is not checked here at all.
    use crate::users::owner_blocking;
    let some = |u: &User| Some(u.clone());
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/home/bob/notes.txt"), None);
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/home/bob"), None);
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/data/shared.txt"), None);
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/apps/ls.wasm"), Some(String::from("the admins")));
    check_eq!(owner_blocking(some(&bob).as_ref(), true, "/apps/ls.wasm"), None);
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/home/alice/x"), Some(String::from("alice")));
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/home/bobby/x"), Some(String::from("bobby")));
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/system/users"), Some(String::from("the admins")));
    check_eq!(owner_blocking(some(&bob).as_ref(), false, "/home"), Some(String::from("the admins")));
    check_eq!(owner_blocking(None, false, "/home/bob/x"), Some(String::from("bob")));
    check_eq!(owner_blocking(some(&alice).as_ref(), true, "/home/bob/x"), None);
    check_eq!(owner_blocking(some(&alice).as_ref(), true, "/system/users"), None);
    Ok(())
}

/// A WAV file as a test makes it: `fmt ` then other chunks then `data`.
fn wav_file(channels: u16, rate: u32, bits: u16, data: &[u8], extra: &[u8]) -> Vec<u8> {
    let mut f = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    f.extend_from_slice(&16u32.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes());
    f.extend_from_slice(&(rate * channels as u32 * bits as u32 / 8).to_le_bytes());
    f.extend_from_slice(&(channels * bits / 8).to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    f.extend_from_slice(extra);
    f.extend_from_slice(b"data");
    f.extend_from_slice(&(data.len() as u32).to_le_bytes());
    f.extend_from_slice(data);
    let size = (f.len() - 8) as u32;
    f[4..8].copy_from_slice(&size.to_le_bytes());
    f
}

fn sound_files() -> TestResult {
    use crate::sound::{frequency, parse_wav, sin_turns, tone};
    // 16-bit mono at 24 kHz, after a LIST chunk of odd size (padded).
    let samples: Vec<u8> = [0i16, 1000, -1000, 2000].iter().flat_map(|v| v.to_le_bytes()).collect();
    let file = wav_file(1, 24_000, 16, &samples, b"LIST\x03\0\0\0abc\0");
    let wav = parse_wav(&file).map_err(String::from)?;
    check_eq!((wav.rate, wav.channels, wav.bits, wav.frames()), (24_000, 1, 16, 4));
    // Twice the rate: every other frame lies halfway; mono goes to both sides.
    let out = wav.to_48k();
    check_eq!(out.len(), 8 * 4);
    let left = |i: usize| i16::from_le_bytes([out[i * 4], out[i * 4 + 1]]);
    let right = |i: usize| i16::from_le_bytes([out[i * 4 + 2], out[i * 4 + 3]]);
    check_eq!((left(0), left(1), left(2), left(3), left(4)), (0, 500, 1000, 0, -1000));
    check_eq!(right(2), 1000);
    // 8-bit stereo: 128 is silence, 255 nearly full.
    let wav = parse_wav(&wav_file(2, 48_000, 8, &[128, 255, 0, 128], &[])).map_err(String::from)?;
    let out = wav.to_48k();
    check_eq!(out.len(), 8);
    check_eq!(i16::from_le_bytes([out[0], out[1]]), 0);
    check_eq!(i16::from_le_bytes([out[2], out[3]]), 127 << 8);
    check_eq!(i16::from_le_bytes([out[4], out[5]]), -32768);
    // Refused: not a WAV, float samples, 24 bits; cut anywhere: never a panic.
    check!(parse_wav(b"hello").is_err());
    let mut float = wav_file(1, 8000, 16, &samples, &[]);
    float[20] = 3;
    check!(parse_wav(&float).is_err());
    check!(parse_wav(&wav_file(1, 8000, 24, &samples, &[])).is_err());
    let file = wav_file(2, 44_100, 16, &samples, &[]);
    for end in 0..file.len() {
        if let Ok(w) = parse_wav(&file[..end]) {
            check!(w.frames() <= 2);
            let _ = w.to_48k();
        }
    }
    // Sine: right at the quarter turns, close in between.
    for (t, want) in [(0.0f32, 0.0f32), (0.25, 1.0), (0.5, 0.0), (0.75, -1.0), (1.0 / 12.0, 0.5), (-0.25, -1.0), (2.125, 0.707_107)] {
        check!((sin_turns(t) - want).abs() < 0.002);
    }
    // A tone: the right length, silent at both ends, as many waves as asked.
    let t = tone(1000, 100, 50);
    check_eq!(t.len(), 4800 * 4);
    let sample = |i: usize| i16::from_le_bytes([t[i * 4], t[i * 4 + 1]]);
    check!(sample(0).abs() < 100 && sample(4799).abs() < 300);
    let peak = (0..4800).map(|i| sample(i).unsigned_abs()).max().unwrap_or(0);
    check!((16_000..=16_400).contains(&peak));
    let crossings = (1..4800).filter(|&i| (sample(i - 1) < 0) != (sample(i) < 0)).count();
    check!((198..=202).contains(&crossings)); // 100 waves, two crossings each
    // Notes.
    check_eq!(frequency("a4"), Some(440));
    check_eq!(frequency("A5"), Some(880));
    check_eq!(frequency("c5"), Some(523));
    check_eq!(frequency("a#4"), frequency("bb4"));
    check_eq!(frequency("a#4"), Some(466));
    check_eq!(frequency("c0"), Some(16));
    check_eq!(frequency("1000"), Some(1000));
    check_eq!(frequency("5"), None);
    check_eq!(frequency("h4"), None);
    check_eq!(frequency("a9"), None);
    check_eq!(frequency("b"), None);
    // Tunes: notes with and without lengths, rests; saved and read back the same.
    use crate::sound::{encode_wav, parse_tune, render_tune};
    let tune = parse_tune(&["c5", "r:100", "a4:500", "440:10"]).map_err(String::from)?;
    check_eq!(tune, alloc::vec![(Some(523), 250), (None, 100), (Some(440), 500), (Some(440), 10)]);
    let frames = render_tune(&tune, 50);
    check_eq!(frames.len(), 48 * (250 + 100 + 500 + 10) * 4);
    check!(frames[48 * 250 * 4..48 * 350 * 4].iter().all(|b| *b == 0)); // the rest is silent
    let back = parse_wav(&encode_wav(&frames)).map_err(String::from)?;
    check_eq!((back.rate, back.channels, back.bits), (48_000, 2, 16));
    check!(back.to_48k() == frames);
    check!(parse_tune(&[]).is_err());
    check!(parse_tune(&["c5:5"]).is_err());
    check!(parse_tune(&["x5"]).is_err());
    check!(parse_tune(&["c5:10000"; 7]).is_err()); // over 60 s
    Ok(())
}

fn sound_routes() -> TestResult {
    use crate::sound::{connections, output_use, route, verb, verb16, Kind, Node};
    let node = |nid: u8, kind: Kind, caps: u32, inputs: &[u8], config: u32| Node { nid, kind, caps, inputs: inputs.to_vec(), config, pin_caps: 1 << 4 };
    // Like a laptop codec: the speaker through a mixer, the headphones
    // through a selector that offers a digital converter first, and a
    // mixer that feeds itself through another.
    let nodes = [
        node(0x02, Kind::Output, 0, &[], 0),
        node(0x03, Kind::Output, 0, &[], 0),
        node(0x06, Kind::Output, 1 << 9, &[], 0), // digital
        node(0x0c, Kind::Mixer, 0, &[0x0b, 0x02], 0),
        node(0x0b, Kind::Mixer, 0, &[0x0c], 0),
        node(0x0d, Kind::Selector, 0, &[0x06, 0x0e], 0),
        node(0x0e, Kind::Mixer, 0, &[0x03], 0),
        node(0x14, Kind::Pin, 0, &[0x0c], 0x9017_0110),
        node(0x21, Kind::Pin, 0, &[0x0d], 0x0221_1020),
        node(0x1e, Kind::Pin, 0, &[0x06], 0x4000_0000),
        node(0x1f, Kind::Pin, 0, &[0x0b], 0x0000_0000),
    ];
    check_eq!(route(&nodes, 0x14), Some(alloc::vec![(0x14, 0), (0x0c, 1), (0x02, 0)]));
    check_eq!(route(&nodes, 0x21), Some(alloc::vec![(0x21, 0), (0x0d, 1), (0x0e, 0), (0x03, 0)]));
    check_eq!(route(&nodes, 0x1e), None); // only a digital converter
    check_eq!(route(&nodes, 0x1f), Some(alloc::vec![(0x1f, 0), (0x0b, 0), (0x0c, 1), (0x02, 0)]));
    check_eq!(output_use(0x9017_0110), Some("speaker"));
    check_eq!(output_use(0x0221_1020), Some("headphones"));
    check_eq!(output_use(0x0000_4010), Some("line out"));
    check_eq!(output_use(0x4000_0000), None); // no connection
    check_eq!(output_use(0x02a1_1030), None); // a microphone
    check_eq!(Kind::from_caps(0x0040_0000), Kind::Pin);
    // Connection lists: short form with a range (2, 5..7, 10, 9), long form.
    check_eq!(connections(5, |o| if o == 0 { 0x0a87_0502 } else { 0x0000_0009 }), alloc::vec![2, 5, 6, 7, 10, 9]);
    check_eq!(connections(0x80 | 3, |o| if o == 0 { 0x0014_0013 } else { 0x0000_0015 }), alloc::vec![0x13, 0x14, 0x15]);
    check_eq!(connections(0x7F, |_| 0x8181_8181).len() <= 32, true);
    // Verbs as the specification lays them out.
    check_eq!(verb(0, 0x14, 0x707, 0x40), 0x0147_0740);
    check_eq!(verb16(2, 0x02, 0x3, 0xB04A), 0x2023_B04A);
    Ok(())
}

fn file_icons() -> TestResult {
    use crate::icons::{first_frame, step, thumbnail, Grid, CELL_H, CELL_W, THUMB};
    use crate::image::Image;
    // A video's thumbnail is its first picture.
    let red = beenet::jpeg::encode(16, 8, 90, |_, _| 0xFF0000);
    let blue = beenet::jpeg::encode(16, 8, 90, |_, _| 0x0000FF);
    let mut avi = beenet::avi::Writer::new(16, 8, 100_000);
    avi.frame(&red);
    avi.frame(&blue);
    let video = avi.finish();
    check_eq!(first_frame(&video), Some(red.clone()));
    check_eq!(first_frame(&red), None); // not a video
    check_eq!(first_frame(&video[..40]), None); // cut short
    // 640 x 400 pixels: 5 columns of 112 (80 left over, 40 on each side), 3 rows.
    let grid = Grid::new(640, 400);
    check_eq!(grid, Grid { cols: 5, rows: 3, left: 40 });
    check_eq!(Grid::new(50, 50), Grid { cols: 1, rows: 1, left: 0 });
    // Arrows in a grid of 5 columns, 12 entries (the last row has 2).
    check_eq!(step(0, Key::Left, 5, 3, 12), Some(0));
    check_eq!(step(0, Key::Right, 5, 3, 12), Some(1));
    check_eq!(step(11, Key::Right, 5, 3, 12), Some(11));
    check_eq!(step(7, Key::Up, 5, 3, 12), Some(2));
    check_eq!(step(2, Key::Up, 5, 3, 12), Some(2));
    check_eq!(step(2, Key::Down, 5, 3, 12), Some(7));
    check_eq!(step(8, Key::Down, 5, 3, 12), Some(11)); // the row below is short
    check_eq!(step(11, Key::Down, 5, 3, 12), Some(11));
    check_eq!(step(3, Key::End, 5, 3, 12), Some(11));
    check_eq!(step(3, Key::Enter, 5, 3, 12), None);
    check_eq!(step(0, Key::Down, 5, 3, 0), Some(0));
    // Scrolling by whole rows; clicks to entries.
    check_eq!(grid.top_for(4, 0), 0);
    check_eq!(grid.top_for(15, 0), 5);
    check_eq!(grid.top_for(2, 10), 0);
    check_eq!(grid.cell_at(40, 22, 0, 12), Some(0));
    check_eq!(grid.cell_at(40 + CELL_W + 5, 22 + CELL_H + 5, 0, 12), Some(6));
    check_eq!(grid.cell_at(40 + 2 * CELL_W, 22 + 2 * CELL_H, 0, 12), None); // past the last
    check_eq!(grid.cell_at(30, 50, 0, 12), None);
    check_eq!(grid.cell_at(40, 22, 5, 12), Some(5));
    // Thumbnails: shrunk to fit, the shape kept, colors averaged; small ones kept.
    let wide = Image { width: 256, height: 128, pixels: (0..256 * 128).map(|i| if (i % 256) < 128 { 0xFF0000 } else { 0x0000FF }).collect() };
    let t = thumbnail(&wide);
    check_eq!((t.width, t.height), (THUMB, THUMB / 2));
    check_eq!((t.pixels[0], t.pixels[THUMB - 1]), (0xFF0000, 0x0000FF));
    let grey = Image { width: 2, height: 2, pixels: alloc::vec![0x000000, 0xFFFFFF, 0xFFFFFF, 0x000000] };
    check_eq!(thumbnail(&grey).pixels, grey.pixels);
    let tall = Image { width: 10, height: 1000, pixels: alloc::vec![0x101010; 10_000] };
    check_eq!((thumbnail(&tall).width, thumbnail(&tall).height), (1, THUMB));
    let checker = Image { width: 128, height: 128, pixels: (0..128 * 128).map(|i| if (i % 128 + i / 128) % 2 == 0 { 0xFFFFFF } else { 0 }).collect() };
    check!(thumbnail(&checker).pixels.iter().all(|p| *p == 0x7F7F7F));
    // Picture sizes from the file header only.
    check_eq!(crate::image::dimensions(include_bytes!("../../beenet/testdata/pal.png")), Some((37, 23)));
    check_eq!(crate::image::dimensions(include_bytes!("../../beenet/testdata/anim.gif")), Some((40, 30)));
    check_eq!(crate::image::dimensions(b"hello"), None);
    Ok(())
}

fn tls_crypto() -> TestResult {
    use beenet::crypto::{hkdf_expand, hkdf_extract, x25519, x25519_public, Gcm};
    let hex = |s: &str| -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0)).collect() };
    let arr = |s: &str| -> [u8; 32] { hex(s).try_into().unwrap_or([0; 32]) };
    // RFC 7748 6.1: both sides reach the same secret.
    let alice = arr("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let bob = arr("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
    let shared = hex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
    check_eq!(x25519(&alice, &x25519_public(&bob)).to_vec(), shared);
    check_eq!(x25519(&bob, &x25519_public(&alice)).to_vec(), shared);
    // RFC 5869 test 1.
    let prk = hkdf_extract(&hex("000102030405060708090a0b0c"), &[0x0b; 22]);
    check_eq!(hkdf_expand(&prk, &hex("f0f1f2f3f4f5f6f7f8f9"), 42), hex("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"));
    // GCM test case 2, and a changed byte refused.
    let gcm = Gcm::new(&[0; 16]);
    let sealed = gcm.seal(&[0; 12], &[], &[0; 16]);
    check_eq!(sealed, hex("0388dace60b6a392f328c2b971b2fe78ab6e47d42cec13bdf53a67b21257bddf"));
    let mut bad = sealed.clone();
    bad[3] ^= 1;
    check_eq!(gcm.open(&[0; 12], &[], &bad), None);
    Ok(())
}

fn certificates() -> TestResult {
    use beenet::x509::{split, verify, CertError, Trust, ROOTS};
    let chain: Vec<Vec<u8>> = split(include_bytes!("../../beenet/testdata/certs/www.google.com.der")).into_iter().map(|c| c.to_vec()).collect();
    let at: i64 = include_str!("../../beenet/testdata/certs/saved-at.txt").trim().parse().unwrap_or(0);
    let start = crate::time::micros();
    check_eq!(verify(&chain, "www.google.com", at, ROOTS), Ok(Trust::Verified { root: "GTS Root R1".into() }));
    let ms = (crate::time::micros() - start) / 1000;
    check!(ms < 2000); // the RSA checks of a chain are quick
    check!(matches!(verify(&chain, "www.g00gle.com", at, ROOTS), Err(CertError::WrongName(_))));
    check_eq!(verify(&chain, "www.google.com", at + 3 * 365 * 86400, ROOTS), Err(CertError::Expired));
    // An ECDSA chain (P-256 under a P-384 root).
    let chain: Vec<Vec<u8>> = split(include_bytes!("../../beenet/testdata/certs/en.wikipedia.org.der")).into_iter().map(|c| c.to_vec()).collect();
    let at: i64 = include_str!("../../beenet/testdata/certs/saved-at-ec.txt").trim().parse().unwrap_or(0);
    let start = crate::time::micros();
    check!(matches!(verify(&chain, "en.wikipedia.org", at, ROOTS), Ok(Trust::Verified { .. })));
    check!((crate::time::micros() - start) / 1000 < 2000);
    Ok(())
}

fn web_pictures() -> TestResult {
    use crate::web::Viewer;
    use beenet::html::{render, render_with, PageImage};
    let html = "<p>before<img src=a.png alt=Bee><p>after<img src='data:x'><img src=b.jpg>";
    // Not loaded yet: the alt text stands there, the picture is noted.
    let page = render(html, 40);
    check_eq!(page.text(0), "before[Bee]");
    check_eq!(page.images.iter().map(|i| (i.src.as_str(), i.rows)).collect::<Vec<_>>(), alloc::vec![("a.png", 0), ("b.jpg", 0)]);
    // Loaded (3 lines for a.png): empty lines kept for it, the text goes on below.
    let page = render_with(html, 40, &[(String::from("a.png"), 3)], false);
    check_eq!(page.images[0], PageImage { src: String::from("a.png"), line: 1, rows: 3 });
    check!((1..4).all(|l| page.text(l).is_empty()));
    check!((0..page.lines.len()).position(|l| page.text(l).starts_with("after")).is_some_and(|l| l >= 4));
    // A picture at the very end keeps its lines.
    let page = render_with("<p>x<img src=a.png>", 40, &[(String::from("a.png"), 2)], false);
    check_eq!(page.lines.len(), 3);
    // The viewer: the pictures not loaded yet, then where it draws them.
    let mut v = Viewer::new();
    v.show("/site/p.html", html, false, false);
    check_eq!(v.missing_images(40), alloc::vec![String::from("a.png"), String::from("b.jpg")]);
    v.add_image("a.png", crate::image::Image { width: 10, height: 40, pixels: alloc::vec![0; 400] }); // 40 px: 3 lines + 1
    v.image_failed("b.jpg");
    check!(v.missing_images(40).is_empty());
    let _ = v.render(40, 12);
    let spots = v.image_spots(12);
    check_eq!(spots.len(), 1);
    check_eq!(spots[0].1, 2 * 16); // line 1 of the page, below the status line
    Ok(())
}


fn llm_engine() -> TestResult {
    use beenet::llm::Level;
    let results = crate::llm::self_test();
    // Plain Rust and SSE2 exist on every machine; AVX2 where the processor has it.
    check!(results.len() >= 2);
    check_eq!(results[0].0, Level::Plain);
    check_eq!(results[1].0, Level::Sse2);
    for (level, result, _) in results {
        match result {
            Ok(off) => check!(off < 0.001),
            Err(why) => return Err(format!("{}: {why}", level.name())),
        }
    }
    // The model file that is part of the kernel loads, and a damaged one does not.
    let model = beenet::llm::tiny::load()?;
    check_eq!(model.context(), 512);
    check!(model.chats());
    let cut = beenet::llm::tiny::MODEL[..5000].to_vec();
    check!(beenet::llm::Model::load(cut.into(), 1 << 20, 512).is_err());
    Ok(())
}

fn llm_names() -> TestResult {
    use crate::llm::{level_of, name_from_url, offer, path, valid_name, CATALOG};
    use beenet::llm::Level;
    check!(valid_name("smol") && valid_name("smollm2-135m-instruct-q8_0") && valid_name("a.b"));
    check!(!valid_name("") && !valid_name("../x") && !valid_name("a/b") && !valid_name("Smol") && !valid_name(".hidden") && !valid_name(&"x".repeat(41)));
    check_eq!(path("smol"), "/data/llm/smol.gguf");
    check_eq!(name_from_url("https://huggingface.co/a/b/resolve/main/SmolLM2-135M-Instruct-Q8_0.gguf?download=true").as_deref(), Some("smollm2-135m-instruct-q8_0"));
    check_eq!(name_from_url("http://10.0.2.2/My Model (1).gguf").as_deref(), Some("my_model__1_"));
    check_eq!(name_from_url("https://example.com/model.bin"), None);
    check_eq!(name_from_url("https://example.com/.gguf"), None);
    check_eq!(name_from_url("https://example.com/dir/"), None);
    // Every model on offer has a name `llm install` takes, an HTTPS address and a checksum.
    for o in CATALOG {
        check!(valid_name(o.name) && o.url.starts_with("https://") && o.url.ends_with(".gguf") && o.sha256.len() == 64 && o.bytes > 0);
        check!(offer(o.name).is_some());
    }
    check!(offer("tiny").is_none());
    // AVX2 only with all of: XSAVE (26), AVX (28), FMA (12) in leaf 1, AVX2 (5) in leaf 7.
    let all = 1 << 26 | 1 << 28 | 1 << 12;
    check_eq!(level_of(all, 1 << 5), Level::Avx2);
    check_eq!(level_of(all, 0), Level::Sse2);
    for missing in [26, 28, 12] {
        check_eq!(level_of(all & !(1 << missing), 1 << 5), Level::Sse2);
    }
    Ok(())
}

fn llm_wrap() -> TestResult {
    let mut wrap = crate::llm::Wrap::new(20);
    let mut shown = String::new();
    for piece in ["The", " sky", " is", " blue", " because", " of", " scatter", "ing", ".", "\n", "\n", "Second", " line", "\twith a tab", " and a_word_longer_than_a_whole_line", " end"] {
        shown.push_str(&wrap.piece(piece));
    }
    // "The sky is blue" is 15 wide: " because" would cross 20. A piece without
    // a space in front never starts a line ("ing", "."); a long word is cut by
    // the terminal, and the count goes on from where it left off (" end"
    // lands at column 15 of the long word's second line: it fits).
    check_eq!(shown, "The sky is blue\nbecause of scattering.\n\nSecond line with a tab\nand a_word_longer_than_a_whole_line end");
    check!(!wrap.at_start());
    check_eq!(wrap.piece("\n"), "\n");
    check!(wrap.at_start());
    // At the start of a line a space is kept: nothing to wrap.
    check_eq!(wrap.piece(" indented"), " indented");
    // Speeds: whole numbers from ten a second on.
    check_eq!(crate::llm::per_second(113, 1000), "113");
    check_eq!(crate::llm::per_second(74, 105_000), "0.7");
    check_eq!(crate::llm::per_second(19, 2000), "9.5");
    check_eq!(crate::llm::per_second(13, 0), "13000");
    check_eq!(crate::llm::per_second(0, 500), "0.0");
    // A terminal too narrow to be true counts as 20 wide.
    let mut narrow = crate::llm::Wrap::new(0);
    check_eq!(narrow.piece("0123456789"), "0123456789");
    check_eq!(narrow.piece(" 0123456789"), "\n0123456789");
    check_eq!(narrow.piece(" x"), " x");
    Ok(())
}

fn vnc_pin() -> TestResult {
    use crate::vnc::{lock_ms, pin_from, LOCK_MS, PIN_DIGITS, WRONG_BEFORE_LOCK};
    // Always four digits, zeros in front included.
    check_eq!(PIN_DIGITS, 4);
    check_eq!(pin_from(0), "0000");
    check_eq!(pin_from(42), "0042");
    check_eq!(pin_from(9999), "9999");
    check_eq!(pin_from(10_000), "0000");
    check_eq!(pin_from(123_456_789), "6789");
    let mut state = 7u64;
    for _ in 0..200 {
        let pin = pin_from(rand::xorshift(&mut state));
        check!(pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit()));
    }
    // Four wrong PINs in a row: still open. The fifth closes it for ten minutes.
    for wrong in 0..WRONG_BEFORE_LOCK {
        check_eq!(lock_ms(wrong), 0);
    }
    check_eq!(lock_ms(WRONG_BEFORE_LOCK), LOCK_MS);
    check_eq!(LOCK_MS, 600_000);
    // Guessing all 10,000 then takes at least 2,000 locks: about two weeks.
    check!(10_000 / WRONG_BEFORE_LOCK as u64 * LOCK_MS > 13 * 24 * 3600 * 1000);
    Ok(())
}

fn swap_plan() -> TestResult {
    use crate::install::Contents;
    use crate::paging::{canonical, indexes};
    use crate::swap::{find_partition, plan, with_partition, PARTITION_TYPE, WINDOW};
    // Four levels of nine bits each, above the twelve of the page itself.
    check_eq!(indexes(0), [0, 0, 0, 0]);
    check_eq!(indexes(WINDOW), [2, 0, 0, 0]);
    check_eq!(indexes(WINDOW + (5 << 30) + (7 << 21) + (9 << 12) + 123), [2, 5, 7, 9]);
    check_eq!(indexes(0xFFFF_FFFF_FFFF_F000), [511, 511, 511, 511]);
    check!(canonical(0) && canonical(WINDOW) && canonical(0x7FFF_FFFF_FFFF) && canonical(0xFFFF_8000_0000_0000));
    check!(!canonical(0x8000_0000_0000) && !canonical(0xFFFF_0000_0000_0000));

    const MIB: u64 = 2048;
    let empty = [0u8; 512];
    // An empty disk: all of it but the first MiB, or the size asked for.
    check_eq!(plan(&Contents::Empty, &empty, 64 * MIB, None), Ok((0, MIB, 63 * MIB)));
    check_eq!(plan(&Contents::Empty, &empty, 64 * MIB + 77, Some(16)), Ok((0, MIB, 16 * MIB)));
    check!(plan(&Contents::Empty, &empty, 64 * MIB, Some(64)).is_err()); // more than is free
    check!(plan(&Contents::Empty, &empty, 64 * MIB, Some(1)).is_err()); // too small
    check!(plan(&Contents::Empty, &empty, 3 * MIB, None).is_err());
    // Without a size: not more than 16 GiB.
    check_eq!(plan(&Contents::Empty, &empty, 100 * 1024 * MIB, None), Ok((0, MIB, 16 * 1024 * MIB)));
    // An installed disk: the free entry, behind the last partition.
    let parts = crate::install::layout(8192 * MIB).ok_or("layout")?;
    let installed = crate::install::first_sector(&empty, &parts);
    let state = Contents::Installed { build: None, data: true };
    let behind = parts[2].1 + parts[2].2;
    check_eq!(plan(&state, &installed, 8192 * MIB, Some(100)), Ok((3, behind, 100 * MIB)));
    check_eq!(plan(&state, &installed, 8192 * MIB, None), Ok((3, behind, 8192 * MIB - behind)));
    // A disk the install filled has no room.
    let full = crate::install::first_sector(&empty, &crate::install::layout(96 * MIB).ok_or("layout")?);
    check!(plan(&state, &full, 96 * MIB, None).is_err());
    // Anything else is left alone.
    check!(plan(&Contents::BeeFsDisk, &empty, 64 * MIB, None).is_err());
    check!(plan(&Contents::Other(String::from("x")), &empty, 64 * MIB, None).is_err());
    check!(plan(&Contents::Unfinished, &empty, 64 * MIB, None).is_err());

    // The table with the new partition: the others and the boot code stay.
    let mut boot = installed;
    boot[..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
    let sector = with_partition(&boot, 3, behind, 100 * MIB);
    check_eq!(sector[..446 + 48], boot[..446 + 48]);
    check_eq!(beefs::mbr_partitions(&sector).map(|p| p[3]), Some((PARTITION_TYPE, behind, 100 * MIB)));
    check_eq!(find_partition(&sector, 8192 * MIB), Some((behind, 100 * MIB)));
    // Once is enough.
    check!(plan(&state, &sector, 8192 * MIB, None).is_err());
    // An upgrade writes the table again, the swap partition included.
    let again = crate::install::first_sector(&empty, &[parts[0], parts[1], parts[2], (PARTITION_TYPE, behind, 100 * MIB)]);
    check_eq!(beefs::mbr_partitions(&again), beefs::mbr_partitions(&sector));
    // `install` still sees its own disk, and a disk with swap only is not empty.
    let mut disk = RamDisk::new(1 << 20);
    disk.write_block(0, &sector).map_err(|e| format!("{e}"))?;
    check!(matches!(crate::install::inspect(&mut disk), Ok(Contents::Installed { .. })));
    disk.write_block(0, &with_partition(&empty, 0, MIB, 63 * MIB)).map_err(|e| format!("{e}"))?;
    check_eq!(crate::install::inspect(&mut disk), Ok(Contents::Other(String::from("swap space of BeeCodersOs"))));
    // A table from a disk is not trusted: the partition must lie on the disk.
    check_eq!(find_partition(&sector, behind + 100 * MIB - 1), None);
    check_eq!(find_partition(&with_partition(&empty, 0, 0, 100 * MIB), 8192 * MIB), None);
    check_eq!(find_partition(&with_partition(&empty, 0, u32::MAX as u64, u32::MAX as u64), u64::MAX), Some((u32::MAX as u64, u32::MAX as u64)));
    check_eq!(find_partition(&with_partition(&empty, 0, MIB, MIB), 8192 * MIB), None); // too small to be one
    check_eq!(find_partition(&empty, 8192 * MIB), None);
    check_eq!(find_partition(&installed, 8192 * MIB), None);
    Ok(())
}

fn swap_pager() -> TestResult {
    use crate::swap::{self, Memory};
    if swap::is_on() {
        return Ok(()); // a real swap disk is in use: not the moment
    }
    const PAGE: usize = 4096;
    // 8 MiB of "disk" (in memory), from its block 16 on.
    let blocks = (8 << 20) / 512;
    check_eq!(swap::on_device(Box::new(RamDisk::new(8 << 20)), 16, blocks - 16, "test"), Ok(6));
    check!(swap::on_device(Box::new(RamDisk::new(8 << 20)), 0, blocks, "test").is_err());
    // (the page tables for the area are made at the first use, and stay)
    drop(Memory::new(6 << 20, 0).map_err(String::from)?);
    let heap = allocator::used();
    {
        // 2 MiB of memory with 64 KiB of RAM: 512 pages on 16 frames.
        let mut memory = Memory::new(2 << 20, 64 << 10).map_err(String::from)?;
        check_eq!(memory.len(), 2 << 20);
        check!(memory.as_slice().iter().step_by(PAGE / 2).all(|b| *b == 0)); // it starts as zeros
        let mark = |page: usize| (page as u8).wrapping_mul(31) ^ 0x5A;
        for (page, bytes) in memory.as_mut_slice().chunks_mut(PAGE).enumerate() {
            bytes[0] = mark(page);
            bytes[PAGE - 1] = !mark(page);
        }
        let status = swap::status().ok_or("status")?;
        check_eq!((status.size, status.taken, status.memories), (6 << 20, 2 << 20, 1));
        check_eq!(status.in_ram, 64 << 10);
        // Nearly every page went to the disk on the way: only 16 fit.
        check!(status.counts.written >= 512 - 16 && status.counts.read == 0);
        for (page, bytes) in memory.as_slice().chunks(PAGE).enumerate() {
            check_eq!((page, bytes[0], bytes[PAGE - 1], bytes[1]), (page, mark(page), !mark(page), 0));
        }
        let counts = swap::status().ok_or("status")?.counts;
        check!(counts.read >= 512 - 16);
        // Pages that were only read are not written again.
        check!(counts.written <= status.counts.written + 16);
        // A second memory beside it; each keeps its own.
        let mut other = Memory::new(3 << 20, 0).map_err(String::from)?;
        other.as_mut_slice().fill(7);
        check!(other.as_slice().iter().all(|b| *b == 7));
        check_eq!(memory.as_slice()[5 * PAGE], mark(5));
        check_eq!(swap::status().ok_or("status")?.taken, 6 << 20);
        // The area is full now, and cannot be switched off while in use.
        check!(Memory::new(1, 0).is_err());
        check_eq!(swap::off(), Err("swap memory is in use"));
        check_eq!(swap::largest_free(), 0);
    }
    // Given back: the place and the RAM, and what was there is gone.
    check_eq!(swap::status().ok_or("status")?.taken, 0);
    check_eq!(swap::largest_free(), 6 << 20);
    check_eq!(allocator::used(), heap);
    let memory = Memory::new(2 << 20, 64 << 10).map_err(String::from)?;
    check!(memory.as_slice().iter().all(|b| *b == 0));
    drop(memory);
    // Pages in use and pages at rest, mixed: every page has a number, a few
    // "hot" ones are read all the time while the rest is walked through.
    // (Sending pages away must pick each frame once, whatever was used.)
    let mut memory = Memory::new(2 << 20, 256 << 10).map_err(String::from)?;
    let number = |page: usize| (page as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let at = memory.as_mut_slice().as_mut_ptr() as *mut u64;
    let word = |page: usize| unsafe { at.add(page * PAGE / 8) };
    (0..512).for_each(|page| unsafe { word(page).write(number(page)) });
    for round in 0..6 {
        for page in 0..512 {
            for hot in (round..512).step_by(37) {
                check_eq!((hot, unsafe { word(hot).read() }), (hot, number(hot)));
            }
            check_eq!((page, unsafe { word(page).read() }), (page, number(page)));
        }
    }
    drop(memory);
    // The same through `swap test`, which also reads on every processor.
    let counts = swap::test(1 << 20)?;
    check!(counts.faults >= 256 && counts.written > 0 && counts.read > 0);
    check_eq!(swap::off(), Ok(()));
    check_eq!(swap::off(), Err("swap is off"));
    check!(swap::status().is_none() && Memory::new(4096, 0).is_err());
    Ok(())
}

fn ui_sidebar() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::symbols::Symbol;
    use crate::ui::{mix, side_color, Event, Form, Kind, DARK, LIGHT};
    let names = |lines: &[&str]| lines.iter().map(|line| String::from(*line)).collect::<Vec<_>>();
    let mut form = Form::new(LIGHT);
    form.set_design(300, 200);
    // Rows of 34 pixels, 4 between two, 12 from the edges: 12..46, 50..84, 88..122.
    let side = form.add(Rect::new(0, 0, 160, 200), "", Kind::Sidebar { chosen: 0 });
    form.set_items(side, names(&["Home", "Files", "About"]));
    let surface = Surface::new(300, 200, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    // A surface of its own; the first row is open: a patch with some of the
    // accent color and a bar of it. Beside the sidebar: the window.
    let back = side_color(&LIGHT);
    check!(back != LIGHT.surface);
    check_eq!((canvas.pixel(4, 4), canvas.pixel(4, 190), canvas.pixel(100, 60), canvas.pixel(200, 20)), (back, back, back, LIGHT.surface));
    check_eq!((canvas.pixel(100, 20), canvas.pixel(18, 28)), (mix(back, LIGHT.accent, 44), LIGHT.accent));
    // The pointer on another row: a shade darker, nothing chosen yet.
    check_eq!(form.pointer(80, 60, false), None);
    form.draw(&canvas);
    check_eq!((canvas.pixel(100, 60), form.value(side)), (mix(back, LIGHT.text, 16), 0));
    // A click opens it; once more says nothing. With the keys there the patch is stronger.
    check_eq!(form.pointer(80, 60, true), Some(Event::Chosen(side, 1)));
    check_eq!((form.pointer(80, 60, false), form.pointer(80, 60, true), form.pointer(80, 60, false)), (None, None, None));
    form.draw(&canvas);
    check_eq!((canvas.pixel(100, 20), canvas.pixel(100, 60), canvas.pixel(18, 66), form.focus()), (back, mix(back, LIGHT.accent, 64), LIGHT.accent, Some(side)));
    // Between two rows, beside them and under the last: nothing.
    for (x, y) in [(80, 48), (80, 86), (4, 60), (158, 60), (80, 130), (80, 5)] {
        check_eq!((x, y, form.pointer(x, y, true), form.pointer(x, y, false)), (x, y, None, None));
    }
    // Up and Down, Home and End, and no further than the ends.
    check_eq!((form.key(Key::Down), form.key(Key::Down), form.key(Key::Up)), (Some(Event::Chosen(side, 2)), None, Some(Event::Chosen(side, 1))));
    check_eq!((form.key(Key::Home), form.key(Key::Up), form.key(Key::End)), (Some(Event::Chosen(side, 0)), None, Some(Event::Chosen(side, 2))));
    // Set by the program: no event, and too large is the last. Other places: the first again.
    form.set_value(side, 1);
    check_eq!(form.value(side), 1);
    form.set_value(side, 9);
    check_eq!(form.value(side), 2);
    form.set_items(side, names(&["A", "B"]));
    check_eq!(form.value(side), 0);
    // In the dark theme the same, in its colors.
    form.set_theme(DARK);
    form.draw(&canvas);
    check_eq!((canvas.pixel(4, 190), canvas.pixel(100, 20)), (side_color(&DARK), mix(side_color(&DARK), DARK.accent, 64)));
    // Switched off: no choosing. A row that does not fit whole is not there;
    // none at all, or no room: no trouble.
    form.set_enabled(side, false);
    check_eq!((form.pointer(80, 60, true), form.pointer(80, 60, false), form.value(side)), (None, None, 0));
    let low = form.add(Rect::new(170, 0, 120, 60), "", Kind::Sidebar { chosen: 0 });
    form.set_items(low, names(&["One", "Two", "Three"]));
    check_eq!((form.pointer(230, 55, true), form.pointer(230, 55, false), form.pointer(230, 30, true)), (None, None, None));
    form.pointer(230, 30, false);
    let empty = form.add(Rect::new(170, 70, 120, 60), "", Kind::Sidebar { chosen: 0 });
    let tiny = form.add(Rect::new(170, 140, 20, 10), "", Kind::Sidebar { chosen: 0 });
    form.set_items(tiny, names(&["a", "b"]));
    form.set_value(empty, 3);
    check_eq!((form.pointer(230, 90, true), form.pointer(230, 90, false), form.pointer(175, 145, true), form.pointer(175, 145, false)), (None, None, None, None));
    form.draw(&canvas);
    // For apps: kind 36, its text a line for each place, `a` the open one.
    let mut ui = AppUi::new();
    let places = ui.add(36, [0, 0, 160, 200], "Home\nFiles\nAbout\n", 1, 0).ok_or("no sidebar")?;
    check_eq!((ui.form.widget(places).map(|w| w.kind), ui.text(places).as_str()), (Some(Kind::Sidebar { chosen: 1 }), "Files"));
    check!(ui.set_text(places, "X\nY\n"));
    check_eq!(ui.text(places).as_str(), "X");
    // Symbols before the names: the open place's in the accent color, the
    // others' pale, and no bar. A row without one keeps its bar when open.
    let mut form = Form::new(LIGHT);
    form.set_design(300, 200);
    let side = form.add(Rect::new(0, 0, 160, 200), "", Kind::Sidebar { chosen: 0 });
    form.set_items(side, ["One", "Two", "Three"].map(String::from).to_vec());
    form.set_marks(side, alloc::vec![Some(Symbol::Chip), Some(Symbol::Memory)]);
    form.draw(&canvas);
    // The chip's top edge is its row 2 (12 + 9 + 2 = 23), from 12 + 10 + 2 on; the top edge of "Memory" its row 4.
    check!(Symbol::Chip.pixel(4, 2) && Symbol::Memory.pixel(4, 4) && !Symbol::Memory.pixel(4, 3));
    check_eq!((canvas.pixel(26, 23), canvas.pixel(26, 50 + 9 + 4), canvas.pixel(26, 50 + 9 + 3)), (LIGHT.accent, LIGHT.muted, back));
    // No bar where one without a symbol has it (17..20, 21..37).
    check_eq!(canvas.pixel(18, 22), mix(back, LIGHT.accent, 44));
    form.set_value(side, 2);
    form.draw(&canvas);
    check_eq!((canvas.pixel(26, 23), canvas.pixel(18, 88 + 17)), (LIGHT.muted, LIGHT.accent));
    // Not for other widgets; and for apps a number and a tab before a name.
    let label = form.add(Rect::new(200, 0, 80, 20), "x", Kind::Label);
    form.set_marks(label, alloc::vec![Some(Symbol::Gear)]);
    check!(form.widget(label).is_some_and(|w| w.marks.is_empty()));
    let mut ui = AppUi::new();
    let places = ui.add(36, [0, 0, 160, 200], "15\tOne\nTwo\n99\tThree\nx\tFour", 1, 0).ok_or("no sidebar")?;
    let w = ui.form.widget(places).ok_or("no widget")?;
    check_eq!((w.items.clone(), w.marks.clone()), (["One", "Two", "Three", "Four"].map(String::from).to_vec(), alloc::vec![Some(Symbol::Chip), None, None, None]));
    Ok(())
}

fn ui_settings() -> TestResult {
    use crate::layouts::Layout;
    use crate::settings::{account_row, check_account, link_rows, mode_list, space_text, MODES, TRIAL_MS, AI, STORAGE, MOST_DISKS, share_text, short_processor, slot_rows, source_words, Action, Facts, Settings, ACCENTS, APPEARANCE, DESKTOP, NETWORK, PLACES, NARROWEST, UPDATES, USERS, WIDEST};
    use crate::time::Zone;
    check_eq!(short_processor("Intel(R) Core(TM) i5-4590S CPU @ 3.00GHz").as_str(), "Intel Core i5-4590S");
    check_eq!((short_processor("AMD Ryzen 9 7950X 16-Core Processor").as_str(), short_processor("QEMU Virtual CPU version 2.5+").as_str(), short_processor("").as_str()), ("AMD Ryzen 9 7950X 16-Core", "QEMU Virtual version 2.5+", ""));
    use crate::ui::{Event, Theme, DARK, LIGHT};
    check_eq!((share_text(0, 64 << 20).as_str(), share_text(1, 64 << 20).as_str(), share_text(23 << 20, 1 << 30).as_str()), ("0 MiB of 64 MiB", "1 MiB of 64 MiB", "23 MiB of 1024 MiB"));
    let facts = Facts { version: String::from("1.2 b3"), processor: String::from("Bee 9000"), processors: (2, 4), uptime_ms: 65_000, heap: (32 << 20, 128 << 20), swap: None, tiling: false, layout: Layout::BelgianPeriod, zone: Zone::Cet, volume: None, locked: false, card: false, address: None, status_page: None, file_server: None, remote_desktop: None, look: (false, 0), wallpaper: None, pictures: Vec::new(), auto_update: false, hive: (true, false), slots: None, accounts: Vec::new(), me: None, ai: (true, false), link: None, com2: false, disks: Vec::new(), screen: Some((1920, 1080, true)), font: 0, clock: Some(String::from("2026-12-12 14:30 CET")), server: String::from("pool.ntp.org") };
    let mut s = Settings::new(&facts);
    let text = |s: &Settings, id: usize| s.form.widget(id).map(|w| w.text.clone()).unwrap_or_default();
    let shown = |s: &Settings, id: usize| s.form.widget(id).is_some_and(|w| w.visible);
    // The first place is open: the machine's numbers.
    check_eq!((s.form.value(s.sidebar), text(&s, s.title).as_str()), (0, "System"));
    check_eq!((text(&s, s.processor).as_str(), text(&s, s.in_use).as_str(), text(&s, s.up).as_str()), ("Bee 9000", "2 of 4 processors", "1m 05s"));
    check!(shown(&s, s.processor) && shown(&s, s.refresh) && !shown(&s, s.heap_meter) && !shown(&s, s.dark) && !shown(&s, s.site));
    // A click on a place in the sidebar opens its page (rows of 38 from 12 down).
    let open = |s: &mut Settings, place: usize| {
        let event = s.form.pointer(90, 12 + 38 * place + 17, true);
        s.form.pointer(90, 12 + 38 * place + 17, false);
        event.map(|event| s.event(event))
    };
    // Memory: a quarter in use; no swap: "Off", and no meter for it.
    check_eq!(open(&mut s, 1), Some(true));
    check_eq!((text(&s, s.title).as_str(), s.form.value(s.heap_meter), text(&s, s.heap_text).as_str(), text(&s, s.swap_text).as_str()), ("Memory", 25, "32 MiB of 128 MiB", "Off"));
    check!(shown(&s, s.heap_meter) && !shown(&s, s.swap_meter) && shown(&s, s.swap_hint) && !shown(&s, s.processor));
    // With swap on: its meter, and what it is on.
    s.show_facts(&Facts { swap: Some((1 << 30, 8 << 30, String::from("sata0"))), ..facts.clone() });
    check_eq!((shown(&s, s.swap_meter), shown(&s, s.swap_hint), s.form.value(s.swap_meter), text(&s, s.swap_text).as_str()), (true, false, 12, "1024 MiB of 8192 MiB on sata0"));
    // The meter stays with its page.
    check_eq!((open(&mut s, 0), shown(&s, s.swap_meter), shown(&s, s.swap_hint)), (Some(true), false, false));
    // Desktop: the machine as it is. No sound card: words, no slider.
    check_eq!((open(&mut s, DESKTOP), text(&s, s.title).as_str(), s.take_action()), (Some(true), "Desktop", None));
    // The clock: the date and time without seconds; the time server's
    // field empty for the default (its hint says it), else the one used.
    check_eq!((text(&s, s.clock).as_str(), text(&s, s.server).as_str(), s.server_text().as_str()), ("2026-12-12 14:30 CET", "", "pool.ntp.org"));
    s.show_facts(&Facts { server: String::from("10.0.2.2:1234"), clock: None, ..facts.clone() });
    check_eq!((text(&s, s.clock).as_str(), text(&s, s.server).as_str()), ("No clock", "10.0.2.2:1234"));
    // What was typed stays while the machine's server is the same.
    s.form.set_text(s.server, "time.example");
    s.show_facts(&Facts { server: String::from("10.0.2.2:1234"), ..facts.clone() });
    check_eq!((s.server_text().as_str(), s.event(Event::Clicked(s.set_clock)), s.take_action()), ("time.example", false, Some(Action::SetClock)));
    check_eq!((s.event(Event::Submitted(s.server)), s.take_action()), (false, Some(Action::SetClock)));
    s.show_facts(&facts);
    // Read again at the next minute, only while this place is open.
    check_eq!((s.clock_due(Some(1_000_065_000), 500), s.clock_due(None, 500)), (Some(500 + 15_000), None));
    check_eq!((crate::settings::clock_text(crate::time::Zone::Utc, 0).as_str(), crate::settings::clock_text(crate::time::Zone::Cet, 1_781_270_000).as_str()), ("1970-01-01 00:00 UTC", "2026-06-12 15:13 CEST"));
    check_eq!((crate::settings::clock_was(None).as_str(), crate::settings::clock_was(Some(-400)).as_str(), crate::settings::clock_was(Some(185_000)).as_str()), ("there was no clock before", "it was right to within a second", "it was 3m 05s behind"));
    let items = |s: &Settings, id: usize| s.form.widget(id).map(|w| w.items.join("|")).unwrap_or_default();
    check_eq!((s.form.value(s.tile), s.form.value(s.layout), s.form.value(s.zone), items(&s, s.zone).as_str()), (0, 1, 1, "UTC|Central Europe (CET)"));
    check!(shown(&s, s.tile) && shown(&s, s.no_sound) && !shown(&s, s.volume) && !shown(&s, s.volume_text) && !shown(&s, s.dark));
    // What is chosen comes out as an action, once; nothing is read again.
    let (tile, layout, zone, volume) = (s.tile, s.layout, s.zone, s.volume);
    check_eq!((s.event(Event::Toggled(tile, true)), s.take_action(), s.take_action()), (false, Some(Action::Tile(true)), None));
    check_eq!((s.event(Event::Chosen(layout, 0)), s.take_action()), (false, Some(Action::Layout(Layout::Us))));
    check_eq!((s.event(Event::Chosen(zone, 0)), s.take_action()), (false, Some(Action::Zone(Zone::Utc))));
    // A choice that is not there, and an event of another page: nothing.
    check_eq!((s.event(Event::Chosen(zone, 7)), s.take_action(), s.event(Event::Chosen(layout, 9)), s.take_action()), (false, None, false, None));
    // With a sound card: the slider and its number; an offset set by the
    // command `timezone` is a third choice, the chosen one.
    s.show_facts(&Facts { volume: Some(70), zone: Zone::Fixed(330), tiling: true, layout: Layout::Us, ..facts.clone() });
    check_eq!((shown(&s, s.volume), shown(&s, s.no_sound), s.form.value(s.volume), text(&s, s.volume_text).as_str()), (true, false, 70, "70 %"));
    check_eq!((s.form.value(s.tile), s.form.value(s.layout), s.form.value(s.zone), items(&s, s.zone).as_str()), (1, 0, 2, "UTC|Central Europe (CET)|UTC+05:30"));
    check_eq!((s.event(Event::Chosen(zone, 2)), s.take_action()), (false, Some(Action::Zone(Zone::Fixed(330)))));
    check_eq!((s.event(Event::Changed(volume, 35)), s.take_action(), text(&s, s.volume_text).as_str()), (false, Some(Action::Volume(35)), "35 %"));
    // Someone who is no admin: the switch and the selects do not answer
    // (the slider does), and the page says why.
    let enabled = |s: &Settings, id: usize| s.form.widget(id).is_some_and(|w| w.enabled);
    check!(enabled(&s, tile) && enabled(&s, layout) && enabled(&s, zone));
    let before = text(&s, s.about);
    s.show_facts(&Facts { locked: true, volume: Some(70), ..facts.clone() });
    check!(!enabled(&s, tile) && !enabled(&s, layout) && !enabled(&s, zone) && enabled(&s, volume));
    check!(text(&s, s.about) != before && text(&s, s.about).contains("admins"));
    let at = s.form.widget(tile).map(|w| (w.rect.x + 18, w.rect.y + 12)).unwrap_or_default();
    check_eq!((s.form.pointer(at.0, at.1, true), s.form.pointer(at.0, at.1, false), s.form.value(tile), s.take_action()), (None, None, 0, None));
    s.show_facts(&Facts { volume: Some(70), ..facts.clone() });
    check!(enabled(&s, tile) && text(&s, s.about) == before);
    // The slider stays with its page.
    check_eq!((open(&mut s, 0), shown(&s, s.volume), shown(&s, s.tile)), (Some(true), false, false));
    // Network. No card: it says so, and the switches do not answer.
    check_eq!((open(&mut s, NETWORK), text(&s, s.title).as_str(), text(&s, s.address).as_str()), (Some(true), "Network", "No network card"));
    let (status_page, file_server) = (s.status_page, s.file_server);
    check!(shown(&s, status_page) && !enabled(&s, status_page) && !enabled(&s, file_server) && !shown(&s, s.tile));
    // A card without an address yet, then with one; the file server is on:
    // its switch is, and its port is beside it.
    s.show_facts(&Facts { card: true, ..facts.clone() });
    check_eq!((text(&s, s.address).as_str(), enabled(&s, status_page), s.form.value(file_server)), ("None yet", true, 0));
    s.show_facts(&Facts { card: true, address: Some(String::from("10.0.2.15")), file_server: Some(9000), ..facts.clone() });
    check_eq!((text(&s, s.address).as_str(), s.form.value(status_page), text(&s, s.status_port).as_str(), s.form.value(file_server), text(&s, s.file_port).as_str()), ("10.0.2.15", 0, "", 1, "Port 9000"));
    // A switch gives an action; the numbers are not read again by the form.
    // Switching off gives an action at once. Switching on asks first, with
    // what it means: Esc (or "Cancel") puts the switch back and nothing
    // happens; Enter ("Switch on") gives the action.
    check_eq!((s.event(Event::Toggled(file_server, false)), s.take_action(), s.form.popup()), (false, Some(Action::FileServer(false)), false));
    s.form.set_value(status_page, 1);
    check_eq!((s.event(Event::Toggled(status_page, true)), s.take_action(), s.form.popup()), (false, None, true));
    check_eq!((s.form.key(Key::Escape).map(|event| s.event(event)), s.take_action(), s.form.value(status_page), s.form.popup()), (Some(false), None, 0, false));
    s.form.set_value(status_page, 1);
    s.event(Event::Toggled(status_page, true));
    check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action(), s.form.value(status_page)), (Some(false), Some(Action::StatusPage(true)), 1));
    s.form.set_value(file_server, 1);
    s.event(Event::Toggled(file_server, true));
    check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action(), s.take_action()), (Some(false), Some(Action::FileServer(true)), None));
    // The remote desktop: a third switch, on its port when it is on; it
    // asks first as well, and a new PIN is said in a dialog of its own.
    let remote = s.remote_desktop;
    s.show_facts(&Facts { card: true, remote_desktop: Some(5900), ..facts.clone() });
    check_eq!((enabled(&s, remote), s.form.value(remote), text(&s, s.remote_port).as_str()), (true, 1, "Port 5900"));
    check_eq!((s.event(Event::Toggled(remote, false)), s.take_action()), (false, Some(Action::RemoteDesktop(false))));
    s.form.set_value(remote, 1);
    s.event(Event::Toggled(remote, true));
    check_eq!((s.form.popup(), s.form.key(Key::Escape).map(|event| s.event(event)), s.take_action(), s.form.value(remote)), (true, Some(false), None, 0));
    s.form.set_value(remote, 1);
    s.event(Event::Toggled(remote, true));
    check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action()), (Some(false), Some(Action::RemoteDesktop(true))));
    let words = crate::settings::pin_words(5900, "123456");
    check!(words.starts_with("Remote desktop on: PIN 123456\n") && words.contains("port 5900"));
    // A session the host typed in stays marked; switching on is refused there.
    let id = crate::session::open().ok_or("no session")?;
    let fresh = crate::session::from_host(id);
    crate::session::mark_from_host(id);
    let marked = crate::session::from_host(id);
    crate::session::remove(id);
    check_eq!((fresh, marked, crate::session::from_host(id)), (false, true, true));
    // For the admins: someone else's switches do not answer, with a card too.
    s.show_facts(&Facts { card: true, locked: true, ..facts.clone() });
    check!(!enabled(&s, status_page) && !enabled(&s, file_server) && !enabled(&s, remote) && text(&s, s.about).contains("admins"));
    s.show_facts(&facts);
    // Appearance, the wallpaper: none, or a picture of the home folder;
    // one set from elsewhere (by the command) is a choice too, by its path.
    check_eq!(open(&mut s, APPEARANCE), Some(true));
    let wallpaper = s.wallpaper;
    check_eq!((items(&s, wallpaper).as_str(), s.form.value(wallpaper), s.paper(0), s.paper(1)), ("None", 0, Some(None), None));
    let home = crate::desk::home().trim_end_matches('/');
    let pictures = alloc::vec![alloc::format!("{home}/bee.jpg"), alloc::format!("{home}/hive.png")];
    s.show_facts(&Facts { pictures: pictures.clone(), wallpaper: Some(pictures[1].clone()), ..facts.clone() });
    check_eq!((items(&s, wallpaper).as_str(), s.form.value(wallpaper), s.paper(2), s.paper(3)), ("None|bee.jpg|hive.png", 2, Some(Some(pictures[1].as_str())), None));
    s.show_facts(&Facts { pictures: pictures.clone(), wallpaper: Some(String::from("/elsewhere/sky.bmp")), ..facts.clone() });
    check_eq!((items(&s, wallpaper).as_str(), s.form.value(wallpaper), s.paper(3)), ("None|bee.jpg|hive.png|/elsewhere/sky.bmp", 3, Some(Some("/elsewhere/sky.bmp"))));
    // A choice is an action with its number; one that is not there is none.
    check_eq!((s.event(Event::Chosen(wallpaper, 1)), s.take_action(), s.event(Event::Chosen(wallpaper, 9)), s.take_action()), (false, Some(Action::Wallpaper(1)), false, None));
    // Many pictures: the first six. For the admins, as the command.
    let many: Vec<String> = (0..30).map(|n| alloc::format!("{home}/p{n:02}.png")).collect();
    s.show_facts(&Facts { pictures: many, locked: true, ..facts.clone() });
    check_eq!((s.form.widget(wallpaper).map(|w| w.items.len()), s.paper(6).is_some(), s.paper(7), enabled(&s, wallpaper), text(&s, s.about).contains("admins")), (Some(7), true, None, false, true));
    // A photo larger than the memory there is (here: a header that says
    // 6000 x 4000 in full color, 144 MiB of coefficients) is refused, with
    // the machine still standing.
    let mut huge = alloc::vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, 0x0F, 0xA0, 0x17, 0x70, 3];
    huge.extend([1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
    check!(beenet::jpeg::parse(&huge).is_err() && crate::image::decode(&huge).is_err());
    check!(beenet::jpeg::zeroed(usize::MAX / 8, 0u32).is_err() && beenet::jpeg::zeroed(3, 7u8) == Ok(alloc::vec![7, 7, 7]));
    // On another place the pictures are not looked for: the select keeps them.
    open(&mut s, 0);
    s.show_facts(&facts);
    check_eq!((s.form.widget(wallpaper).map(|w| w.items.len()), s.form.value(wallpaper), enabled(&s, wallpaper)), (Some(7), 0, true));
    // Appearance: dark, and another accent color, for this window.
    check_eq!((open(&mut s, APPEARANCE), text(&s, s.title).as_str(), shown(&s, s.dark)), (Some(true), "Appearance", true));
    // The screen: the resolution in use chosen, offered with the others;
    // a choice is tried, asked to keep; Go back (or Esc, or the time up)
    // gives the one before, Keep saves it.
    let items = |s: &Settings| s.form.widget(s.resolution).map(|w| w.items.clone()).unwrap_or_default();
    check_eq!((items(&s).len(), items(&s)[s.form.value(s.resolution) as usize].as_str(), enabled(&s, s.resolution), s.form.value(s.text_size)), (MODES.len(), "1920 x 1080", true, 0));
    // Every window closes with a change: asked first; Cancel shows the
    // screen as it is again.
    check_eq!((s.event(Event::Chosen(s.resolution, 1)), s.take_action(), s.form.popup()), (false, None, true));
    check_eq!((s.form.key(Key::Escape).map(|event| s.event(event)), s.take_action()), (Some(true), None));
    s.event(Event::Chosen(s.resolution, 1));
    check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action()), (Some(false), Some(Action::Resolution(1280, 720, true))));
    s.try_resolution((1920, 1080), (1280, 720), 1000);
    check_eq!((s.form.popup(), s.trial_due()), (true, Some(1000 + TRIAL_MS)));
    // Facts read meanwhile do not move the choice back.
    s.form.set_value(s.resolution, 1);
    s.show_facts(&facts);
    check_eq!(s.form.value(s.resolution), 1);
    check_eq!((s.form.key(Key::Escape).map(|event| s.event(event)), s.take_action(), s.trial_due()), (Some(false), Some(Action::Resolution(1920, 1080, false)), None));
    s.try_resolution((1920, 1080), (1280, 720), 1000);
    check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action(), s.trial_due()), (Some(false), Some(Action::KeepResolution(1280, 720)), None));
    // The time up: the question goes, the one before comes back.
    s.try_resolution((1920, 1080), (1280, 720), 1000);
    s.time_up();
    check_eq!((s.form.popup(), s.take_action(), s.trial_due()), (false, Some(Action::Resolution(1920, 1080, false)), None));
    s.time_up();
    check_eq!(s.take_action(), None);
    // A size not in the list is added in its place; a driver that cannot
    // change it (the firmware's), or no admin: not to be chosen.
    check_eq!(mode_list(Some((1440, 900))).iter().position(|m| *m == (1440, 900)), Some(4));
    check_eq!(mode_list(Some((1920, 1080))).len(), MODES.len());
    s.show_facts(&Facts { screen: Some((1366, 768, false)), font: 2, ..facts.clone() });
    check_eq!((items(&s)[s.form.value(s.resolution) as usize].as_str(), enabled(&s, s.resolution), s.form.value(s.text_size), enabled(&s, s.text_size)), ("1366 x 768", false, 2, true));
    s.show_facts(&Facts { locked: true, ..facts.clone() });
    check!(!enabled(&s, s.resolution) && !enabled(&s, s.text_size));
    s.show_facts(&facts);
    s.event(Event::Chosen(s.text_size, 1));
    check_eq!((s.form.popup(), s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action()), (true, Some(false), Some(Action::TextSize(1))));
    let dark = s.dark;
    s.form.set_value(dark, 1);
    check!(!s.event(Event::Toggled(dark, true)));
    check_eq!(s.form.theme(), DARK);
    let accent = s.accent;
    s.form.set_value(accent, 2);
    s.event(Event::Chosen(accent, 2));
    check_eq!(s.form.theme(), Theme { accent: ACCENTS[2].1, ..DARK });
    s.form.set_value(dark, 0);
    s.event(Event::Toggled(dark, false));
    check_eq!(s.form.theme(), Theme { accent: ACCENTS[2].0, ..LIGHT });
    // Each choice is an action too: the look for every new window.
    check_eq!(s.take_action(), Some(Action::Look(false, 2)));
    // The numbers read again: what was chosen here stays (someone who is
    // no admin has it for this window). When the system's look is another
    // than it was, the window follows it.
    s.show_facts(&facts);
    check_eq!((s.form.theme(), s.form.value(accent)), (Theme { accent: ACCENTS[2].0, ..LIGHT }, 2));
    s.show_facts(&Facts { look: (true, 4), ..facts.clone() });
    check_eq!((s.form.theme(), s.form.value(dark), s.form.value(accent)), (Theme { accent: ACCENTS[4].1, ..DARK }, 1, 4));
    s.show_facts(&facts);
    check_eq!((s.form.theme(), s.form.value(dark), s.form.value(accent)), (LIGHT, 0, 0));
    // A form that follows the system's theme takes a new one at its next
    // tick; one with a theme of its own does not, and a form that was
    // given one stops following, until it is told to follow again.
    {
        use crate::ui::{set_system_theme, system_theme, Form};
        let before = system_theme();
        let green = Theme { accent: ACCENTS[1].1, ..DARK };
        let (mut follower, mut own) = (Form::of_system(), Form::new(LIGHT));
        check_eq!(follower.theme(), before);
        (follower.take_dirty(), own.take_dirty());
        set_system_theme(green);
        check_eq!((follower.theme(), follower.take_dirty()), (before, false));
        (follower.tick(0), own.tick(0));
        check_eq!((follower.theme(), follower.take_dirty(), own.theme(), own.take_dirty()), (green, before != green, LIGHT, false));
        follower.set_theme(LIGHT);
        set_system_theme(DARK);
        follower.tick(1);
        check_eq!(follower.theme(), LIGHT);
        follower.follow_system();
        check_eq!(follower.theme(), DARK);
        set_system_theme(before);
        follower.tick(2);
        check_eq!((follower.theme(), system_theme()), (before, before));
    }
    // A window opened under a dark look is dark from the start.
    let night = Settings::new(&Facts { look: (true, 1), ..facts.clone() });
    check_eq!((night.form.theme(), night.form.value(night.dark), night.form.value(night.accent)), (Theme { accent: ACCENTS[1].1, ..DARK }, 1, 1));
    // The saved look, there and back; nonsense is no look.
    use crate::settings::{look_text, parse_look, theme_of};
    for look in [(false, 0), (true, 4), (true, 0), (false, 3)] {
        check_eq!(parse_look(&look_text(look)), Some(look));
    }
    check_eq!((look_text((true, 2)).as_str(), theme_of((false, 0)), theme_of((true, 0))), ("dark 2\n", LIGHT, DARK));
    for bad in ["", "dark", "dark 5", "dark -1", "grey 1", "light 1 2", "dark x", "\u{0}"] {
        check_eq!(parse_look(bad), None);
    }
    // Updates, by the keys: the sidebar has them after the click. The
    // switch is as the machine has it; switching on asks first, off not.
    check_eq!(s.form.key(Key::Down).map(|event| s.event(event)), Some(true));
    check_eq!((text(&s, s.title).as_str(), shown(&s, s.auto_update), shown(&s, s.site), PLACES[UPDATES]), ("Updates", true, false, "Updates"));
    use crate::bootslots::{Phase, State};
    let state = State { good: b'a', trial: b'b', phase: Phase::Failed, build: 557, default: b'a' };
    s.show_facts(&Facts { auto_update: true, hive: (true, true), slots: Some((b'a', false, state)), ..facts.clone() });
    check_eq!((s.form.value(s.auto_update), text(&s, s.source).as_str(), text(&s, s.slot_values[0]).as_str(), text(&s, s.slot_values[1]).as_str(), text(&s, s.slot_values[2]).as_str()), (1, "The AI host", "Slot A", "b557, slot B: rolled back", "Slot A"));
    check_eq!((s.event(Event::Toggled(s.auto_update, false)), s.take_action(), s.form.popup()), (false, Some(Action::AutoUpdate(false)), false));
    s.form.set_value(s.auto_update, 1);
    s.event(Event::Toggled(s.auto_update, true));
    check_eq!((s.form.popup(), s.form.key(Key::Escape).map(|event| s.event(event)), s.take_action(), s.form.value(s.auto_update)), (true, Some(false), None, 0));
    s.form.set_value(s.auto_update, 1);
    s.event(Event::Toggled(s.auto_update, true));
    check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action()), (Some(false), Some(Action::AutoUpdate(true))));
    s.show_facts(&Facts { locked: true, ..facts.clone() });
    check!(!enabled(&s, s.auto_update) && text(&s, s.about).contains("admins") && text(&s, s.slot_values[0]) == "Not a disk with two slots");
    s.show_facts(&facts);
    // The words of the rows, as a trial goes.
    check_eq!(slot_rows(Some((b'b', true, State { good: b'a', trial: b'b', phase: Phase::Armed, build: 9, default: b'a' }))), [String::from("Slot B, on trial"), String::from("b9, slot B: on trial"), String::from("Slot A")]);
    check_eq!(slot_rows(Some((b'a', false, State { good: b'a', trial: b'-', phase: Phase::Ok, build: 0, default: b'a' })))[1].as_str(), "None yet");
    check_eq!(slot_rows(Some((b'a', false, State { good: b'b', trial: b'b', phase: Phase::Pending, build: 12, default: b'b' })))[1].as_str(), "b12, slot B: starts next");
    check_eq!((source_words((false, true)), source_words((true, false)), source_words((true, true))), ("The AI host (AI is off)", "The AI host (not connected)", "The AI host"));
    // Every value fits its row, in the narrowest window too (a build of
    // five digits included).
    let longest = State { good: b'a', trial: b'b', phase: Phase::Pending, build: 99_999, default: b'b' };
    for words in slot_rows(Some((b'b', true, longest))).iter().chain(slot_rows(None).iter()).map(String::as_str).chain([source_words((false, false)), source_words((true, false))]) {
        check!(words.chars().count() <= crate::settings::MOST_VALUE);
    }
    // Keys from the host: a window they went to does not switch the remote
    // desktop or automatic updates on; off it may, and an unmarked window may.
    use crate::settings::refused_afar;
    let window = crate::session::open().ok_or("no session")?;
    let before = [refused_afar(Action::AutoUpdate(true), Some(window)), refused_afar(Action::RemoteDesktop(true), Some(window)), refused_afar(Action::AutoUpdate(true), None)];
    crate::session::mark_from_host(window);
    let after = [refused_afar(Action::AutoUpdate(true), Some(window)), refused_afar(Action::RemoteDesktop(true), Some(window)), refused_afar(Action::AutoUpdate(false), Some(window)), refused_afar(Action::Tile(true), Some(window)), refused_afar(Action::AddUser, Some(window)), refused_afar(Action::RemoveUser(0), Some(window))];
    crate::session::remove(window);
    check_eq!((before, after), ([false, false, false], [true, true, false, false, true, true]));
    // Restarting is not refused afar: the host's own shell may `reboot`.
    check!(!refused_afar(Action::Restart, Some(window)) && !refused_afar(Action::ShutDown, Some(window)));
    check!(refused_afar(Action::Ai(true), Some(window)) && refused_afar(Action::RemoteControl(true), Some(window)) && !refused_afar(Action::Ai(false), Some(window)));
    // Users, one more down. No accounts: words instead of the list, and
    // no Remove; then two, one chosen, Remove asks first.
    check_eq!(s.form.key(Key::Down).map(|event| s.event(event)), Some(true));
    check_eq!((text(&s, s.title).as_str(), PLACES[USERS], shown(&s, s.accounts_list), shown(&s, s.no_accounts), shown(&s, s.remove), shown(&s, s.add)), ("Users", "Users", false, true, false, true));
    let two = alloc::vec![(String::from("ann"), true), (String::from("bob"), false)];
    s.show_facts(&Facts { accounts: two.clone(), me: Some(String::from("ann")), ..facts.clone() });
    check_eq!((shown(&s, s.accounts_list), shown(&s, s.no_accounts), shown(&s, s.remove)), (true, false, true));
    let items = s.form.widget(s.accounts_list).map(|w| w.items.clone()).unwrap_or_default();
    check_eq!(items, alloc::vec![String::from("ann  (admin, you)"), String::from("bob")]);
    s.form.set_value(s.accounts_list, 1);
    check_eq!((s.event(Event::Clicked(s.remove)), s.take_action(), s.form.popup()), (false, None, true));
    check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action(), s.account(1)), (Some(false), Some(Action::RemoveUser(1)), Some("bob")));
    // The same list again keeps the choice; a new account: checked first.
    s.show_facts(&Facts { accounts: two.clone(), me: Some(String::from("ann")), ..facts.clone() });
    check_eq!(s.form.value(s.accounts_list), 1);
    s.form.set_text(s.new_name, "cy");
    s.form.set_text(s.new_password, "secret1");
    s.form.set_text(s.new_again, "secret2");
    check_eq!((s.event(Event::Clicked(s.add)), s.take_action(), s.form.noticed()), (false, None, Some("The two passwords differ")));
    s.form.set_text(s.new_again, "secret1");
    s.form.set_value(s.new_admin, 1);
    check_eq!((s.event(Event::Submitted(s.new_again)), s.take_action(), s.new_account()), (false, Some(Action::AddUser), (String::from("cy"), String::from("secret1"), true)));
    s.clear_account(false);
    check_eq!(s.new_account(), (String::from("cy"), String::new(), true));
    s.clear_account(true);
    check_eq!(s.new_account(), (String::new(), String::new(), false));
    // While the question is open the list stays as it was (the answer is
    // about the row it named).
    s.form.set_value(s.accounts_list, 1);
    s.event(Event::Clicked(s.remove));
    s.show_facts(&Facts { accounts: alloc::vec![(String::from("ann"), true)], me: Some(String::from("ann")), ..facts.clone() });
    check_eq!((s.form.popup(), s.account(1)), (true, Some("bob")));
    s.form.key(Key::Escape).map(|event| s.event(event));
    check_eq!(s.take_action(), None);
    // Someone who is no admin sees the list, and changes nothing.
    s.show_facts(&Facts { accounts: two, me: Some(String::from("bob")), locked: true, ..facts.clone() });
    check!(!enabled(&s, s.add) && !enabled(&s, s.remove) && !enabled(&s, s.new_name) && text(&s, s.about).contains("admins"));
    // But a new password of their own: not another's. The card asks for
    // the current one where the name was, and the new one twice.
    s.form.set_value(s.accounts_list, 0);
    check_eq!((enabled(&s, s.password), s.event(Event::Clicked(s.password)), s.form.noticed()), (true, false, Some("Only an admin sets another's password: choose your own")));
    s.form.set_value(s.accounts_list, 1);
    s.event(Event::Clicked(s.password));
    let hint = s.form.widget(s.new_name).map(|w| (w.hint.clone(), w.secret)).unwrap_or_default();
    check_eq!((text(&s, s.add).as_str(), text(&s, s.password).as_str(), hint, shown(&s, s.new_admin)), ("Change", "Cancel", (String::from("Current password"), true), false));
    check!(enabled(&s, s.new_name) && enabled(&s, s.new_password) && enabled(&s, s.add) && !enabled(&s, s.remove));
    s.form.set_text(s.new_password, "better1");
    s.form.set_text(s.new_again, "better1");
    check_eq!((s.event(Event::Clicked(s.add)), s.take_action(), s.form.noticed()), (false, None, Some("Type the current password first")));
    s.form.set_text(s.new_name, "old-one");
    check_eq!((s.event(Event::Clicked(s.add)), s.take_action(), s.new_password()), (false, Some(Action::SetPassword), Some((String::from("bob"), Some(String::from("old-one")), String::from("better1")))));
    // Cancel: a new account again, the fields empty (the current
    // password too).
    s.event(Event::Clicked(s.password));
    check_eq!((text(&s, s.add).as_str(), text(&s, s.new_name).as_str(), text(&s, s.new_password).as_str(), s.new_password(), shown(&s, s.new_admin)), ("Add", "", "", None, true));
    // Someone else logged in meanwhile, or another place chosen: the card
    // is for a new account again, nothing typed stays.
    let two = alloc::vec![(String::from("ann"), true), (String::from("bob"), false)];
    s.event(Event::Clicked(s.password));
    s.form.set_text(s.new_name, "old-one");
    s.show_facts(&Facts { accounts: two.clone(), me: Some(String::from("ann")), ..facts.clone() });
    check_eq!((s.new_password(), text(&s, s.new_name).as_str(), text(&s, s.add).as_str()), (None, "", "Add"));
    s.show_facts(&Facts { accounts: two.clone(), me: Some(String::from("bob")), locked: true, ..facts.clone() });
    s.form.set_value(s.accounts_list, 1);
    s.event(Event::Clicked(s.password));
    s.form.set_text(s.new_name, "old-one");
    s.event(Event::Chosen(s.sidebar, AI));
    s.event(Event::Chosen(s.sidebar, USERS));
    check_eq!((s.new_password(), text(&s, s.new_name).as_str()), (None, ""));
    // A disabled widget does not get the keys.
    s.form.set_focus(s.remove);
    check!(s.form.focus() != Some(s.remove));
    // An admin sets another's: its name shows, not to be typed over, and
    // no current password.
    s.show_facts(&Facts { accounts: alloc::vec![(String::from("ann"), true), (String::from("bob"), false)], me: Some(String::from("ann")), ..facts.clone() });
    s.form.set_value(s.accounts_list, 1);
    s.event(Event::Clicked(s.password));
    check_eq!((text(&s, s.new_name).as_str(), enabled(&s, s.new_name), enabled(&s, s.new_password)), ("bob", false, true));
    s.form.set_text(s.new_password, "short");
    s.form.set_text(s.new_again, "short");
    check_eq!((s.event(Event::Clicked(s.add)), s.take_action(), s.form.noticed()), (false, None, Some("A password needs at least 6 characters")));
    s.form.set_text(s.new_password, "bobs-new");
    s.form.set_text(s.new_again, "bobs-new");
    check_eq!((s.event(Event::Submitted(s.new_again)), s.take_action(), s.new_password()), (false, Some(Action::SetPassword), Some((String::from("bob"), None, String::from("bobs-new")))));
    s.set_changing(None);
    check!(refused_afar(Action::SetPassword, Some(window)));
    s.show_facts(&facts);
    check_eq!((account_row("a", true, false).as_str(), account_row("b", false, true).as_str(), account_row("c", false, false).as_str()), ("a  (admin)", "b  (you)", "c"));
    check_eq!(check_account("ann", "secret", "secret", &["bob"]), Ok(()));
    check_eq!(check_account("Ann", "secret", "secret", &[]).is_err(), true);
    check_eq!(check_account("bob", "secret", "secret", &["bob"]), Err("There is an account with that name already"));
    check_eq!(check_account("cy", "short", "short", &[]), Err("A password needs at least 6 characters"));
    // Too long in bytes, as the login counts them, though not in letters.
    let long = "é".repeat(40);
    check_eq!(check_account("cy", &long, &long, &[]), Err("That password is too long"));
    // The two columns of the new account stay apart in a narrow window.
    s.form.resize(330, 300);
    let edge = |s: &Settings, id: usize| s.form.widget(id).map(|w| (w.rect.x, w.rect.x + w.rect.width)).unwrap_or_default();
    check!(edge(&s, s.new_name).1 < edge(&s, s.new_password).0 && edge(&s, s.new_password).1 <= 200 + 416 - NARROWEST - 16);
    s.form.resize(640, 400);
    // AI, one more down: the kill switch and remote control as the
    // machine has them; switching either on asks first, off does not.
    check_eq!(s.form.key(Key::Down).map(|event| s.event(event)), Some(true));
    check_eq!((text(&s, s.title).as_str(), PLACES[AI], shown(&s, s.ai_switch), shown(&s, s.control)), ("AI", "AI", true, true));
    let link = Some((String::from("hp"), true, None, true, 125_000));
    s.show_facts(&Facts { ai: (true, true), link: link.clone(), ..facts.clone() });
    check_eq!((s.form.value(s.ai_switch), s.form.value(s.control), enabled(&s, s.control), text(&s, s.link_values[0]).as_str(), text(&s, s.link_values[1]).as_str()), (1, 1, true, "hp", "Connected, 2m 05s"));
    check_eq!((s.event(Event::Toggled(s.ai_switch, false)), s.take_action(), s.form.popup()), (false, Some(Action::Ai(false)), false));
    check_eq!((s.event(Event::Toggled(s.control, false)), s.take_action(), s.form.popup()), (false, Some(Action::RemoteControl(false)), false));
    for (switch, action) in [(s.ai_switch, Action::Ai(true)), (s.control, Action::RemoteControl(true))] {
        s.form.set_value(switch, 1);
        s.event(Event::Toggled(switch, true));
        check_eq!((s.form.popup(), s.form.key(Key::Escape).map(|event| s.event(event)), s.take_action(), s.form.value(switch)), (true, Some(false), None, 0));
        s.form.set_value(switch, 1);
        s.event(Event::Toggled(switch, true));
        check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action()), (Some(false), Some(action)));
    }
    // AI off, the link closed: remote control still on can be switched
    // off, but once off not on again until the AI is on.
    s.show_facts(&Facts { ai: (false, true), link: link.clone(), ..facts.clone() });
    check_eq!((enabled(&s, s.control), text(&s, s.link_values[1]).as_str()), (true, "Closed: AI is off"));
    check_eq!((s.event(Event::Toggled(s.control, false)), s.take_action()), (false, Some(Action::RemoteControl(false))));
    s.show_facts(&Facts { ai: (false, false), link: link.clone(), ..facts.clone() });
    check!(!enabled(&s, s.control));
    s.show_facts(&Facts { locked: true, ..facts.clone() });
    check!(!enabled(&s, s.ai_switch) && !enabled(&s, s.control) && text(&s, s.about).contains("admins"));
    s.show_facts(&facts);
    check_eq!(link_rows(true, None, false), [String::from("-"), String::from("Not set up (ai connect)")]);
    check_eq!(link_rows(true, None, true)[1].as_str(), "Over COM2");
    check_eq!(link_rows(true, Some(&(String::from("hp"), false, None, false, 0)), false)[1].as_str(), "Not connected");
    check_eq!(link_rows(true, Some(&(String::from("hp"), true, None, false, 0)), false)[1].as_str(), "Connecting");
    let long = (String::from("a-machine-name-that-is-far-too-long"), false, Some(String::from("the host refused the pairing key")), false, 360_000_000);
    for words in link_rows(true, Some(&long), false) {
        check!(words.chars().count() <= crate::settings::MOST_VALUE);
    }
    // Storage, one more down: a card for each disk, at most four; the
    // rest named in a line.
    check_eq!(s.form.key(Key::Down).map(|event| s.event(event)), Some(true));
    check_eq!((text(&s, s.title).as_str(), PLACES[STORAGE], shown(&s, s.disk_widgets[0][0])), ("Storage", "Storage", false));
    let disk = |name: &str, place: &str, used: u64, all: u64| (String::from(name), String::from(place), used, all);
    s.show_facts(&Facts { disks: alloc::vec![disk("System", "/", 3 << 20, 100 << 20), disk("", "/disks/usb5", 13 << 30, 867 << 30)], ..facts.clone() });
    check_eq!((shown(&s, s.disk_widgets[0][0]), shown(&s, s.disk_widgets[1][3]), shown(&s, s.disk_widgets[2][0]), text(&s, s.more_disks).as_str()), (true, true, false, ""));
    check_eq!((text(&s, s.disk_widgets[1][1]).as_str(), text(&s, s.disk_widgets[1][2]).as_str(), s.form.value(s.disk_widgets[1][3]), s.form.value(s.disk_widgets[0][3])), ("/disks/usb5", "13 of 867 GiB", 2, 3));
    check!(shown(&s, s.refresh));
    let many: Vec<_> = (0..6).map(|i| disk("d", "/disks/d", i, 10)).collect();
    s.show_facts(&Facts { disks: many, ..facts.clone() });
    check_eq!((shown(&s, s.disk_widgets[MOST_DISKS - 1][0]), text(&s, s.more_disks).as_str()), (true, "And 2 more: the command df lists them all"));
    check_eq!((space_text(1, 100 << 20).as_str(), space_text(10 << 30, 20 << 30).as_str()), ("1 of 100 MiB", "10 of 20 GiB"));
    // Full is full, not more; a little in use shows on the meter.
    let all = (867u64 << 30) + 12345;
    check_eq!((space_text(all, all).as_str(), crate::settings::disk_percent(1 << 20, all), crate::settings::disk_percent(0, all)), ("868 of 868 GiB", 1, 0));
    // The line about more disks is inside the window (400 high).
    check!(s.form.widget(s.more_disks).is_some_and(|w| w.rect.y + w.rect.height <= 400));
    // About: one more down.
    check_eq!(s.form.key(Key::Down).map(|event| s.event(event)), Some(true));
    check_eq!((text(&s, s.title).as_str(), shown(&s, s.site), shown(&s, s.refresh), PLACES[crate::settings::ABOUT]), ("About", true, false, "About"));
    // Restart and Shut down: on the System page, each asks first; Esc
    // and nothing happens, the second button gives the action.
    check_eq!(open(&mut s, 0), Some(true));
    check!(shown(&s, s.restart) && shown(&s, s.shut_down) && !shown(&s, s.add));
    // Tab goes Refresh, Restart, Shut down: left to right.
    check!(s.refresh < s.restart && s.restart < s.shut_down);
    for (button, action) in [(s.restart, Action::Restart), (s.shut_down, Action::ShutDown)] {
        check_eq!((s.event(Event::Clicked(button)), s.take_action(), s.form.popup()), (false, None, true));
        check_eq!((s.form.key(Key::Escape).map(|event| s.event(event)), s.take_action()), (Some(false), None));
        s.event(Event::Clicked(button));
        check_eq!((s.form.key(Key::Enter).map(|event| s.event(event)), s.take_action()), (Some(false), Some(action)));
    }
    s.show_facts(&Facts { locked: true, ..facts.clone() });
    check!(!enabled(&s, s.restart) && !enabled(&s, s.shut_down));
    s.show_facts(&facts);
    // Refresh asks for the numbers again.
    check!(s.event(Event::Clicked(s.refresh)));
    // The window's size: laid out for 640 x 400, the card of "Desktop" is
    // at 200..616 and its switch ends 16 before that. Wider: the card
    // grows and the switch goes along, but no more than WIDEST; narrower:
    // the card shrinks, the switch stays on it, but no more than NARROWEST
    // (the selects stay clear of the names, which end before 392).
    let place = |s: &Settings, id: usize| s.form.widget(id).map(|w| (w.rect.x, w.rect.width)).unwrap_or_default();
    let card = s.desktop_card;
    check_eq!((place(&s, card), place(&s, s.tile), place(&s, s.sidebar)), ((200, 416), (564, 36), (0, 176)));
    s.form.resize(740, 500);
    check_eq!((place(&s, card), place(&s, s.tile), place(&s, s.zone), place(&s, s.sidebar)), ((200, 516), (664, 36), (484, 216), (0, 176)));
    s.form.resize(1600, 900);
    check_eq!((place(&s, card), place(&s, s.tile)), ((200, 416 + WIDEST), (564 + WIDEST, 36)));
    s.form.resize(600, 400);
    check_eq!((place(&s, card), place(&s, s.tile), place(&s, s.volume)), ((200, 376), (524, 36), (424, 136)));
    s.form.resize(330, 300);
    check_eq!((place(&s, card), place(&s, s.tile), place(&s, s.zone)), ((200, 416 - NARROWEST), (564 - NARROWEST, 36), (384 - NARROWEST, 216)));
    Ok(())
}

fn ui_card() -> TestResult {
    use crate::appui::AppUi;
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{card_color, is_dark, mix, Form, Kind, DARK, LIGHT};
    let mut form = Form::new(LIGHT);
    form.set_design(300, 200);
    // A label before the card, the card at 20..220, 20..120, on it a label,
    // a line and a check box; a label half on it, and one beside it.
    let before = form.add(Rect::new(30, 30, 80, 20), "x", Kind::Label);
    let card = form.add(Rect::new(20, 20, 200, 100), "", Kind::Card);
    form.add(Rect::new(40, 60, 80, 20), "x", Kind::Label);
    form.add(Rect::new(36, 90, 184, 1), "", Kind::Line);
    let check = form.add(Rect::new(140, 60, 60, 20), "", Kind::Checkbox { on: false });
    form.add(Rect::new(200, 130, 60, 20), "x", Kind::Label);
    form.add(Rect::new(180, 100, 80, 40), "x", Kind::Label);
    let surface = Surface::new(300, 200, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    form.draw(&canvas);
    let sheet = card_color(&LIGHT);
    check!(sheet != LIGHT.surface);
    // The sheet, a faint line around it, round corners, and under it two
    // rows of shadow that stop short of the corners.
    check_eq!((canvas.pixel(120, 40), canvas.pixel(120, 20), canvas.pixel(20, 60), canvas.pixel(20, 20)), (sheet, mix(sheet, LIGHT.border, 115), mix(sheet, LIGHT.border, 115), LIGHT.surface));
    check_eq!((canvas.pixel(120, 117), canvas.pixel(120, 118), canvas.pixel(120, 119)), (mix(sheet, LIGHT.border, 115), mix(LIGHT.surface, LIGHT.text, 20), mix(LIGHT.surface, LIGHT.text, 10)));
    check_eq!((canvas.pixel(22, 118), canvas.pixel(22, 119), canvas.pixel(120, 120)), (LIGHT.surface, LIGHT.surface, LIGHT.surface));
    // A widget on it is drawn on the sheet: the room around a label's
    // letter, and around a check box. A line on it is fainter than one elsewhere.
    check_eq!((canvas.pixel(41, 61), canvas.pixel(139, 65), canvas.pixel(100, 90)), (sheet, sheet, mix(sheet, LIGHT.border, 96)));
    // One that is only half on it, or beside it, is on the window; so is
    // one added before the card (the card is drawn over it).
    check_eq!((canvas.pixel(201, 131), canvas.pixel(230, 101), canvas.pixel(31, 31)), (LIGHT.surface, LIGHT.surface, sheet));
    // Nothing to click, and no stop for Tab: the check box on it is.
    check_eq!((form.pointer(60, 40, true), form.pointer(60, 40, false), form.focus()), (None, None, None));
    form.key(Key::Tab);
    check_eq!(form.focus(), Some(check));
    // Hidden, what was on it is on the window again; dark, the sheet is the dark one.
    form.set_visible(card, false);
    form.draw(&canvas);
    check_eq!((canvas.pixel(120, 40), canvas.pixel(41, 61)), (LIGHT.surface, LIGHT.surface));
    form.set_visible(card, true);
    form.set_visible(before, false);
    form.set_theme(DARK);
    form.draw(&canvas);
    check_eq!((canvas.pixel(120, 40), canvas.pixel(41, 61), canvas.pixel(250, 180)), (card_color(&DARK), card_color(&DARK), DARK.surface));
    // On a dark window no shadow under it; its top edge catches light.
    check!(is_dark(&DARK) && !is_dark(&LIGHT));
    check_eq!((canvas.pixel(120, 118), canvas.pixel(120, 119), canvas.pixel(120, 21)), (DARK.surface, DARK.surface, mix(card_color(&DARK), 0xFFFFFF, 15)));
    // Too small to be a sheet: nothing, and no trouble.
    form.add(Rect::new(240, 20, 10, 10), "", Kind::Card);
    form.add(Rect::new(240, 40, 0, 0), "", Kind::Card);
    form.draw(&canvas);
    check_eq!(canvas.pixel(244, 24), DARK.surface);
    // For apps: kind 37.
    let mut ui = AppUi::new();
    let sheet = ui.add(37, [10, 10, 200, 100], "", 0, 0).ok_or("no card")?;
    check_eq!(ui.form.widget(sheet).map(|w| w.kind), Some(Kind::Card));
    Ok(())
}

fn ui_large_letters() -> TestResult {
    use crate::font::{FONT, GLYPH_HEIGHT, GLYPH_WIDTH};
    use crate::ui::large_glyph;
    // Every pixel doubled, the way it was: what smoothing is compared with.
    let doubled = |code: u8| -> [u16; 2 * GLYPH_HEIGHT] {
        core::array::from_fn(|row| (0..GLYPH_WIDTH).filter(|x| FONT[code as usize][row / 2] & (0x80 >> x) != 0).fold(0, |bits, x| bits | 0xC000 >> (2 * x)))
    };
    // Nothing stays nothing, a full block stays full.
    check!(large_glyph(b' ').iter().all(|row| *row == 0) && large_glyph(0xDB).iter().all(|row| *row == 0xFFFF));
    // Straight strokes only (a line across, the block's halves): doubled, no more.
    for code in [b'-', b'_', b'=', 0xDC, 0xDD] {
        check_eq!(large_glyph(code), doubled(code));
    }
    // A slanted stroke: steps of one pixel now, so the two rows of a font row differ somewhere.
    let slash = large_glyph(b'/');
    check!(slash != doubled(b'/') && (0..GLYPH_HEIGHT).any(|y| slash[2 * y] != slash[2 * y + 1]));
    // No letter, digit or sign gains or loses much: its ink is within a
    // quarter of the doubled one's (a full stop is all corners: 4 pixels of 16).
    let count = |rows: &[u16; 2 * GLYPH_HEIGHT]| rows.iter().map(|row| row.count_ones()).sum::<u32>();
    for code in b'!'..=b'~' {
        let (smooth, plain) = (count(&large_glyph(code)), count(&doubled(code)));
        check!(smooth.abs_diff(plain) * 4 <= plain);
    }
    Ok(())
}

fn ui_focus_ring() -> TestResult {
    use crate::display::PixelFormat;
    use crate::gfx::{Rect, Surface};
    use crate::ui::{Form, Kind, LIGHT};
    let surface = Surface::new(200, 100, PixelFormat::Xrgb8888).ok_or("no memory for a picture")?;
    let canvas = surface.canvas();
    let mut form = Form::new(LIGHT);
    form.set_design(200, 100);
    // A button at 20..100, 20..52 and a switch (36 x 20) with a name at 20.., 62..86.
    let button = form.add(Rect::new(20, 20, 80, 32), "Go", Kind::Button { primary: false });
    let switch = form.add(Rect::new(20, 62, 160, 24), "Dark", Kind::Switch { on: false });
    // Tab: the keys are at the button, and a line around it says so (3 outside it).
    form.key(Key::Tab);
    form.draw(&canvas);
    check_eq!((form.focus(), canvas.pixel(60, 17), canvas.pixel(60, 60)), (Some(button), LIGHT.accent, LIGHT.surface));
    // A click on it: the keys stay there, but nobody needs to be told. A key brings the line back.
    form.pointer(60, 36, true);
    form.pointer(60, 36, false);
    form.draw(&canvas);
    check_eq!((form.focus(), canvas.pixel(60, 17)), (Some(button), LIGHT.surface));
    form.key(Key::Tab);
    form.draw(&canvas);
    // Around a switch the line is round as the switch (20..56, 64..84), and leaves its name out.
    check_eq!((form.focus(), canvas.pixel(38, 61), canvas.pixel(17, 74), canvas.pixel(59, 74)), (Some(switch), LIGHT.accent, LIGHT.accent, LIGHT.surface));
    check_eq!((canvas.pixel(18, 62), canvas.pixel(120, 59), canvas.pixel(183, 74)), (LIGHT.surface, LIGHT.surface, LIGHT.surface));
    // Off, the switch has the color of a border (it shows on a white card); so has what is left of a slider.
    check_eq!(canvas.pixel(46, 74), LIGHT.border);
    Ok(())
}
