//! Self-tests that run inside the kernel, on the real board as in QEMU:
//! at every start (the banner shows the result) and with `selftest`.
//! Add a test: write a function and list it in `TESTS`.

extern crate alloc;

use crate::dwc2::Speed;
use crate::layouts::Layout;
use crate::{board, dtb, ethernet, heap, hive, irq, keys, mailbox, mmu, println, timer, uart, usb, usbhost};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

type Outcome = Result<(), &'static str>;

macro_rules! check {
    ($condition:expr) => {
        if !$condition {
            return Err(concat!(stringify!($condition), " (line ", line!(), ")"));
        }
    };
}

macro_rules! check_eq {
    ($left:expr, $right:expr) => {
        if $left != $right {
            return Err(concat!(stringify!($left), " != ", stringify!($right), " (line ", line!(), ")"));
        }
    };
}

const TESTS: &[(&str, fn() -> Outcome)] = &[
    ("uart divisor", uart_divisor),
    ("board names", board_names),
    ("mailbox message layout", mailbox_layout),
    ("firmware answers", firmware_answers),
    ("mmu and cache on", mmu_on),
    ("memory kinds", memory_kinds),
    ("heap", heap_works),
    ("timer counts", timer_counts),
    ("timer interrupts", timer_interrupts),
    ("usb device descriptor", usb_device_descriptor),
    ("usb hub descriptor and port status", usb_hub),
    ("usb configuration (shared with the PC)", usb_configuration),
    ("keyboard reports to characters", keyboard_typing),
    ("network card endpoints", network_endpoints),
    ("network frames of the Pi's chip", network_frames),
    ("command line from the device tree", device_tree),
    ("beehive settings and lines", beehive_link),
];

/// Run every test; with `verbose` one line per test. Returns (passed, failed).
pub fn run(verbose: bool) -> (usize, usize) {
    let (mut passed, mut failed) = (0, 0);
    for (name, test) in TESTS {
        match test() {
            Ok(()) => {
                passed += 1;
                if verbose {
                    println!("  ok    {}", name);
                }
            }
            Err(what) => {
                failed += 1;
                println!("  FAIL  {}: {}", name, what);
            }
        }
    }
    (passed, failed)
}

fn uart_divisor() -> Outcome {
    // The well-known values for 115200 baud.
    check_eq!(uart::divisor(48_000_000, 115_200), (26, 3));
    check_eq!(uart::divisor(4_000_000, 115_200), (2, 11));
    check_eq!(uart::divisor(3_000_000, 115_200), (1, 40));
    Ok(())
}

fn board_names() -> Outcome {
    check_eq!(board::model_name(0xa02082), "Raspberry Pi 3 Model B");
    check_eq!(board::model_name(0xa22082), "Raspberry Pi 3 Model B");
    check_eq!(board::model_name(0xa020d3), "Raspberry Pi 3 Model B+");
    check_eq!(board::model_name(0x0010), "Raspberry Pi (old revision code)");
    check_eq!(board::model_name(0xa02ff0), "Raspberry Pi (unknown model)");
    Ok(())
}

fn mailbox_layout() -> Outcome {
    let mut m = mailbox::Message::new();
    check_eq!(core::mem::align_of::<mailbox::Message>(), 64);
    check_eq!(m.tag(0x1234, &[7, 8], 3), Some(5));
    check_eq!(m.get(2), 0x1234);
    check_eq!(m.get(3), 12); // room for three words, in bytes
    check_eq!(m.get(4), 0);
    check_eq!((m.get(5), m.get(6), m.get(7)), (7, 8, 0));
    check_eq!(m.tag(0x5678, &[], 1), Some(11));
    // A tag that does not fit is refused, and nothing is written.
    check_eq!(m.tag(0x9999, &[], 100), None);
    check_eq!(m.get(12), 0);
    check_eq!(m.get(1000), 0);
    Ok(())
}

fn firmware_answers() -> Outcome {
    check!(board::revision().is_some());
    let memory = board::memory_bytes().ok_or("no memory size")?;
    check!(memory >= 128 << 20);
    Ok(())
}

fn mmu_on() -> Outcome {
    check!(mmu::enabled());
    Ok(())
}

