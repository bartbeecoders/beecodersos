//! USB disks and sticks (the USB Mass Storage Class, "bulk-only" transport):
//! what such a device says about itself, and the messages that carry SCSI
//! commands to it.
//!
//! One command is three steps on two bulk endpoints: a 31-byte "command
//! block wrapper" (CBW) out, the data in or out (if the command has any),
//! and a 13-byte "command status wrapper" (CSW) in.
//!
//! Everything comes from a device: every length is checked.

use alloc::string::String;

const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;
/// "SuperSpeed endpoint companion": follows an endpoint of a USB 3 device.
const COMPANION: u8 = 0x30;
const CLASS_STORAGE: u8 = 8;
const SUBCLASS_SCSI: u8 = 6;
const PROTOCOL_BULK_ONLY: u8 = 0x50;

pub const CBW_LEN: usize = 31;
pub const CSW_LEN: usize = 13;

/// The interface of a device that is a disk: its two bulk endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interface {
    pub number: u8,
    /// The alternate setting that has them (0 nearly always).
    pub setting: u8,
    /// Endpoint addresses (`ep_in` has bit 7 set), their largest packets,
    /// and how many more packets fit in one burst (USB 3 only).
    pub ep_in: u8,
    pub ep_out: u8,
    pub packet_in: u16,
    pub packet_out: u16,
    pub burst_in: u8,
    pub burst_out: u8,
}

/// Find the disk interface in a configuration descriptor: SCSI commands
/// over the bulk-only transport, with a bulk endpoint each way. Anything
/// cut short ends the walk.
pub fn find(config: &[u8]) -> Option<Interface> {
    if config.len() < 9 || config[0] < 9 || config[1] != 2 {
        return None;
    }
    let mut at = config[0] as usize;
    let mut current: Option<Interface> = None;
    // The endpoint a companion descriptor belongs to: 1 in, 2 out.
    let mut last = 0;
    while at + 2 <= config.len() {
        let (len, kind) = (config[at] as usize, config[at + 1]);
        if len < 2 || at + len > config.len() {
            break;
        }
        let d = &config[at..at + len];
        match kind {
            INTERFACE if len >= 9 => {
                if current.is_some_and(|i| i.ep_in != 0 && i.ep_out != 0) {
                    return current;
                }
                last = 0;
                current = ((d[5], d[6], d[7]) == (CLASS_STORAGE, SUBCLASS_SCSI, PROTOCOL_BULK_ONLY)).then_some(Interface {
                    number: d[2],
                    setting: d[3],
                    ep_in: 0,
                    ep_out: 0,
                    packet_in: 0,
                    packet_out: 0,
                    burst_in: 0,
                    burst_out: 0,
                });
            }
            ENDPOINT if len >= 7 => {
                last = 0;
                let packet = u16::from_le_bytes([d[4], d[5]]) & 0x7FF;
                let bulk = d[3] & 3 == 2 && d[2] & 0x0F != 0 && (8..=1024).contains(&packet);
                if let (Some(i), true) = (current.as_mut(), bulk) {
                    if d[2] & 0x80 != 0 && i.ep_in == 0 {
                        (i.ep_in, i.packet_in, last) = (d[2], packet, 1);
                    } else if d[2] & 0x80 == 0 && i.ep_out == 0 {
                        (i.ep_out, i.packet_out, last) = (d[2], packet, 2);
                    }
                }
            }
            COMPANION if len >= 3 => {
                if let Some(i) = current.as_mut() {
                    match last {
                        1 => i.burst_in = d[2].min(15),
                        2 => i.burst_out = d[2].min(15),
                        _ => {}
                    }
                }
                last = 0;
            }
            _ => {}
        }
        at += len;
    }
    current.filter(|i| i.ep_in != 0 && i.ep_out != 0)
}

/// A SCSI command: its bytes, and the data that goes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command {
    pub bytes: [u8; 16],
    pub len: u8,
    pub data_len: u32,
    /// The data comes from the device (false: it goes there, or there is none).
    pub data_in: bool,
}

fn command(bytes: &[u8], data_len: u32, data_in: bool) -> Command {
    let mut all = [0u8; 16];
    all[..bytes.len()].copy_from_slice(bytes);
    Command { bytes: all, len: bytes.len() as u8, data_len, data_in }
}

pub const INQUIRY_LEN: u32 = 36;
pub const SENSE_LEN: u32 = 18;
pub const CAPACITY_LEN: u32 = 8;

