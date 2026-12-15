//! USB: finding out what is plugged in. Every device gets an address and
//! is asked what it is; a hub's ports are switched on and looked at in
//! turn. The result is a list (`usb` shows it).
//!
//! Everything a device sends is untrusted: every length is checked, and
//! the number of devices, ports and levels is bounded.

extern crate alloc;

use crate::dwc2::{self, Data, Error, Speed, Target};
use crate::mmio::Global;
use crate::ethernet::{self, Chip};
use crate::{keys, timer, usb};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

const MAX_DEVICES: usize = 16;
const MAX_PORTS: u8 = 8;
/// Hubs behind hubs: the root port's device is level 0.
const MAX_DEPTH: usize = 3;
const MAX_CONFIG: usize = 512;

const PORT_RESET: u16 = 4;
const PORT_POWER: u16 = 8;
const C_PORT_CONNECTION: u16 = 16;
const C_PORT_RESET: u16 = 20;

/// The fields of a device descriptor we use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceDescriptor {
    pub class: u8,
    pub max_packet: u8,
    pub vendor: u16,
    pub product: u16,
    pub configurations: u8,
}

/// Read a device descriptor (18 bytes). None: cut short or not one.
pub fn parse_device(data: &[u8]) -> Option<DeviceDescriptor> {
    if data.len() < 18 || data[0] < 18 || data[1] != 1 {
        return None;
    }
    Some(DeviceDescriptor {
        class: data[4],
        max_packet: data[7],
        vendor: u16::from_le_bytes([data[8], data[9]]),
        product: u16::from_le_bytes([data[10], data[11]]),
        configurations: data[17],
    })
}

/// The size of endpoint 0's packets from the first 8 bytes of a device
/// descriptor; only the sizes USB allows.
pub fn first_packet_size(data: &[u8]) -> Option<u16> {
    if data.len() < 8 || data[1] != 1 {
        return None;
    }
    match data[7] {
        8 | 16 | 32 | 64 => Some(data[7] as u16),
        _ => None,
    }
}

/// A hub descriptor: (ports, milliseconds from power on to usable).
pub fn parse_hub(data: &[u8]) -> Option<(u8, u64)> {
    if data.len() < 7 || data[0] < 7 || data[1] != 0x29 {
        return None;
    }
    Some((data[2].min(MAX_PORTS), data[5] as u64 * 2))
}

/// What a hub says about one port (4 bytes: status and changes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortStatus {
    pub connected: bool,
    pub enabled: bool,
    pub reset_done: bool,
    pub speed: Speed,
}

pub fn parse_port_status(data: &[u8]) -> Option<PortStatus> {
    if data.len() < 4 {
        return None;
    }
    let status = u16::from_le_bytes([data[0], data[1]]);
    let change = u16::from_le_bytes([data[2], data[3]]);
    Some(PortStatus {
        connected: status & 1 != 0,
        enabled: status & 2 != 0,
        reset_done: change & 1 << 4 != 0,
        speed: if status & 1 << 9 != 0 {
            Speed::Low
        } else if status & 1 << 10 != 0 {
            Speed::High
        } else {
            Speed::Full
        },
    })
}

/// One line of the list.
#[derive(Debug, Clone)]
pub struct Entry {
    /// 0: on the root port; 1: on a port of that device; ...
    pub depth: usize,
    pub port: u8,
    pub text: String,
}

pub struct State {
    /// The controller in one line, or why there is no USB.
    pub controller: String,
    pub entries: Vec<Entry>,
    next_address: u8,
    /// Lines about what did not work, with the controller's registers.
    trouble: Vec<String>,
    step: &'static str,
}

pub static STATE: Global<Option<State>> = Global::new(None);

fn setup(kind: u8, request: u8, value: u16, index: u16, length: u16) -> [u8; 8] {
    let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), length.to_le_bytes());
    [kind, request, v[0], v[1], i[0], i[1], l[0], l[1]]
}

fn sleep_ms(ms: u64) {
    timer::delay_us(ms * 1000);
}

/// Names for the chips soldered onto a Pi, which say little themselves.
fn known(vendor: u16, product: u16) -> Option<&'static str> {
    match (vendor, product) {
        (0x0424, 0x9514) | (0x0424, 0x9512) => Some("the Pi's hub (LAN951x)"),
        (0x0424, 0xEC00) => Some("the Pi's Ethernet (LAN951x)"),
        (0x0424, 0x2514) => Some("hub (LAN7515)"),
        (0x0424, 0x7800) => Some("the Pi's Ethernet (LAN7800)"),
        _ => None,
    }
}

