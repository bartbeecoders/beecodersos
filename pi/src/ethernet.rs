//! The network card, on USB. Two kinds:
//!
//! - the Pi's own (LAN9512/LAN9514, "smsc95xx"): registers are read and
//!   written with vendor requests, every frame travels with a small header;
//! - a "CDC Ethernet" adapter (the standard class; QEMU's `usb-net` is
//!   one, which is how the tests reach this code): plain frames.
//!
//! Frames go out and come in through two bulk endpoints. Received bytes
//! are untrusted: every length is checked.

extern crate alloc;

use crate::dwc2::{self, Data, Error, Target};
use crate::mailbox;
use crate::mmio::Global;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const MAX_FRAME: usize = 1514;

// LAN95xx registers.
const TX_CFG: u16 = 0x10;
const LED_GPIO_CFG: u16 = 0x24;
const MAC_CR: u16 = 0x100;
const ADDRH: u16 = 0x104;
const ADDRL: u16 = 0x108;
const MII_ADDR: u16 = 0x114;
const MII_DATA: u16 = 0x118;
const TX_CFG_ON: u32 = 1 << 2;
const MAC_CR_RX: u32 = 1 << 2;
const MAC_CR_TX: u32 = 1 << 3;
const MAC_CR_FULL_DUPLEX: u32 = 1 << 20;
const MAC_CR_NO_OWN: u32 = 1 << 23; // do not receive what we send (half duplex)
const LEDS: u32 = 1 << 24 | 1 << 20 | 1 << 16; // speed, link, duplex
const PHY: u32 = 1;
const PHY_CONTROL: u32 = 0;
const PHY_STATUS: u32 = 1;
const PHY_ADVERTISE: u32 = 4;
const PHY_PARTNER: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    Lan95xx,
    CdcEthernet,
}

/// One interface setting with two bulk endpoints, from a configuration
/// descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulkPair {
    pub interface: u8,
    pub setting: u8,
    pub class: u8,
    /// Endpoint numbers (without the direction bit) and packet sizes.
    pub input: u8,
    pub input_packet: u16,
    pub output: u8,
    pub output_packet: u16,
}

/// Find the interface settings that have a bulk endpoint each way. A
/// descriptor cut short or with a senseless length ends the walk.
pub fn bulk_pairs(config: &[u8]) -> Vec<BulkPair> {
    let mut pairs = Vec::new();
    let mut current: Option<BulkPair> = None;
    let mut at = 0;
    while at + 2 <= config.len() && pairs.len() < 8 {
        let (len, kind) = (config[at] as usize, config[at + 1]);
        if len < 2 || at + len > config.len() {
            break;
        }
        let d = &config[at..at + len];
        if kind == 4 && len >= 9 {
            current = Some(BulkPair { interface: d[2], setting: d[3], class: d[5], input: 0, input_packet: 0, output: 0, output_packet: 0 });
        } else if kind == 5 && len >= 7 && d[3] & 3 == 2 {
            if let Some(pair) = current.as_mut() {
                let packet = u16::from_le_bytes([d[4], d[5]]) & 0x7FF;
                if d[2] & 0x80 != 0 {
                    (pair.input, pair.input_packet) = (d[2] & 0xF, packet);
                } else {
                    (pair.output, pair.output_packet) = (d[2] & 0xF, packet);
                }
                if pair.input != 0 && pair.output != 0 && pair.input_packet >= 8 && pair.output_packet >= 8 {
                    pairs.push(*pair);
                    current = None;
                }
            }
        }
        at += len;
    }
    pairs
}

/// Does this configuration have a CDC Ethernet function (communication
/// class, "Ethernet networking" model)? Its interface number.
pub fn cdc_ethernet(classes: &[(u8, u8, u8)]) -> bool {
    classes.iter().any(|c| c.0 == 2 && c.1 == 6)
}

/// A frame as the LAN95xx receives it: 4 bytes of status (length in bits
/// 16-29 with the 4 check bytes at the end, bit 15: damaged), then the
/// frame. None: cut short, damaged, or no sensible length.
pub fn lan95xx_frame(data: &[u8]) -> Option<&[u8]> {
    if data.len() < 4 {
        return None;
    }
    let status = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let len = ((status >> 16) & 0x3FFF) as usize;
    if status & 1 << 15 != 0 || len < 14 + 4 || len - 4 > MAX_FRAME || 4 + len > data.len() {
        return None;
    }
    Some(&data[4..len])
}

