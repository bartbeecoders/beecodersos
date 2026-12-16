//! The Pi's USB controller (Synopsys DWC2 "OTG" core, host side): power,
//! reset, the root port, control transfers and interrupt transfers (a
//! keyboard's key reports), also through a high-speed hub to a slower
//! device ("split transactions": every packet is handed to the hub in a
//! start-split and fetched from it in a complete-split).
//!
//! No interrupts: a transfer is started and its channel is asked until it
//! halts. Data goes through one buffer the controller reads and writes
//! itself (DMA), so the cache is written out before and dropped after.
//! The order of things follows U-Boot's driver, which polls the same way.
//!
//! Bulk transfers carry the network card's frames.
//!
//! Not yet: plugging in after start-up.

extern crate alloc;
use crate::mmio::Global;
use crate::{mailbox, mmio, mmu, timer};

const BASE: usize = 0x98_0000;
const GAHBCFG: usize = 0x008;
const GUSBCFG: usize = 0x00C;
const GRSTCTL: usize = 0x010;
const GINTSTS: usize = 0x014;
const GINTMSK: usize = 0x018;
const GRXFSIZ: usize = 0x024;
const GNPTXSTS: usize = 0x02C;
const GNPTXFSIZ: usize = 0x028;
const GSNPSID: usize = 0x040;
const GHWCFG2: usize = 0x048;
const HPTXFSIZ: usize = 0x100;
const HCFG: usize = 0x400;
const HFNUM: usize = 0x408;
const HPRT: usize = 0x440;
const HCCHAR: usize = 0x500;
const HCSPLT: usize = 0x504;
const HCINT: usize = 0x508;
const HCTSIZ: usize = 0x510;
const HCDMA: usize = 0x514;
const PCGCCTL: usize = 0xE00;

const GAHBCFG_INTERRUPTS: u32 = 1 << 0;
const GAHBCFG_BURST_4: u32 = 3 << 1;
const GAHBCFG_DMA: u32 = 1 << 5;
const GUSBCFG_FORCE_HOST: u32 = 1 << 29; // must stay off: see `start`
const GRSTCTL_CORE_RESET: u32 = 1 << 0;
const GRSTCTL_RX_FLUSH: u32 = 1 << 4;
const GRSTCTL_TX_FLUSH_ALL: u32 = 1 << 5 | 0x10 << 6;
const GRSTCTL_IDLE: u32 = 1 << 31;
const GINTSTS_HOST_MODE: u32 = 1 << 0;
const HPRT_CONNECTED: u32 = 1 << 0;
const HPRT_ENABLED: u32 = 1 << 2;
const HPRT_RESET: u32 = 1 << 8;
const HPRT_POWER: u32 = 1 << 12;
/// Bits of HPRT that are cleared by writing 1: never write them back.
const HPRT_WRITE_CLEARS: u32 = 1 << 1 | 1 << 2 | 1 << 3 | 1 << 5;
const HCCHAR_ENABLE: u32 = 1 << 31;
const HCCHAR_DISABLE: u32 = 1 << 30;
const INT_COMPLETE: u32 = 1 << 0;
const INT_HALTED: u32 = 1 << 1;
const INT_BUS_ERROR: u32 = 1 << 2;
const INT_STALL: u32 = 1 << 3;
const INT_BABBLE: u32 = 1 << 8;
const INT_ERRORS: u32 = 1 << 7 | 1 << 9 | 1 << 10; // transaction, frame overrun, data toggle

const PID_DATA1: u32 = 2;
const PID_SETUP: u32 = 3;

/// The most data one transfer moves: a network frame with its header fits.
pub const MAX_DATA: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speed {
    High,
    Full,
    Low,
}

impl Speed {
    pub fn name(self) -> &'static str {
        match self {
            Speed::High => "high speed",
            Speed::Full => "full speed",
            Speed::Low => "low speed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The device refused the request.
    Stall,
    /// No answer in time.
    Timeout,
    /// The transfer failed three times.
    Transaction,
    /// The device sent more than it may.
    Babble,
    TooLong,
    /// "Nothing now": what an interrupt endpoint says when no key changed.
    Nothing,
}

impl Error {
    pub fn name(self) -> &'static str {
        match self {
            Error::Stall => "the device refused",
            Error::Timeout => "no answer",
            Error::Transaction => "transfer errors",
            Error::Babble => "the device sent too much",
            Error::TooLong => "too much data for one request",
            Error::Nothing => "nothing to say",
        }
    }
}