/// "What are you?"
pub fn inquiry() -> Command {
    command(&[0x12, 0, 0, 0, INQUIRY_LEN as u8, 0], INQUIRY_LEN, true)
}

/// "Are you ready?"
pub fn test_unit_ready() -> Command {
    command(&[0x00, 0, 0, 0, 0, 0], 0, false)
}

/// "Why did the last command fail?"
pub fn request_sense() -> Command {
    command(&[0x03, 0, 0, 0, SENSE_LEN as u8, 0], SENSE_LEN, true)
}

/// "How large are you?"
pub fn read_capacity() -> Command {
    command(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], CAPACITY_LEN, true)
}

fn transfer(code: u8, block: u32, blocks: u16, block_size: u32, data_in: bool) -> Command {
    let (b, n) = (block.to_be_bytes(), blocks.to_be_bytes());
    command(&[code, 0, b[0], b[1], b[2], b[3], 0, n[0], n[1], 0], blocks as u32 * block_size, data_in)
}

/// Read `blocks` blocks of `block_size` bytes from `block` on.
pub fn read10(block: u32, blocks: u16, block_size: u32) -> Command {
    transfer(0x28, block, blocks, block_size, true)
}

/// Write `blocks` blocks of `block_size` bytes from `block` on.
pub fn write10(block: u32, blocks: u16, block_size: u32) -> Command {
    transfer(0x2A, block, blocks, block_size, false)
}

/// "Bring what you still hold in memory to the disk."
pub fn synchronize_cache() -> Command {
    command(&[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, false)
}

/// The 31 bytes that carry a command to the device. `tag` comes back in the status.
pub fn cbw(tag: u32, command: &Command) -> [u8; CBW_LEN] {
    let mut b = [0u8; CBW_LEN];
    b[0..4].copy_from_slice(b"USBC");
    b[4..8].copy_from_slice(&tag.to_le_bytes());
    b[8..12].copy_from_slice(&command.data_len.to_le_bytes());
    b[12] = if command.data_in { 0x80 } else { 0 };
    b[14] = command.len.min(16);
    b[15..31].copy_from_slice(&command.bytes);
    b
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Passed,
    /// The command failed: `request_sense` tells why.
    Failed,
    /// The device lost track: it must be reset.
    PhaseError,
}

/// Read the 13 status bytes that end a command: how it went, and how many
/// bytes of the data were not transferred. `None`: not a status for `tag`.
pub fn csw(data: &[u8], tag: u32) -> Option<(Status, u32)> {
    if data.len() < CSW_LEN || &data[0..4] != b"USBS" || data[4..8] != tag.to_le_bytes() {
        return None;
    }
    let residue = u32::from_le_bytes([data[8], data[9], data[10], data[11]]);
    let status = match data[12] {
        0 => Status::Passed,
        1 => Status::Failed,
        2 => Status::PhaseError,
        _ => return None,
    };
    Some((status, residue))
}

/// The answer to `read_capacity`: (number of blocks, bytes per block).
/// A disk with more than 2^32 blocks answers with the largest number.
pub fn capacity(data: &[u8]) -> Option<(u64, u32)> {
    if data.len() < CAPACITY_LEN as usize {
        return None;
    }
    let last = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    let size = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    Some(((last as u64 + 1).min(u32::MAX as u64), size))
}

/// The answer to `inquiry`: (device type, 0 is a disk; the maker's and the
/// product's name in one line, printable ASCII only).
pub fn inquiry_name(data: &[u8]) -> Option<(u8, String)> {
    if data.len() < INQUIRY_LEN as usize {
        return None;
    }
    let tidy = |bytes: &[u8]| {
        let text: String = bytes.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { ' ' }).collect();
        String::from(text.trim())
    };
    let (maker, product) = (tidy(&data[8..16]), tidy(&data[16..32]));
    let name = match (maker.is_empty(), product.is_empty()) {
        (false, false) => alloc::format!("{maker} {product}"),
        (true, false) => product,
        (false, true) => maker,
        (true, true) => String::from("USB disk"),
    };
    Some((data[0] & 0x1F, name))
}

/// The answer to `request_sense`: (sense key, code, qualifier).
/// Key 2 with code 0x3A: no card or disc in the drive. Key 6: something
/// changed (just plugged in), ask again.
pub fn sense(data: &[u8]) -> Option<(u8, u8, u8)> {
    if data.len() < 14 || data[0] & 0x7E != 0x70 {
        return None;
    }
    Some((data[2] & 0x0F, data[12], data[13]))
}