fn memory_kinds() -> Outcome {
    // The heap is cached memory, the device registers are not.
    check!(mmu::is_cached(mmu::block_entry(32 << 20)));
    check!(!mmu::is_cached(mmu::block_entry(crate::mmio::BASE)));
    check!(mmu::block_entry(crate::mmio::BASE) & 1 == 1);
    Ok(())
}

fn heap_works() -> Outcome {
    let (used_before, size) = heap::usage();
    check!(size > 32 << 20);
    {
        let boxed = Box::new(0x1234_5678_9ABC_DEF0u64);
        check_eq!(*boxed, 0x1234_5678_9ABC_DEF0);
        let mut numbers: Vec<u32> = Vec::new();
        for i in 0..10_000 {
            numbers.push(i * 3);
        }
        check_eq!(numbers.iter().map(|&n| n as u64).sum::<u64>(), 3 * 9_999 * 10_000 / 2);
        let mut text = String::from("bee");
        text.push_str("coders");
        check_eq!(text, "beecoders");
        check!(heap::usage().0 > used_before);
    }
    // Everything was given back.
    check_eq!(heap::usage().0, used_before);
    Ok(())
}

fn timer_counts() -> Outcome {
    let before = timer::micros();
    timer::delay_us(2_000);
    let passed = timer::micros() - before;
    check!((2_000..20_000).contains(&passed));
    Ok(())
}

fn timer_interrupts() -> Outcome {
    // 50 ms are 5 ticks; allow one either side, and some more for a slow
    // emulator.
    let before = irq::ticks();
    timer::delay_us(50_000);
    let ticks = irq::ticks() - before;
    check!((4..=8).contains(&ticks));
    Ok(())
}

/// The device descriptor of the Pi 3B's own hub.
const HUB_DEVICE: [u8; 18] = [18, 1, 0x00, 0x02, 9, 0, 2, 64, 0x24, 0x04, 0x14, 0x95, 0x00, 0x02, 0, 0, 0, 1];

fn usb_device_descriptor() -> Outcome {
    let d = usbhost::parse_device(&HUB_DEVICE).ok_or("not read")?;
    check_eq!((d.vendor, d.product, d.class, d.max_packet, d.configurations), (0x0424, 0x9514, 9, 64, 1));
    check_eq!(usbhost::first_packet_size(&HUB_DEVICE[..8]), Some(64));
    // Cut short, the wrong kind, a packet size USB does not have.
    for len in 0..18 {
        check!(usbhost::parse_device(&HUB_DEVICE[..len]).is_none());
    }
    for len in 0..8 {
        check!(usbhost::first_packet_size(&HUB_DEVICE[..len]).is_none());
    }
    let mut wrong = HUB_DEVICE;
    wrong[1] = 2;
    check!(usbhost::parse_device(&wrong).is_none());
    check!(usbhost::first_packet_size(&wrong).is_none());
    wrong = HUB_DEVICE;
    wrong[7] = 0;
    check!(usbhost::first_packet_size(&wrong).is_none());
    wrong[7] = 255;
    check!(usbhost::first_packet_size(&wrong).is_none());
    Ok(())
}

fn usb_hub() -> Outcome {
    // 5 ports, usable 100 ms after power on.
    let hub = [9, 0x29, 5, 0x0D, 0x00, 50, 1, 0x02, 0xFF];
    check_eq!(usbhost::parse_hub(&hub), Some((5, 100)));
    for len in 0..7 {
        check!(usbhost::parse_hub(&hub[..len]).is_none());
    }
    // A hub that claims 200 ports gets the 8 we look at.
    check_eq!(usbhost::parse_hub(&[9, 0x29, 200, 0, 0, 0, 0]), Some((8, 0)));
    check!(usbhost::parse_hub(&[9, 0x2A, 5, 0, 0, 0, 0]).is_none());

    // Connected and enabled, low speed, reset finished.
    let s = usbhost::parse_port_status(&[0x03, 0x02, 0x10, 0x00]).ok_or("not read")?;
    check!(s.connected && s.enabled && s.reset_done);
    check_eq!(s.speed, Speed::Low);
    let s = usbhost::parse_port_status(&[0x03, 0x04, 0x00, 0x00]).ok_or("not read")?;
    check!(!s.reset_done);
    check_eq!(s.speed, Speed::High);
    let s = usbhost::parse_port_status(&[0x00, 0x01, 0x00, 0x00]).ok_or("not read")?;
    check!(!s.connected && !s.enabled);
    check_eq!(s.speed, Speed::Full);
    for len in 0..4 {
        check!(usbhost::parse_port_status(&[3, 2, 16, 0][..len]).is_none());
    }
    Ok(())
}