/// The 8 bytes the LAN95xx wants before a frame it sends.
pub fn lan95xx_header(len: usize) -> [u8; 8] {
    let a = (1u32 << 13 | 1 << 12 | len as u32).to_le_bytes(); // first and last segment
    let b = (len as u32).to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

pub struct Card {
    pub chip: Chip,
    pub mac: [u8; 6],
    control: Target,
    input: Target,
    output: Target,
    input_endpoint: u8,
    output_endpoint: u8,
    input_toggle: u32,
    output_toggle: u32,
    pub received: u64,
    pub sent: u64,
    pub dropped: u64,
    pub errors: u64,
    full_duplex: bool,
}

static CARD: Global<Option<Card>> = Global::new(None);

/// The board's own hardware address, from the firmware (the LAN95xx on a
/// Pi has no memory of its own for it).
fn board_mac() -> [u8; 6] {
    match mailbox::ask::<2>(mailbox::GET_MAC_ADDRESS, &[]) {
        Some([low, high]) if low != 0 => {
            let (l, h) = (low.to_le_bytes(), high.to_le_bytes());
            [l[0], l[1], l[2], l[3], h[0], h[1]]
        }
        _ => [0x02, 0xBE, 0xEC, 0x0D, 0xE5, 0x01], // a private address
    }
}

fn request(kind: u8, request: u8, value: u16, index: u16, length: u16) -> [u8; 8] {
    let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), length.to_le_bytes());
    [kind, request, v[0], v[1], i[0], i[1], l[0], l[1]]
}

impl Card {
    fn write_register(&self, register: u16, value: u32) -> Result<(), Error> {
        dwc2::control(self.control, request(0x40, 0xA0, 0, register, 4), Data::Out(&value.to_le_bytes())).map(|_| ())
    }

    fn read_register(&self, register: u16) -> Result<u32, Error> {
        let mut raw = [0u8; 4];
        let got = dwc2::control(self.control, request(0xC0, 0xA1, 0, register, 4), Data::In(&mut raw))?;
        if got < 4 { Err(Error::Transaction) } else { Ok(u32::from_le_bytes(raw)) }
    }