/// A USB string descriptor (UTF-16) as text: letters, digits and a few
/// signs only, at most `most` characters. For a serial number.
pub fn string(data: &[u8], most: usize) -> String {
    if data.len() < 2 || data[1] != 3 {
        return String::new();
    }
    let end = (data[0] as usize).min(data.len());
    data[2.min(end)..end]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .filter_map(|c| char::from_u32(c as u32))
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(most)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// A configuration with one interface: (class, subclass, protocol), then endpoints.
    fn config(interfaces: &[((u8, u8, u8), &[(u8, u8, u16, Option<u8>)])]) -> Vec<u8> {
        let mut out = alloc::vec![9, 2, 0, 0, interfaces.len() as u8, 1, 0, 0x80, 50];
        for (n, ((class, sub, proto), endpoints)) in interfaces.iter().enumerate() {
            out.extend_from_slice(&[9, 4, n as u8, 0, endpoints.len() as u8, *class, *sub, *proto, 0]);
            for (address, kind, packet, burst) in endpoints.iter() {
                out.extend_from_slice(&[7, 5, *address, *kind, *packet as u8, (*packet >> 8) as u8, 0]);
                if let Some(burst) = burst {
                    out.extend_from_slice(&[6, 0x30, *burst, 0, 0, 0]);
                }
            }
        }
        let total = out.len() as u16;
        out[2..4].copy_from_slice(&total.to_le_bytes());
        out
    }

    #[test]
    fn finds_the_bulk_endpoints_of_a_disk() {
        let stick = config(&[((8, 6, 0x50), &[(0x81, 2, 512, None), (0x02, 2, 512, None)])]);
        let found = find(&stick).unwrap();
        assert_eq!((found.number, found.setting), (0, 0));
        assert_eq!((found.ep_in, found.ep_out, found.packet_in, found.packet_out), (0x81, 0x02, 512, 512));
        assert_eq!((found.burst_in, found.burst_out), (0, 0));
        // A USB 3 disk: 1024-byte packets and bursts; out before in.
        let ssd = config(&[((8, 6, 0x50), &[(0x02, 2, 1024, Some(15)), (0x81, 2, 1024, Some(40))])]);
        let found = find(&ssd).unwrap();
        assert_eq!((found.ep_in, found.ep_out, found.packet_in), (0x81, 0x02, 1024));
        assert_eq!((found.burst_in, found.burst_out), (15, 15)); // a burst is never more than 16 packets
        // Behind a keyboard interface, and with an interrupt endpoint of its own.
        let combo = config(&[((3, 1, 1), &[(0x83, 3, 8, None)]), ((8, 6, 0x50), &[(0x84, 3, 8, None), (0x01, 2, 64, None), (0x82, 2, 64, None)])]);
        let found = find(&combo).unwrap();
        assert_eq!((found.number, found.ep_in, found.ep_out, found.packet_out), (1, 0x82, 0x01, 64));
    }

    #[test]
    fn other_devices_and_damaged_descriptions_are_no_disk() {
        assert_eq!(find(&config(&[((3, 1, 1), &[(0x81, 3, 8, None)])])), None); // a keyboard
        assert_eq!(find(&config(&[((8, 6, 0x62), &[(0x81, 2, 512, None), (0x02, 2, 512, None)])])), None); // UAS only
        assert_eq!(find(&config(&[((8, 6, 0x50), &[(0x81, 2, 512, None)])])), None); // one endpoint
        assert_eq!(find(&config(&[((8, 6, 0x50), &[(0x81, 2, 0, None), (0x02, 2, 512, None)])])), None); // empty packets
        assert_eq!(find(&config(&[((8, 6, 0x50), &[(0x80, 2, 512, None), (0x02, 2, 512, None)])])), None); // endpoint 0
        let stick = config(&[((8, 6, 0x50), &[(0x81, 2, 512, None), (0x02, 2, 512, None)])]);
        // Cut short anywhere: never a panic, and no disk until both endpoints are whole.
        for len in 0..stick.len() {
            assert_eq!(find(&stick[..len]), None, "cut at {len}");
        }
        let mut bad = stick.clone();
        bad[9] = 0; // a descriptor of length 0 would never end
        assert_eq!(find(&bad), None);
        let mut bad = stick.clone();
        bad[9] = 200; // longer than what is there
        assert_eq!(find(&bad), None);
    }

    #[test]
    fn a_command_wrapper_is_31_bytes() {
        let read = read10(0x0102_0304, 8, 512);
        let b = cbw(0xAABB_CCDD, &read);
        assert_eq!(&b[0..4], b"USBC");
        assert_eq!(&b[4..8], &[0xDD, 0xCC, 0xBB, 0xAA]);
        assert_eq!(&b[8..12], &4096u32.to_le_bytes());
        assert_eq!((b[12], b[13], b[14]), (0x80, 0, 10));
        assert_eq!(&b[15..25], &[0x28, 0, 1, 2, 3, 4, 0, 0, 8, 0]);
        assert!(b[25..].iter().all(|x| *x == 0));
        let write = write10(7, 128, 512);
        let b = cbw(1, &write);
        assert_eq!((b[12], b[15], &b[8..12]), (0, 0x2A, &65536u32.to_le_bytes()[..]));
        assert_eq!(&b[22..24], &[0, 128]);
        let b = cbw(2, &test_unit_ready());
        assert_eq!((&b[8..12], b[12], b[14]), (&[0u8; 4][..], 0, 6));
        assert_eq!(cbw(3, &inquiry())[15..21], [0x12, 0, 0, 0, 36, 0]);
        assert_eq!(cbw(3, &request_sense())[15..21], [0x03, 0, 0, 0, 18, 0]);
        assert_eq!((read_capacity().data_len, read_capacity().data_in), (8, true));
        assert_eq!((synchronize_cache().bytes[0], synchronize_cache().data_len), (0x35, 0));
    }

    #[test]
    fn a_status_wrapper_is_checked() {
        let mut s = [0u8; 13];
        s[0..4].copy_from_slice(b"USBS");
        s[4..8].copy_from_slice(&77u32.to_le_bytes());
        assert_eq!(csw(&s, 77), Some((Status::Passed, 0)));
        s[8] = 5;
        s[12] = 1;
        assert_eq!(csw(&s, 77), Some((Status::Failed, 5)));
        s[12] = 2;
        assert_eq!(csw(&s, 77), Some((Status::PhaseError, 5)));
        s[12] = 3;
        assert_eq!(csw(&s, 77), None);
        s[12] = 0;
        assert_eq!(csw(&s, 78), None); // another command's
        assert_eq!(csw(&s[..12], 77), None); // cut short
        s[0] = b'X';
        assert_eq!(csw(&s, 77), None);
        assert_eq!(csw(&[], 0), None);
    }

    #[test]
    fn capacity_name_and_sense_are_read() {
        assert_eq!(capacity(&[0, 0, 0xFF, 0xFF, 0, 0, 2, 0]), Some((65536, 512)));
        assert_eq!(capacity(&[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0x10, 0]), Some((u32::MAX as u64, 4096)));
        assert_eq!(capacity(&[0, 0, 0xFF, 0xFF, 0, 0, 2]), None);
        let mut answer = [0u8; 36];
        answer[8..16].copy_from_slice(b"Samsung ");
        answer[16..32].copy_from_slice(b"PSSD T7\0\x01       ");
        assert_eq!(inquiry_name(&answer), Some((0, String::from("Samsung PSSD T7"))));
        answer[0] = 0x05; // a CD drive
        answer[8..16].fill(b' ');
        assert_eq!(inquiry_name(&answer), Some((5, String::from("PSSD T7"))));
        answer[16..32].fill(0);
        assert_eq!(inquiry_name(&answer), Some((5, String::from("USB disk"))));
        assert_eq!(inquiry_name(&answer[..35]), None);
        let mut s = [0u8; 18];
        (s[0], s[2], s[12], s[13]) = (0x70, 0x02, 0x3A, 0x00);
        assert_eq!(sense(&s), Some((2, 0x3A, 0)));
        assert_eq!(sense(&s[..13]), None);
        s[0] = 0;
        assert_eq!(sense(&s), None);
    }

    #[test]
    fn a_serial_number_keeps_plain_characters_only() {
        let text: Vec<u8> = "S6XJ-NS0T/1 2é".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let mut d = alloc::vec![text.len() as u8 + 2, 3];
        d.extend_from_slice(&text);
        assert_eq!(string(&d, 32), "S6XJ-NS0T12");
        assert_eq!(string(&d, 4), "S6XJ");
        assert_eq!(string(&d[..7], 32), "S6"); // cut short: what is whole
        d[0] = 255; // says more than there is
        assert_eq!(string(&d, 32), "S6XJ-NS0T12");
        assert_eq!(string(&[4, 2, b'a', 0], 32), ""); // not a string descriptor
        assert_eq!(string(&[], 32), "");
        assert_eq!(string(&[2], 32), "");
    }
}