/// Where a control transfer goes.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub address: u8,
    pub low_speed: bool,
    /// The largest packet of the endpoint (for `control`: endpoint 0).
    pub max_packet: u16,
    /// For a full or low speed device behind a high-speed hub: that hub's
    /// address and the port on it (the nearest high-speed hub up the tree).
    pub split: Option<(u8, u8)>,
}

pub enum Data<'a> {
    None,
    In(&'a mut [u8]),
    /// Not used by the listing; drivers for devices will.
    #[allow(dead_code)]
    Out(&'a [u8]),
}

/// The buffer the controller reads and writes: whole cache lines.
#[repr(C, align(64))]
struct Buffer([u8; MAX_DATA]);

static BUFFER: Global<Buffer> = Global::new(Buffer([0; MAX_DATA]));

fn read(register: usize) -> u32 {
    mmio::read(BASE + register)
}

fn write(register: usize, value: u32) {
    mmio::write(BASE + register, value)
}

fn sleep_ms(ms: u64) {
    timer::delay_us(ms * 1000);
}

/// Wait until `register & mask` is `want` (true: any bit set; false: all
/// clear), at most `ms` milliseconds.
fn wait_for(register: usize, mask: u32, want: bool, ms: u64) -> bool {
    let end = timer::micros() + ms * 1000;
    loop {
        if (read(register) & mask != 0) == want {
            return true;
        }
        if timer::micros() > end {
            return false;
        }
        core::hint::spin_loop();
    }
}

fn write_port(value: u32) {
    write(HPRT, value & !HPRT_WRITE_CLEARS);
}

static POWERED: Global<bool> = Global::new(false);

/// What `start` found.
pub struct Controller {
    /// The core's version, as in "2.80a": 0x280a.
    pub version: u16,
    pub channels: u8,
    /// The speed of what is on the root port, if anything is.
    pub root: Option<Speed>,
    /// How many resets the root port needed (0: none was done).
    pub port_resets: u8,
}

/// Switch the controller on as a USB host and reset what is on its one
/// port. Err: why there is no USB.
pub fn start() -> Result<Controller, &'static str> {
    *LISTENING.get() = false; // the reset below ends every transfer
    // Power for the USB part of the chip: device 3, "on" and "wait".
    if let Some([_, state]) = mailbox::ask::<2>(mailbox::SET_POWER_STATE, &[3, 3]) {
        if state & 2 != 0 {
            return Err("the firmware knows no USB controller");
        }
    }
    // The first time, the power comes up behind our back for a while: on
    // the real board a controller set up at once lost its settings, needed
    // four port resets and then sent nothing (builds 8, 11, 12), while a
    // second set-up a second later worked (build 9).
    if !core::mem::replace(POWERED.get(), true) {
        sleep_ms(1000);
    }
    let id = read(GSNPSID);
    if id & 0xFFFF_F000 != 0x4F54_2000 {
        return Err("no DWC2 controller found");
    }
    write(GAHBCFG, read(GAHBCFG) & !GAHBCFG_INTERRUPTS);

    // Reset the core, then choose the PHY: the built-in high-speed one
    // (UTMI+, 8 bits wide). The choice only counts after another reset
    // (without it the Pi's port came up at full speed and its hub did not
    // answer: build 7 on the real board).
    write(GUSBCFG, read(GUSBCFG) & !(1 << 20 | 1 << 22));
    reset_core()?;
    write(GUSBCFG, read(GUSBCFG) & !(1 << 3 | 1 << 4));
    reset_core()?;
    // Host mode, no OTG games, no ULPI extras.
    let config = read(GUSBCFG) & !(1 << 3 | 1 << 4 | 1 << 8 | 1 << 9 | 1 << 17 | 1 << 19 | 1 << 20 | 1 << 22);
    // Tried on the real board (builds 8 and 9): with "force host mode" and
    // Broadcom's "wait for AXI writes" bit the DMA bit did not stay set and
    // nothing was ever sent. This is how U-Boot sets the core up, and it works.
    write(GUSBCFG, (config | 1 << 8 | 1 << 9) & !GUSBCFG_FORCE_HOST);
    sleep_ms(50);
    if read(GINTSTS) & GINTSTS_HOST_MODE == 0 {
        return Err("the controller is not in host mode");
    }
    write(GAHBCFG, GAHBCFG_DMA | GAHBCFG_BURST_4);
    write(GINTMSK, 0);

    write(PCGCCTL, 0);
    write(HCFG, read(HCFG) & !3); // PHY clock 30/60 MHz
    // FIFOs: 1024 words each for receive, non-periodic and periodic send.
    write(GRXFSIZ, 1024);
    write(GNPTXFSIZ, 1024 | 1024 << 16);
    write(HPTXFSIZ, 2048 | 1024 << 16);
    write(GRSTCTL, GRSTCTL_TX_FLUSH_ALL);
    wait_for(GRSTCTL, 1 << 5, false, 100);
    write(GRSTCTL, GRSTCTL_RX_FLUSH);
    wait_for(GRSTCTL, GRSTCTL_RX_FLUSH, false, 100);

    let channels = ((read(GHWCFG2) >> 14) & 0xF) as usize + 1;
    // Every channel stopped: a known state.
    for channel in 0..channels {
        let character = HCCHAR + channel * 0x20;
        write(character, read(character) & !(HCCHAR_ENABLE | 1 << 15) | HCCHAR_DISABLE);
    }
    for channel in 0..channels {
        let character = HCCHAR + channel * 0x20;
        write(character, read(character) & !(1 << 15) | HCCHAR_ENABLE | HCCHAR_DISABLE);
        wait_for(character, HCCHAR_ENABLE, false, 100);
    }

    if read(HPRT) & HPRT_POWER == 0 {
        write_port(read(HPRT) | HPRT_POWER);
    }
    let mut controller = Controller { version: id as u16 & 0xFFFF, channels: channels as u8, root: None, port_resets: 0 };
    // Something on the port? (The Pi 3B's hub is soldered on.)
    if !wait_for(HPRT, HPRT_CONNECTED, true, 600) {
        return Ok(controller);
    }
    sleep_ms(100); // let the connection settle
    // Reset the port; on the real board the first reset after power on
    // does not always bring it up (build 11), so it is tried again.
    for attempt in 1..=4u8 {
        write_port(read(HPRT) | HPRT_RESET);
        sleep_ms(60);
        write_port(read(HPRT) & !HPRT_RESET);
        sleep_ms(20);
        if wait_for(HPRT, HPRT_ENABLED, true, 300) {
            controller.port_resets = attempt;
            break;
        }
        sleep_ms(100);
    }
    if controller.port_resets == 0 {
        return Err("the root port did not come up after its reset");
    }
    controller.root = Some(match (read(HPRT) >> 17) & 3 {
        0 => Speed::High,
        1 => Speed::Full,
        _ => Speed::Low,
    });
    Ok(controller)
}