fn usb_configuration() -> Outcome {
    // A boot keyboard: configuration, interface (HID, boot, keyboard),
    // HID descriptor, one interrupt endpoint.
    let keyboard = [
        9, 2, 34, 0, 1, 1, 0, 0xA0, 50, //
        9, 4, 0, 0, 1, 3, 1, 1, 0, //
        9, 0x21, 0x11, 0x01, 0, 1, 0x22, 63, 0, //
        7, 5, 0x81, 3, 8, 0, 10,
    ];
    let config = usb::parse_config(&keyboard);
    check_eq!(config.value, 1);
    check_eq!(config.classes.len(), 1);
    check_eq!(usb::class_name(config.classes[0].0, config.classes[0].1, config.classes[0].2), "keyboard");
    check_eq!(config.interfaces.len(), 1);
    check_eq!(config.interfaces[0].endpoint, 0x81);
    // Cut anywhere, it never reads past the end.
    for len in 0..keyboard.len() {
        let _ = usb::parse_config(&keyboard[..len]);
    }
    check_eq!(usb::parse_config(&keyboard[..8]).classes.len(), 0);
    Ok(())
}

/// Type a row of keyboard reports on a fresh decoder; what comes out.
fn type_reports(layout: Layout, reports: &[[u8; 8]]) -> Vec<u8> {
    let mut decoder = keys::Decoder::new(layout);
    let mut out = Vec::new();
    let mut old = [0u8; 8];
    for new in reports {
        for code in usb::keyboard_changes(&old, new) {
            out.extend(decoder.feed(code));
        }
        old = *new;
    }
    out
}

fn keyboard_typing() -> Outcome {
    let none = [0u8; 8];
    let key = |modifiers: u8, usage: u8| [modifiers, 0, usage, 0, 0, 0, 0, 0];
    // h, e, l, p, Enter (usages 0x0B, 0x08, 0x0F, 0x13, 0x28), each released again.
    let help = [key(0, 0x0B), none, key(0, 0x08), none, key(0, 0x0F), none, key(0, 0x13), none, key(0, 0x28), none];
    check_eq!(type_reports(Layout::Us, &help), b"help\r");
    // Left Shift (bit 1) held: capitals; Backspace (0x2A) is 8.
    check_eq!(type_reports(Layout::Us, &[key(2, 0), key(2, 0x0B), key(2, 0), none, key(0, 0x2A), none]), [b'H', 8]);
    // The key right of Tab: q on a US keyboard, a on a Belgian one.
    check_eq!(type_reports(Layout::Us, &[key(0, 0x14), none]), b"q");
    check_eq!(type_reports(Layout::BelgianPeriod, &[key(0, 0x14), none]), b"a");
    // Belgian: the digit row gives digits with Shift only; é (no ASCII) is dropped.
    check_eq!(type_reports(Layout::BelgianPeriod, &[key(2, 0x1E), none, key(0, 0x1E), none, key(0, 0x1F), none]), b"1&");
    // Right Alt (bit 6) + the key that is 2 on a US keyboard: @ on a Belgian one.
    check_eq!(type_reports(Layout::BelgianPeriod, &[key(0x40, 0x1F), none]), b"@");
    // Two keys down at once, released in the other order: each typed once.
    let two = [key(0, 0x04), [0, 0, 0x04, 0x05, 0, 0, 0, 0], key(0, 0x05), none];
    check_eq!(type_reports(Layout::Us, &two), b"ab");
    // Ctrl (bit 0) + c is 3; "too many keys" (all ones) types nothing.
    check_eq!(type_reports(Layout::Us, &[key(1, 0x06), none]), [3]);
    check_eq!(type_reports(Layout::Us, &[[0, 0, 1, 1, 1, 1, 1, 1], none]), b"");
    Ok(())
}

