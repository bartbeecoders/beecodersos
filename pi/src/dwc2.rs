//! The Pi's USB controller (Synopsys DWC2 "OTG" core, host side), as far
//! as listing what is plugged in needs it: power, reset, the root port,
//! and control transfers.
//!
//! No interrupts: a transfer is started and its channel is asked until it
//! halts. Data goes through one buffer the controller reads and writes
//! itself (DMA), so the cache is written out before and dropped after.
//!
//! Not yet: transfers through a high-speed hub to a slower device ("split
//! transactions", for a keyboard behind the Pi's on-board hub), interrupt
//! and bulk transfers, plugging in after start-up.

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
const HFIR: usize = 0x404;
const HFNUM: usize = 0x408;
const HAINTMSK: usize = 0x418;
const HPRT: usize = 0x440;
const HCCHAR: usize = 0x500;
const HCSPLT: usize = 0x504;
const HCINT: usize = 0x508;
const HCINTMSK: usize = 0x50C;
const HCTSIZ: usize = 0x510;
const HCDMA: usize = 0x514;
const PCGCCTL: usize = 0xE00;

const GAHBCFG_INTERRUPTS: u32 = 1 << 0;
const GAHBCFG_WAIT_AXI_WRITES: u32 = 1 << 4; // Broadcom's addition
const GAHBCFG_DMA: u32 = 1 << 5;
const GUSBCFG_FORCE_HOST: u32 = 1 << 29;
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

/// The longest data stage of a control transfer we do.
pub const MAX_DATA: usize = 1024;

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
}

impl Error {
    pub fn name(self) -> &'static str {
        match self {
            Error::Stall => "the device refused",
            Error::Timeout => "no answer",
            Error::Transaction => "transfer errors",
            Error::Babble => "the device sent too much",
            Error::TooLong => "too much data for one request",
        }
    }
}

/// Where a control transfer goes.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub address: u8,
    pub low_speed: bool,
    /// The largest packet of endpoint 0.
    pub max_packet: u16,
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

/// Ways to set the controller up. The real board did not send anything
/// with the first way (build 8), and QEMU cannot tell the ways apart, so
/// `usbhost` tries them in turn and says which one works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Way {
    /// Tell the core to be a host whatever its ID pin says.
    pub force_host: bool,
    /// Memory bursts of 4 words (as U-Boot sets it) instead of Broadcom's
    /// "wait for AXI writes" bit (as Circle sets it).
    pub burst4: bool,
    /// Stop every channel once at the start (U-Boot does).
    pub halt_channels: bool,
    /// Let channel events through to the interrupt registers (the CPU's
    /// own interrupt line for USB stays off).
    pub masks: bool,
    /// Give the controller addresses in the graphics processor's alias.
    pub alias: bool,
}

pub const WAYS: [Way; 4] = [
    Way { force_host: true, burst4: false, halt_channels: false, masks: false, alias: true },
    Way { force_host: false, burst4: true, halt_channels: true, masks: false, alias: true },
    Way { force_host: false, burst4: true, halt_channels: true, masks: true, alias: true },
    Way { force_host: false, burst4: true, halt_channels: true, masks: false, alias: false },
];

static WAY: Global<Way> = Global::new(WAYS[0]);

/// What `start` found.
pub struct Controller {
    /// The core's version, as in "2.80a": 0x280a.
    pub version: u16,
    pub channels: u8,
    /// The speed of what is on the root port, if anything is.
    pub root: Option<Speed>,
}