fn reset_core() -> Result<(), &'static str> {
    if !wait_for(GRSTCTL, GRSTCTL_IDLE, true, 100) {
        return Err("the controller is not idle");
    }
    write(GRSTCTL, read(GRSTCTL) | GRSTCTL_CORE_RESET);
    if !wait_for(GRSTCTL, GRSTCTL_CORE_RESET, false, 100) {
        return Err("the controller does not finish its reset");
    }
    sleep_ms(100);
    Ok(())
}

/// The last stage that failed: channel interrupts (bit 31: it never
/// halted), channel character, size, the core's interrupts, the frame
/// number then and 2 ms later (do frames run?), the send queue.
pub fn last_failure() -> [u32; 7] {
    *LAST.get()
}

static LAST: Global<[u32; 7]> = Global::new([0; 7]);

fn note_failure(never_halted: bool) {
    let frame = read(HFNUM) & 0xFFFF;
    sleep_ms(2);
    *LAST.get() = [
        read(HCINT) | (never_halted as u32) << 31,
        read(HCCHAR),
        read(HCTSIZ),
        read(GINTSTS),
        frame,
        read(HFNUM) & 0xFFFF,
        read(GNPTXSTS),
    ];
}

const KIND_CONTROL: u32 = 0;
const KIND_BULK: u32 = 2;
const KIND_INTERRUPT: u32 = 3;
const INT_NAK: u32 = 1 << 4;
const INT_ACK: u32 = 1 << 5;
const INT_NYET: u32 = 1 << 6;
const INT_FRAME_OVERRUN: u32 = 1 << 9;
const SPLIT_ENABLE: u32 = 1 << 31;
const SPLIT_COMPLETE: u32 = 1 << 16;
const SPLIT_WHOLE_PACKET: u32 = 3 << 14;