/// Start the controller and list everything on it. Takes a second or two.
pub fn scan() {
    let mut state = State { controller: String::new(), entries: Vec::new(), next_address: 1, trouble: Vec::new(), step: "" };
    // On the real board a start right after power on can fail where the
    // next one works (builds 9 and 11): up to three starts.
    for start in 1..=3 {
        match dwc2::start() {
            Err(why) => state.controller = format!("none ({}; {} starts)", why, start),
            Ok(controller) => {
                state.controller = format!(
                    "DWC2 controller {:x}.{:03x}, {} channels",
                    controller.version >> 12,
                    controller.version & 0xFFF,
                    controller.channels
                );
                if start > 1 || controller.port_resets > 1 {
                    state.controller += &format!(" (start {}, port reset {})", start, controller.port_resets);
                }
                if let Some(speed) = controller.root {
                    device(&mut state, 0, 1, speed, None);
                    // What is on the root port must answer; if not, the
                    // controller is started again from the beginning.
                    if start < 3 && !state.trouble.is_empty() && state.entries.len() == 1 {
                        state.entries.clear();
                        state.trouble.clear();
                        state.next_address = 1;
                        continue;
                    }
                }
                break;
            }
        }
    }
    *STATE.get() = Some(state);
}

/// Give the device that answers at address 0 an address, ask what it is,
/// add its line, and look behind it if it is a hub. `split`: for a full or
/// low speed device behind a high-speed hub, that hub's address and port.
fn device(state: &mut State, depth: usize, port: u8, speed: Speed, split: Option<(u8, u8)>) {
    let entry = Entry { depth, port, text: String::new() };
    if state.entries.len() >= MAX_DEVICES || state.next_address > 127 {
        return;
    }
    let at = state.entries.len();
    state.entries.push(entry);
    let result = identify(state, depth, speed, split);
    let text = match result {
        Ok(text) => text,
        Err(error) => {
            if state.trouble.len() < 12 {
                let f = dwc2::last_failure();
                state.trouble.push(format!(
                    "port {} failed at \"{}\": int {:08x} chr {:08x} siz {:08x}",
                    port, state.step, f[0], f[1], f[2]
                ));
            }
            format!("a {} device that does not answer properly ({})", speed.name(), error.name())
        }
    };
    state.entries[at].text = text;
}