/// Switch the controller on as a USB host and reset what is on its one
/// port. Err: why there is no USB.
pub fn start(way: Way) -> Result<Controller, &'static str> {
    *WAY.get() = way;
    // Power for the USB part of the chip: device 3, "on" and "wait".
    if let Some([_, state]) = mailbox::ask::<2>(mailbox::SET_POWER_STATE, &[3, 3]) {
        if state & 2 != 0 {
            return Err("the firmware knows no USB controller");
        }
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
    if way.force_host {
        write(GUSBCFG, config | GUSBCFG_FORCE_HOST);
    } else {
        write(GUSBCFG, (config | 1 << 8 | 1 << 9) & !GUSBCFG_FORCE_HOST);
    }
    sleep_ms(50);
    if read(GINTSTS) & GINTSTS_HOST_MODE == 0 {
        return Err("the controller is not in host mode");
    }
    write(GAHBCFG, GAHBCFG_DMA | if way.burst4 { 3 << 1 } else { GAHBCFG_WAIT_AXI_WRITES });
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
    if way.halt_channels {
        for channel in 0..channels {
            let character = HCCHAR + channel * 0x20;
            write(character, read(character) & !(HCCHAR_ENABLE | 1 << 15) | HCCHAR_DISABLE);
        }
        for channel in 0..channels {
            let character = HCCHAR + channel * 0x20;
            write(character, read(character) & !(1 << 15) | HCCHAR_ENABLE | HCCHAR_DISABLE);
            wait_for(character, HCCHAR_ENABLE, false, 100);
        }
    }
    if way.masks {
        write(HCINTMSK, 0x7FF);
        write(HAINTMSK, 1);
        write(GINTMSK, 1 << 25);
        write(GAHBCFG, read(GAHBCFG) | GAHBCFG_INTERRUPTS);
    }

    if read(HPRT) & HPRT_POWER == 0 {
        write_port(read(HPRT) | HPRT_POWER);
    }
    let mut controller = Controller { version: id as u16 & 0xFFFF, channels: channels as u8, root: None };
    // Something on the port? (The Pi 3B's hub is soldered on.)
    if !wait_for(HPRT, HPRT_CONNECTED, true, 600) {
        return Ok(controller);
    }
    sleep_ms(100); // let the connection settle
    write_port(read(HPRT) | HPRT_RESET);
    sleep_ms(60);
    write_port(read(HPRT) & !HPRT_RESET);
    sleep_ms(20);
    if !wait_for(HPRT, HPRT_ENABLED, true, 200) {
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

/// Registers that tell why USB does not work, for lines on the screen.
/// The controller as a whole: root port, configuration, host
/// configuration, memory bus configuration, frame interval.
pub fn debug() -> [u32; 5] {
    [read(HPRT), read(GUSBCFG), read(HCFG), read(GAHBCFG), read(HFIR)]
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

/// One stage of a transfer on channel 0: `len` bytes of BUFFER out, or up
/// to `len` bytes in. Returns the bytes moved.
fn stage(target: Target, endpoint_in: bool, first_pid: u32, len: usize) -> Result<usize, Error> {
    let max_packet = target.max_packet.clamp(8, 1024) as usize;
    let buffer = BUFFER.get().0.as_mut_ptr() as usize;
    let patience = timer::micros() + 1_000_000;
    let (mut done, mut pid, mut errors) = (0usize, first_pid, 0);
    loop {
        let remaining = len - done;
        let packets = remaining.div_ceil(max_packet).max(1);
        write(HCINT, 0x7FF);
        write(HCSPLT, 0);
        write(HCTSIZ, remaining as u32 | (packets as u32) << 19 | pid << 29);
        // The controller's view of memory: the same address, in the
        // graphics processor's uncached alias.
        write(HCDMA, (buffer + done) as u32 | if WAY.get().alias { 0xC000_0000 } else { 0 });
        mmu::flush(buffer, MAX_DATA);
        let character = max_packet as u32
            | (endpoint_in as u32) << 15
            | (target.low_speed as u32) << 17
            | 1 << 20
            | (target.address as u32 & 0x7F) << 22;
        write(HCCHAR, character | HCCHAR_ENABLE);

        if !wait_for(HCINT, INT_HALTED, true, 500) {
            // Nothing happened: note the state, take the channel back.
            note_failure(true);
            write(HCCHAR, read(HCCHAR) | HCCHAR_DISABLE | HCCHAR_ENABLE);
            wait_for(HCINT, INT_HALTED, true, 100);
            mmu::forget(buffer, MAX_DATA);
            return Err(Error::Timeout);
        }
        let (status, size) = (read(HCINT), read(HCTSIZ));
        if status & (INT_COMPLETE | 1 << 4) == 0 {
            note_failure(false);
        }
        mmu::forget(buffer, MAX_DATA);
        // How far this attempt came: bytes left (in), or packets left (out).
        let moved = if endpoint_in {
            remaining.saturating_sub((size & 0x7_FFFF) as usize)
        } else {
            (packets.saturating_sub(((size >> 19) & 0x3FF) as usize) * max_packet).min(remaining)
        };
        if status & INT_COMPLETE != 0 {
            return Ok(if endpoint_in { done + moved } else { len });
        }
        if status & INT_STALL != 0 {
            return Err(Error::Stall);
        }
        if status & INT_BABBLE != 0 {
            return Err(Error::Babble);
        }
        if status & (INT_ERRORS | INT_BUS_ERROR) != 0 {
            errors += 1;
            if errors >= 3 {
                return Err(Error::Transaction);
            }
        } else {
            // "Not now" (NAK): the device is busy; ask again shortly.
            if timer::micros() > patience {
                return Err(Error::Timeout);
            }
            sleep_ms(1);
        }
        done += moved;
        pid = (size >> 29) & 3;
    }
}

/// A control transfer: the 8 bytes of `setup`, then data in or out, then
/// the status stage. Returns the bytes of data moved.
/// Does whatever is on the root port answer the first question every
/// device is asked (the first 8 bytes of its description, at address 0)?
pub fn probe(low_speed: bool) -> Result<(), Error> {
    let target = Target { address: 0, low_speed, max_packet: 8 };
    let mut head = [0u8; 8];
    control(target, [0x80, 6, 0, 1, 0, 0, 8, 0], Data::In(&mut head)).map(|_| ())
}

pub fn control(target: Target, setup: [u8; 8], data: Data) -> Result<usize, Error> {
    let buffer = &mut BUFFER.get().0;
    buffer[..8].copy_from_slice(&setup);
    stage(target, false, PID_SETUP, 8)?;
    let moved = match data {
        Data::None => 0,
        Data::In(into) => {
            if into.len() > MAX_DATA {
                return Err(Error::TooLong);
            }
            let got = stage(target, true, PID_DATA1, into.len())?.min(into.len());
            into[..got].copy_from_slice(&BUFFER.get().0[..got]);
            got
        }
        Data::Out(from) => {
            if from.len() > MAX_DATA {
                return Err(Error::TooLong);
            }
            BUFFER.get().0[..from.len()].copy_from_slice(from);
            stage(target, false, PID_DATA1, from.len())?
        }
    };
    // The status stage goes the other way than the data (in, if there was none).
    let no_data = setup[6] == 0 && setup[7] == 0;
    let status_in = no_data || !data_direction_in(&setup);
    stage(target, status_in, PID_DATA1, 0)?;
    Ok(moved)
}

/// Does this request's data stage come from the device?
fn data_direction_in(setup: &[u8; 8]) -> bool {
    setup[0] & 0x80 != 0
}