/// How a `stage` call went, for `usb` (the split path cannot be tried in
/// QEMU, so the real board has to tell).
#[derive(Debug, Clone, Copy, Default)]
pub struct Counters {
    pub start_splits: u32,
    pub complete_splits: u32,
    /// "Not yet" answers to a complete-split.
    pub not_yet: u32,
    /// Complete-splits given up (the hub had nothing after 4 frames).
    pub gave_up: u32,
}

pub static COUNTERS: Global<Counters> = Global::new(Counters { start_splits: 0, complete_splits: 0, not_yet: 0, gave_up: 0 });

/// One stage of a transfer on channel 0: `len` bytes of BUFFER out, or up
/// to `len` bytes in. `pid` is the data packet's kind and comes back as
/// the next one's. `wait`: ask again while the device says "not now"
/// (control transfers); otherwise that answer ends the call with
/// `Error::Nothing`. Returns the bytes moved.
fn stage(target: Target, endpoint: u8, kind: u32, endpoint_in: bool, pid: &mut u32, len: usize, wait: bool) -> Result<usize, Error> {
    let max_packet = target.max_packet.clamp(8, 1024) as usize;
    let buffer = BUFFER.get().0.as_mut_ptr() as usize;
    let patience = timer::micros() + 1_000_000;
    let counters = COUNTERS.get();
    let (mut done, mut errors) = (0usize, 0);
    // Through a hub's translator a packet goes in two halves: is this the second?
    let mut completing = false;
    let mut split_frame = 0;
    loop {
        // Split: one packet at a time.
        let chunk = if target.split.is_some() { (len - done).min(max_packet) } else { len - done };
        let packets = chunk.div_ceil(max_packet).max(1);
        let split = match target.split {
            Some((hub, port)) => {
                SPLIT_ENABLE | (hub as u32 & 0x7F) << 7 | (port as u32 & 0x7F) | SPLIT_WHOLE_PACKET
                    | if completing { SPLIT_COMPLETE } else { 0 }
            }
            None => 0,
        };
        // A periodic transfer names the (micro)frame it wants: the next one.
        let odd_frame = kind == KIND_INTERRUPT && read(HFNUM) & 1 == 0;
        write(HCINT, 0x7FF);
        write(HCSPLT, split);
        write(HCTSIZ, chunk as u32 | (packets as u32) << 19 | *pid << 29);
        // The controller's view of memory: the same address, in the
        // graphics processor's uncached alias.
        write(HCDMA, (buffer + done) as u32 | 0xC000_0000);
        mmu::flush(buffer, MAX_DATA);
        let character = max_packet as u32
            | (endpoint as u32 & 0xF) << 11
            | (endpoint_in as u32) << 15
            | (target.low_speed as u32) << 17
            | kind << 18
            | 1 << 20
            | (target.address as u32 & 0x7F) << 22
            | (odd_frame as u32) << 29;
        write(HCCHAR, character | HCCHAR_ENABLE);
        if target.split.is_some() {
            if completing { counters.complete_splits += 1 } else { counters.start_splits += 1 }
        }

        // A question that may go unanswered (is there a frame? a key?)
        // gets 5 ms: the real controller stops at once when the device has
        // nothing, QEMU's keeps asking. An answer that has begun to arrive
        // (several packets long) is waited for, never cut off.
        let arriving = || endpoint_in && (read(HCTSIZ) & 0x7_FFFF) as usize != chunk;
        if !wait_for(HCINT, INT_HALTED, true, if wait { 500 } else { 5 }) && !(arriving() && wait_for(HCINT, INT_HALTED, true, 500)) {
            // Nothing happened: take the channel back.
            if wait {
                note_failure(true);
            }
            write(HCCHAR, read(HCCHAR) | HCCHAR_DISABLE | HCCHAR_ENABLE);
            wait_for(HCINT, INT_HALTED, true, 100);
            // Unless it finished or began in that very moment, that was it.
            if read(HCINT) & INT_COMPLETE == 0 && !arriving() {
                mmu::forget(buffer, MAX_DATA);
                return Err(if wait || done > 0 { Error::Timeout } else { Error::Nothing });
            }
        }
        let (status, size) = (read(HCINT), read(HCTSIZ));
        mmu::forget(buffer, MAX_DATA);
        if status & (INT_COMPLETE | INT_NAK | INT_ACK | INT_NYET) == 0 {
            note_failure(false);
        }

        if completing {
            if status & INT_NYET != 0 {
                // The hub has no answer yet: ask again, for at most 4 frames.
                counters.not_yet += 1;
                if (read(HFNUM).wrapping_sub(split_frame)) & 0x3FFF <= 4 {
                    continue;
                }
                counters.gave_up += 1;
                completing = false;
                if !wait {
                    return Err(Error::Nothing);
                }
                if timer::micros() > patience {
                    note_failure(false);
                    return Err(Error::Timeout);
                }
                continue;
            }
            completing = false;
        } else if target.split.is_some() && status & INT_ACK != 0 && status & INT_COMPLETE == 0 {
            // The hub took the first half.
            split_frame = read(HFNUM) & 0x3FFF;
            completing = true;
            continue;
        }

        // How far this attempt came: bytes left (in), or packets left (out).
        let moved = if endpoint_in {
            chunk.saturating_sub((size & 0x7_FFFF) as usize)
        } else {
            (packets.saturating_sub(((size >> 19) & 0x3FF) as usize) * max_packet).min(chunk)
        };
        if status & INT_COMPLETE != 0 {
            *pid = (size >> 29) & 3;
            done += if endpoint_in { moved } else { chunk };
            if done >= len || (endpoint_in && moved < chunk) {
                return Ok(done);
            }
            continue;
        }
        if status & INT_STALL != 0 {
            return Err(Error::Stall);
        }
        if status & INT_BABBLE != 0 {
            return Err(Error::Babble);
        }
        if status & (INT_NAK | INT_FRAME_OVERRUN) != 0 || status & (INT_ERRORS | INT_BUS_ERROR) == 0 {
            // "Not now": the device is busy, or has nothing to say. (Once
            // part of the data has arrived, the rest is waited for.)
            if !wait && done + moved == 0 {
                return Err(Error::Nothing);
            }
            if timer::micros() > patience {
                note_failure(false);
                return Err(Error::Timeout);
            }
            sleep_ms(1);
        } else {
            errors += 1;
            if errors >= 3 {
                return Err(Error::Transaction);
            }
        }
        if target.split.is_none() {
            // Without a split the core may have moved part of it already.
            done += moved;
            *pid = (size >> 29) & 3;
        }
    }
}

