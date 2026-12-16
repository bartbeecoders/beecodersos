//! The device tree the firmware hands over, read for one thing: the kernel
//! command line (the card's cmdline.txt, in /chosen/bootargs). Whatever is
//! in the blob is checked: every offset and length against its end.

const MAGIC: u32 = 0xD00D_FEED;
/// A device tree larger than this is not believed.
pub const MAX_SIZE: usize = 1 << 20;

fn word(blob: &[u8], at: usize) -> Option<usize> {
    let bytes = blob.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
}

/// The size the header claims, if this is a device tree.
pub fn total_size(header: &[u8]) -> Option<usize> {
    if word(header, 0)? != MAGIC as usize {
        return None;
    }
    word(header, 4).filter(|size| (40..=MAX_SIZE).contains(size))
}

/// A text that ends at its 0 byte.
fn text(bytes: &[u8]) -> Option<&str> {
    let end = bytes.iter().position(|b| *b == 0)?;
    core::str::from_utf8(&bytes[..end]).ok()
}

/// The value of /chosen/bootargs.
pub fn bootargs(blob: &[u8]) -> Option<&str> {
    let blob = blob.get(..total_size(blob)?)?;
    let (structure, strings) = (word(blob, 8)?, blob.get(word(blob, 12)?..)?);
    let mut at = structure;
    let (mut depth, mut chosen) = (0usize, false);
    loop {
        let token = word(blob, at)?;
        at += 4;
        match token {
            1 => {
                // A node: its name, padded to a multiple of 4.
                let name = text(blob.get(at..)?)?;
                at += (name.len() + 4) & !3;
                depth += 1;
                if depth == 2 {
                    chosen = name == "chosen";
                }
            }
            2 => {
                depth = depth.checked_sub(1)?;
                if depth < 2 {
                    chosen = false;
                }
            }
            3 => {
                let (len, name) = (word(blob, at)?, word(blob, at + 4)?);
                let value = blob.get(at + 8..(at + 8).checked_add(len)?)?;
                if chosen && depth == 2 && text(strings.get(name..)?)? == "bootargs" {
                    return text(value);
                }
                at += 8 + ((len + 3) & !3);
            }
            4 => {}
            _ => return None, // the end (9), or nonsense
        }
    }
}

/// One setting from a command line: the value of `NAME=VALUE`.
pub fn setting<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split_whitespace().find_map(|word| word.strip_prefix(name)?.strip_prefix('='))
}