fn network_endpoints() -> Outcome {
    // The Pi's Ethernet chip: one interface, bulk in 1, bulk out 2 (512
    // bytes each), interrupt in 3.
    let lan = [
        9, 2, 39, 0, 1, 1, 0, 0xE0, 1, //
        9, 4, 0, 0, 3, 0xFF, 0, 0xFF, 0, //
        7, 5, 0x81, 2, 0x00, 0x02, 0, //
        7, 5, 0x02, 2, 0x00, 0x02, 0, //
        7, 5, 0x83, 3, 16, 0, 4,
    ];
    let pairs = ethernet::bulk_pairs(&lan);
    check_eq!(pairs.len(), 1);
    check_eq!((pairs[0].input, pairs[0].input_packet, pairs[0].output, pairs[0].output_packet), (1, 512, 2, 512));
    check_eq!((pairs[0].interface, pairs[0].setting, pairs[0].class), (0, 0, 0xFF));
    // Cut anywhere: never past the end, and no pair before both endpoints are there.
    for len in 0..lan.len() {
        check_eq!(ethernet::bulk_pairs(&lan[..len]).len(), (len >= 32) as usize);
    }
    // A descriptor with length 0 ends the walk instead of looping.
    check_eq!(ethernet::bulk_pairs(&[9, 2, 39, 0, 1, 1, 0, 0xE0, 1, 0, 4, 0, 0]).len(), 0);
    // CDC Ethernet is told by its class triple.
    check!(ethernet::cdc_ethernet(&[(2, 6, 0), (10, 0, 0)]));
    check!(!ethernet::cdc_ethernet(&[(2, 2, 0xFF), (10, 0, 0)]));
    Ok(())
}

fn network_frames() -> Outcome {
    // 60 bytes of frame + 4 check bytes = 64 in the status word.
    let mut data = [0u8; 4 + 64];
    data[..4].copy_from_slice(&(64u32 << 16).to_le_bytes());
    data[4] = 0xAB;
    let frame = ethernet::lan95xx_frame(&data).ok_or("not read")?;
    check_eq!((frame.len(), frame[0]), (60, 0xAB));
    // Cut short at any length: nothing.
    for len in 0..data.len() {
        check!(ethernet::lan95xx_frame(&data[..len]).is_none());
    }
    // Marked damaged; a length too small or too large for a frame.
    let mut bad = data;
    bad[..4].copy_from_slice(&(64u32 << 16 | 1 << 15).to_le_bytes());
    check!(ethernet::lan95xx_frame(&bad).is_none());
    bad[..4].copy_from_slice(&(10u32 << 16).to_le_bytes());
    check!(ethernet::lan95xx_frame(&bad).is_none());
    let mut huge = [0u8; 2048];
    huge[..4].copy_from_slice(&(2000u32 << 16).to_le_bytes());
    check!(ethernet::lan95xx_frame(&huge).is_none());
    // The header for sending: first and last segment and the length, twice.
    check_eq!(ethernet::lan95xx_header(60), [60, 0x30, 0, 0, 60, 0, 0, 0]);
    Ok(())
}