/// A control transfer: the 8 bytes of `setup`, then data in or out, then
/// the status stage. Returns the bytes of data moved.
pub fn control(target: Target, setup: [u8; 8], data: Data) -> Result<usize, Error> {
    let buffer = &mut BUFFER.get().0;
    buffer[..8].copy_from_slice(&setup);
    stage(target, 0, KIND_CONTROL, false, &mut { PID_SETUP }, 8, true)?;
    let mut pid = PID_DATA1;
    let moved = match data {
        Data::None => 0,
        Data::In(into) => {
            if into.len() > MAX_DATA {
                return Err(Error::TooLong);
            }
            let got = stage(target, 0, KIND_CONTROL, true, &mut pid, into.len(), true)?.min(into.len());
            into[..got].copy_from_slice(&BUFFER.get().0[..got]);
            got
        }
        Data::Out(from) => {
            if from.len() > MAX_DATA {
                return Err(Error::TooLong);
            }
            BUFFER.get().0[..from.len()].copy_from_slice(from);
            stage(target, 0, KIND_CONTROL, false, &mut pid, from.len(), true)?
        }
    };
    // The status stage goes the other way than the data (in, if there was none).
    let no_data = setup[6] == 0 && setup[7] == 0;
    let status_in = no_data || !data_direction_in(&setup);
    stage(target, 0, KIND_CONTROL, status_in, &mut { PID_DATA1 }, 0, true)?;
    Ok(moved)
}