    fn phy_wait(&self) -> Result<(), Error> {
        for _ in 0..100 {
            if self.read_register(MII_ADDR)? & 1 == 0 {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    fn phy_read(&self, register: u32) -> Result<u32, Error> {
        self.phy_wait()?;
        self.write_register(MII_ADDR, PHY << 11 | register << 6 | 1)?;
        self.phy_wait()?;
        Ok(self.read_register(MII_DATA)? & 0xFFFF)
    }

    fn phy_write(&self, register: u32, value: u32) -> Result<(), Error> {
        self.phy_wait()?;
        self.write_register(MII_DATA, value)?;
        self.write_register(MII_ADDR, PHY << 11 | register << 6 | 2 | 1)?;
        self.phy_wait()
    }

    fn start_lan95xx(&mut self) -> Result<(), Error> {
        let m = self.mac;
        self.write_register(ADDRL, u32::from_le_bytes([m[0], m[1], m[2], m[3]]))?;
        self.write_register(ADDRH, u32::from_le_bytes([m[4], m[5], 0, 0]))?;
        self.write_register(LED_GPIO_CFG, LEDS)?;
        self.write_register(MAC_CR, MAC_CR_NO_OWN | MAC_CR_TX | MAC_CR_RX)?;
        self.write_register(TX_CFG, TX_CFG_ON)?;
        // Offer every speed and let the two ends agree.
        self.phy_write(PHY_ADVERTISE, 0x05E1)?;
        self.phy_write(PHY_CONTROL, 0x1200)
    }

    /// Is a cable in, with something at the other end? (CDC: assumed.)
    pub fn link(&mut self) -> bool {
        if self.chip != Chip::Lan95xx {
            return true;
        }
        // The link bit remembers a drop until it is read: read twice.
        let _ = self.phy_read(PHY_STATUS);
        let up = matches!(self.phy_read(PHY_STATUS), Ok(status) if status & 1 << 2 != 0);
        if up {
            // The chip must use the duplex the two ends agreed on.
            let common = self.phy_read(PHY_ADVERTISE).unwrap_or(0) & self.phy_read(PHY_PARTNER).unwrap_or(0);
            let full = common & (1 << 8 | 1 << 6) != 0;
            if full != self.full_duplex {
                let mode = if full { MAC_CR_FULL_DUPLEX } else { MAC_CR_NO_OWN };
                if self.write_register(MAC_CR, mode | MAC_CR_TX | MAC_CR_RX).is_ok() {
                    self.full_duplex = full;
                }
            }
        }
        up
    }

    pub fn send(&mut self, frame: &[u8]) {
        if frame.len() > MAX_FRAME {
            self.dropped += 1;
            return;
        }
        let mut packet = Vec::with_capacity(frame.len() + 8);
        if self.chip == Chip::Lan95xx {
            packet.extend_from_slice(&lan95xx_header(frame.len()));
        }
        packet.extend_from_slice(frame);
        // A transfer ends with a packet that is not full. One that fills
        // its packets exactly needs an ending: an empty packet (CDC), or
        // one more byte (the LAN95xx knows the frame's length from its
        // header and ignores the rest).
        let exact = packet.len() % (self.output.max_packet.max(8) as usize) == 0;
        if exact && self.chip == Chip::Lan95xx {
            packet.push(0);
        }
        let mut result = dwc2::bulk_out(self.output, self.output_endpoint, &mut self.output_toggle, &packet);
        if exact && self.chip == Chip::CdcEthernet && result.is_ok() {
            result = dwc2::bulk_out(self.output, self.output_endpoint, &mut self.output_toggle, &[]);
        }
        match result {
            Ok(_) => self.sent += 1,
            Err(_) => self.errors += 1,
        }
    }

    /// A received frame, if one waits.
    pub fn receive(&mut self) -> Option<Vec<u8>> {
        let mut raw = [0u8; dwc2::MAX_DATA];
        let got = match dwc2::bulk_listen(self.input, self.input_endpoint, &mut self.input_toggle, &mut raw) {
            Ok(got) => got,
            Err(Error::Nothing) => return None,
            Err(_) => {
                self.errors += 1;
                return None;
            }
        };
        let frame = match self.chip {
            Chip::Lan95xx => lan95xx_frame(&raw[..got]),
            Chip::CdcEthernet => (14..=MAX_FRAME).contains(&got).then(|| &raw[..got]),
        };
        match frame {
            Some(frame) => {
                self.received += 1;
                Some(frame.to_vec())
            }
            None => {
                self.dropped += got.min(1) as u64;
                None
            }
        }
    }
}

/// A network card was found (its configuration is selected). `control`:
/// its endpoint 0. Returns what to add to its line in the list.
pub fn attach(chip: Chip, control: Target, pair: BulkPair, communication_interface: u8) -> Result<&'static str, Error> {
    if CARD.get().is_some() {
        return Ok("");
    }
    let mut card = Card {
        chip,
        mac: board_mac(),
        control,
        input: Target { max_packet: pair.input_packet, ..control },
        output: Target { max_packet: pair.output_packet, ..control },
        input_endpoint: pair.input,
        output_endpoint: pair.output,
        input_toggle: 0,
        output_toggle: 0,
        received: 0,
        sent: 0,
        dropped: 0,
        errors: 0,
        full_duplex: false,
    };
    match chip {
        Chip::Lan95xx => card.start_lan95xx()?,
        Chip::CdcEthernet => {
            // The setting with the endpoints, and which frames we want:
            // ours and broadcasts.
            dwc2::control(control, request(0x01, 11, pair.setting as u16, pair.interface as u16, 0), Data::None)?;
            let _ = dwc2::control(control, request(0x21, 0x43, 0x000C, communication_interface as u16, 0), Data::None);
        }
    }
    *CARD.get() = Some(card);
    Ok(": in use")
}

pub fn card() -> Option<&'static mut Card> {
    CARD.get().as_mut()
}

/// One line for `net`: the card and its counters.
pub fn describe() -> String {
    match CARD.get().as_ref() {
        None => String::from("card:    none"),
        Some(card) => format!(
            "card:    {}\nframes:  {} received, {} sent, {} dropped, {} errors",
            match card.chip {
                Chip::Lan95xx => "the Pi's Ethernet (LAN951x)",
                Chip::CdcEthernet => "USB Ethernet adapter (CDC)",
            },
            card.received, card.sent, card.dropped, card.errors
        ),
    }
}