/// A small device tree: /other and /chosen, each with a "bootargs".
fn small_tree(line: &str) -> Vec<u8> {
    fn word(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }
    fn padded(out: &mut Vec<u8>, bytes: &[u8]) {
        out.extend_from_slice(bytes);
        out.push(0);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    let strings = b"model\0bootargs\0";
    let mut body = Vec::new();
    for (node, value) in [("", None), ("other", Some("wrong")), ("chosen", Some(line))] {
        word(&mut body, 1);
        padded(&mut body, node.as_bytes());
        if node.is_empty() {
            word(&mut body, 3);
            word(&mut body, 3);
            word(&mut body, 0);
            padded(&mut body, b"Pi");
        }
        if let Some(value) = value {
            word(&mut body, 4); // a "nothing" token on the way
            word(&mut body, 3);
            word(&mut body, value.len() as u32 + 1);
            word(&mut body, 6);
            padded(&mut body, value.as_bytes());
            word(&mut body, 2);
        }
    }
    word(&mut body, 2);
    word(&mut body, 9);
    let mut tree = Vec::new();
    for value in [0xD00D_FEED, (40 + body.len() + strings.len()) as u32, 40, (40 + body.len()) as u32, 40, 17, 16, 0, strings.len() as u32, body.len() as u32] {
        word(&mut tree, value);
    }
    tree.extend_from_slice(&body);
    tree.extend_from_slice(strings);
    tree
}

fn device_tree() -> Outcome {
    let line = "console=tty1 bee.name=pi  bee.control=on";
    let tree = small_tree(line);
    check_eq!(dtb::total_size(&tree), Some(tree.len()));
    check_eq!(dtb::bootargs(&tree), Some(line));
    check_eq!(dtb::setting(line, "bee.name"), Some("pi"));
    check_eq!(dtb::setting(line, "bee.control"), Some("on"));
    check_eq!(dtb::setting(line, "bee"), None);
    check_eq!(dtb::setting(line, "bee.key"), None);
    // Cut short anywhere: nothing, and no read past the end.
    for len in 0..tree.len() {
        check!(dtb::bootargs(&tree[..len]).is_none());
    }
    // Any one byte of the header or the structure changed: an answer or
    // none, but no crash and no endless walk.
    for at in 0..tree.len() - 15 {
        for value in [0x00, 0x01, 0x7F, 0xFF] {
            let mut bad = tree.clone();
            bad[at] = value;
            let _ = dtb::bootargs(&bad);
        }
    }
    check!(dtb::total_size(&[0xD0, 0x0D, 0xFE, 0xED, 0x7F, 0, 0, 0]).is_none());
    check!(dtb::total_size(b"not a tree at all").is_none());
    Ok(())
}

fn beehive_link() -> Outcome {
    let line = "console=tty1 bee.hive=192.168.1.10:4561 bee.name=pi bee.key=ABCDE-fghij-kmnpq-rstuv bee.control=on";
    let settings = hive::Settings::parse(line).ok_or("not read")?;
    check_eq!((settings.host, settings.port), (beenet::Ipv4::parse("192.168.1.10").ok_or("address")?, 4561));
    check_eq!((settings.name.as_str(), &settings.key, settings.control), ("pi", b"abcdefghijkmnpqrstuv", true));
    // The port and the switch may be left out: 4560, and off.
    let plain = hive::Settings::parse("bee.hive=10.0.0.1 bee.name=pi bee.key=abcdefghijkmnpqrstuv").ok_or("not read")?;
    check_eq!((plain.port, plain.control), (beenet::hive::DEFAULT_PORT, false));
    check!(!hive::Settings::parse("bee.hive=10.0.0.1 bee.name=pi bee.key=abcdefghijkmnpqrstuv bee.control=yes").ok_or("not read")?.control);
    // Anything missing or wrong: no link at all.
    for bad in [
        "",
        "console=tty1",
        "bee.name=pi bee.key=abcdefghijkmnpqrstuv",
        "bee.hive=10.0.0.1 bee.key=abcdefghijkmnpqrstuv",
        "bee.hive=10.0.0.1 bee.name=pi",
        "bee.hive=10.0.0 bee.name=pi bee.key=abcdefghijkmnpqrstuv",
        "bee.hive=10.0.0.1:0 bee.name=pi bee.key=abcdefghijkmnpqrstuv",
        "bee.hive=10.0.0.1:99999 bee.name=pi bee.key=abcdefghijkmnpqrstuv",
        "bee.hive=10.0.0.1 bee.name=Pi! bee.key=abcdefghijkmnpqrstuv",
        "bee.hive=10.0.0.1 bee.name=pi bee.key=abcdefghijkmnpqrstu",
        "bee.hive=10.0.0.1 bee.name=pi bee.key=abcdefghijkmnpqrstu0",
    ] {
        check!(hive::Settings::parse(bad).is_none());
    }
    // Lines out of received bytes: whole ones only, never one that is too long.
    let mut pending = Vec::from(&b"one\r\ntwo\nthr"[..]);
    check_eq!(hive::take_line(&mut pending), Ok(Some(String::from("one"))));
    check_eq!(hive::take_line(&mut pending), Ok(Some(String::from("two"))));
    check_eq!(hive::take_line(&mut pending), Ok(None));
    check_eq!(pending.as_slice(), b"thr");
    let mut long = alloc::vec![b'x'; beenet::hive::MAX_LINE + 1];
    check_eq!(hive::take_line(&mut long), Err(()));
    long.push(b'\n');
    check_eq!(hive::take_line(&mut long), Err(()));
    // Text in pieces, cut between characters.
    let text = "é".repeat(hive::TEXT_PIECE);
    let pieces = hive::pieces(&text);
    check_eq!(pieces.len(), 2);
    check_eq!(pieces.concat(), text);
    check!(hive::pieces("").is_empty());
    Ok(())
}