/// Ask an interrupt endpoint (number `endpoint`, towards the computer)
/// once: its report, or `Error::Nothing`. `toggle` belongs to the endpoint
/// (start with 0) and is kept up to date here.
pub fn interrupt_in(target: Target, endpoint: u8, toggle: &mut u32, into: &mut [u8]) -> Result<usize, Error> {
    let len = into.len().min(target.max_packet as usize).min(MAX_DATA);
    let got = stage(target, endpoint, KIND_INTERRUPT, true, toggle, len, false)?.min(len);
    into[..got].copy_from_slice(&BUFFER.get().0[..got]);
    Ok(got)
}

/// Incoming bulk data (the network card's frames) has a channel of its
/// own, 1, with its own buffer, that keeps asking the device while the OS
/// does other things: in DMA mode the controller repeats a question the
/// device answers with "nothing yet" by itself. A question that is taken
/// back may already have its answer on the way, and that frame is lost.
const LISTEN: usize = 0x20; // channel 1's registers follow channel 0's
static LISTEN_BUFFER: Global<Buffer> = Global::new(Buffer([0; MAX_DATA]));
static LISTENING: Global<bool> = Global::new(false);

/// What arrived on a bulk endpoint since the last call: one transfer (it
/// ends with a short packet) of up to `into.len()` bytes, or
/// `Error::Nothing`. Never waits. `toggle` belongs to the endpoint. One
/// endpoint only can be listened to.
pub fn bulk_listen(target: Target, endpoint: u8, toggle: &mut u32, into: &mut [u8]) -> Result<usize, Error> {
    let max_packet = target.max_packet.clamp(8, 1024) as usize;
    let packets = MAX_DATA / max_packet;
    let size = packets * max_packet;
    let buffer = LISTEN_BUFFER.get().0.as_mut_ptr() as usize;
    let mut result = Err(Error::Nothing);
    if *LISTENING.get() {
        let status = read(LISTEN + HCINT);
        if status & INT_HALTED == 0 {
            return result;
        }
        let left = read(LISTEN + HCTSIZ);
        mmu::forget(buffer, MAX_DATA);
        *toggle = (left >> 29) & 3;
        if status & INT_COMPLETE != 0 {
            let got = size.saturating_sub((left & 0x7_FFFF) as usize).min(into.len());
            into[..got].copy_from_slice(&LISTEN_BUFFER.get().0[..got]);
            result = Ok(got);
        } else if status & INT_STALL != 0 {
            result = Err(Error::Stall);
        } else if status & INT_BABBLE != 0 {
            result = Err(Error::Babble);
        } else if status & (INT_ERRORS | INT_BUS_ERROR) != 0 {
            result = Err(Error::Transaction);
        }
    }
    // Ask (again).
    write(LISTEN + HCINT, 0x7FF);
    write(LISTEN + HCSPLT, 0);
    write(LISTEN + HCTSIZ, size as u32 | (packets as u32) << 19 | *toggle << 29);
    write(LISTEN + HCDMA, buffer as u32 | 0xC000_0000);
    mmu::flush(buffer, MAX_DATA);
    let character = max_packet as u32 | (endpoint as u32 & 0xF) << 11 | 1 << 15 | KIND_BULK << 18 | 1 << 20 | (target.address as u32 & 0x7F) << 22;
    write(LISTEN + HCCHAR, character | HCCHAR_ENABLE);
    *LISTENING.get() = true;
    result
}

/// Send `data` to a bulk endpoint, waiting while the device is busy.
pub fn bulk_out(target: Target, endpoint: u8, toggle: &mut u32, data: &[u8]) -> Result<usize, Error> {
    if data.len() > MAX_DATA {
        return Err(Error::TooLong);
    }
    BUFFER.get().0[..data.len()].copy_from_slice(data);
    stage(target, endpoint, KIND_BULK, false, toggle, data.len(), true)
}

/// Does this request's data stage come from the device?
fn data_direction_in(setup: &[u8; 8]) -> bool {
    setup[0] & 0x80 != 0
}