fn identify(state: &mut State, depth: usize, speed: Speed, split: Option<(u8, u8)>) -> Result<String, Error> {
    let low_speed = speed == Speed::Low;
    // The first 8 bytes tell how large endpoint 0's packets are.
    let mut target = Target { address: 0, low_speed, max_packet: 8, split };
    let mut head = [0u8; 8];
    state.step = "first 8 bytes";
    let got = dwc2::control(target, setup(0x80, 6, 0x0100, 0, 8), Data::In(&mut head))?;
    target.max_packet = first_packet_size(&head[..got]).ok_or(Error::Transaction)?;

    state.step = "set address";
    let address = state.next_address;
    state.next_address += 1;
    dwc2::control(target, setup(0x00, 5, address as u16, 0, 0), Data::None)?;
    sleep_ms(10);
    target.address = address;

    let mut raw = [0u8; 18];
    state.step = "device descriptor";
    let got = dwc2::control(target, setup(0x80, 6, 0x0100, 0, 18), Data::In(&mut raw))?;
    let descriptor = parse_device(&raw[..got]).ok_or(Error::Transaction)?;

    // The configuration: first its header for the whole length. A device
    // may offer several (QEMU's network adapter: one we cannot use, then
    // CDC Ethernet): the first, unless a later one has a network card for us.
    let mut config = [0u8; MAX_CONFIG];
    let mut len = 0;
    state.step = "configuration";
    for index in 0..descriptor.configurations.clamp(1, 4) as u16 {
        let mut next = [0u8; MAX_CONFIG];
        let got = dwc2::control(target, setup(0x80, 6, 0x0200 | index, 0, 9), Data::In(&mut next[..9]))?;
        if got < 9 {
            return Err(Error::Transaction);
        }
        let total = (u16::from_le_bytes([next[2], next[3]]) as usize).clamp(9, MAX_CONFIG);
        let got = dwc2::control(target, setup(0x80, 6, 0x0200 | index, 0, total as u16), Data::In(&mut next[..total]))?;
        let wanted = ethernet::cdc_ethernet(&usb::parse_config(&next[..got.min(total)]).classes);
        if index == 0 || wanted {
            (config, len) = (next, got.min(total));
        }
        if wanted {
            break;
        }
    }
    let parsed = usb::parse_config(&config[..len]);
    dwc2::control(target, setup(0x00, 9, parsed.value as u16, 0, 0), Data::None)?;

    let is_hub = descriptor.class == usb::CLASS_HUB || parsed.classes.iter().any(|c| c.0 == usb::CLASS_HUB);
    let what = match known(descriptor.vendor, descriptor.product) {
        Some(name) => String::from(name),
        None => {
            let mut names: Vec<&str> = Vec::new();
            for &(class, subclass, protocol) in parsed.classes.iter() {
                let name = usb::class_name(class, subclass, protocol);
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            if names.is_empty() { String::from("device") } else { names.join(" + ") }
        }
    };
    let mut text = format!("{:04x}:{:04x} {}, {}", descriptor.vendor, descriptor.product, what, speed.name());
    if let Some(interface) = parsed.interfaces.iter().find(|i| i.kind == usb::Kind::Keyboard) {
        state.step = "keyboard set-up";
        // The simple "boot" reports (8 bytes), and only when a key changes.
        dwc2::control(target, setup(0x21, 0x0B, 0, interface.number as u16, 0), Data::None)?;
        let _ = dwc2::control(target, setup(0x21, 0x0A, 0, interface.number as u16, 0), Data::None);
        let endpoint = Target { max_packet: interface.max_packet.clamp(8, 64), ..target };
        if keys::attach(endpoint, interface.endpoint & 0xF) {
            text += ": in use";
        }
    }
    // A network card: the Pi's own chip, or the standard class.
    let pairs = ethernet::bulk_pairs(&config[..len]);
    let chip = match (descriptor.vendor, descriptor.product) {
        (0x0424, 0xEC00) | (0x0424, 0x9500) | (0x0424, 0x9E00) => Some(Chip::Lan95xx),
        _ if ethernet::cdc_ethernet(&parsed.classes) => Some(Chip::CdcEthernet),
        _ => None,
    };
    if let (Some(chip), Some(pair)) = (chip, pairs.first()) {
        state.step = "network card set-up";
        let communication = parsed.classes.iter().position(|c| c.0 == 2).unwrap_or(0) as u8;
        if chip == Chip::CdcEthernet && known(descriptor.vendor, descriptor.product).is_none() {
            text = format!("{:04x}:{:04x} network adapter, {}", descriptor.vendor, descriptor.product, speed.name());
        }
        text += ethernet::attach(chip, target, *pair, communication)?;
    }
    if is_hub {
        match hub(state, depth, target, speed) {
            Ok(ports) => text += &format!(", {} ports", ports),
            Err(error) => text += &format!(" (its ports cannot be read: {})", error.name()),
        }
    }
    Ok(text)
}

/// Switch a hub's ports on, reset what is connected and identify it.
/// Returns the number of ports.
fn hub(state: &mut State, depth: usize, target: Target, speed: Speed) -> Result<u8, Error> {
    let mut raw = [0u8; 16];
    let got = dwc2::control(target, setup(0xA0, 6, 0x2900, 0, 16), Data::In(&mut raw))?;
    let (ports, power_ms) = parse_hub(&raw[..got]).ok_or(Error::Transaction)?;
    for port in 1..=ports {
        dwc2::control(target, setup(0x23, 3, PORT_POWER, port as u16, 0), Data::None)?;
    }
    sleep_ms(power_ms.clamp(100, 500));
    if depth >= MAX_DEPTH {
        return Ok(ports);
    }
    for port in 1..=ports {
        let Ok(status) = port_status(target, port) else { continue };
        if !status.connected {
            continue;
        }
        // Reset the port: afterwards the device answers at address 0.
        if dwc2::control(target, setup(0x23, 3, PORT_RESET, port as u16, 0), Data::None).is_err() {
            continue;
        }
        let mut after = None;
        for _ in 0..50 {
            sleep_ms(10);
            match port_status(target, port) {
                Ok(status) if status.reset_done => {
                    after = Some(status);
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let _ = dwc2::control(target, setup(0x23, 1, C_PORT_RESET, port as u16, 0), Data::None);
        let _ = dwc2::control(target, setup(0x23, 1, C_PORT_CONNECTION, port as u16, 0), Data::None);
        sleep_ms(20); // time to recover after the reset
        match after {
            Some(status) if status.enabled => {
                // Slower than a high-speed hub: through that hub's translator.
                // Behind a slower hub: through the translator that hub uses.
                let split = match (status.speed, speed) {
                    (Speed::High, _) => None,
                    (_, Speed::High) => Some((target.address, port)),
                    _ => target.split,
                };
                device(state, depth + 1, port, status.speed, split);
            }
            _ => state.entries.push(Entry {
                depth: depth + 1,
                port,
                text: String::from("a device that did not come out of its reset"),
            }),
        }
    }
    Ok(ports)
}

fn port_status(target: Target, port: u8) -> Result<PortStatus, Error> {
    let mut raw = [0u8; 4];
    let got = dwc2::control(target, setup(0xA3, 0, 0, port as u16, 4), Data::In(&mut raw))?;
    parse_port_status(&raw[..got]).ok_or(Error::Transaction)
}

/// The list, as `usb` and the start-up screen show it.
pub fn describe() -> String {
    let Some(state) = STATE.get().as_ref() else {
        return String::from("usb:    not started");
    };
    let mut text = format!("usb:    {}", state.controller);
    for entry in state.entries.iter() {
        text += &format!("\n{:width$}port {}: {}", "", entry.port, entry.text, width = 2 + entry.depth * 2);
    }
    if state.entries.is_empty() && state.trouble.is_empty() && !state.controller.starts_with("none") {
        text += "\n  nothing plugged in";
    }
    for line in state.trouble.iter() {
        text += "\n ";
        text += line;
    }
    if let Some(line) = keys::describe() {
        text += "\n  ";
        text += &line;
    }
    text
}
