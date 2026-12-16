//! The network: the card (ethernet.rs) connected to the PC kernel's network
//! stack (the `beenet` crate), an address by DHCP, and `ping`.
//!
//! Nothing here runs by itself: `poll` moves frames between card and
//! stack and is called from wherever the OS waits.

extern crate alloc;

use crate::ethernet;
use crate::mmio::Global;
use crate::timer;
use alloc::format;
use alloc::string::String;
use beenet::{Event, Ipv4, Notice, Stack};

struct Net {
    stack: Stack,
    link: bool,
    /// When the cable is looked at again (milliseconds).
    link_check: u64,
    /// What DHCP said last, for `net`.
    dhcp: &'static str,
}

static NET: Global<Option<Net>> = Global::new(None);

fn now_ms() -> u64 {
    timer::micros() / 1000
}

/// Start the network if a card was found.
pub fn init() {
    let Some(card) = ethernet::card() else { return };
    let seed = timer::ticks() as u32 ^ u32::from_le_bytes([card.mac[2], card.mac[3], card.mac[4], card.mac[5]]);
    let mut stack = Stack::new(card.mac, seed);
    stack.dhcp_start(now_ms());
    *NET.get() = Some(Net { stack, link: false, link_check: 0, dhcp: "asking for an address" });
}

/// Move frames: card -> stack, stack -> card; let the stack's clocks run.
pub fn poll() {
    let Some(net) = NET.get().as_mut() else { return };
    let Some(card) = ethernet::card() else { return };
    let now = now_ms();
    if now >= net.link_check {
        net.link_check = now + 1000;
        net.link = card.link();
    }
    for _ in 0..16 {
        let Some(frame) = card.receive() else { break };
        net.stack.receive(&frame, now);
    }
    net.stack.poll(now);
    crate::hive::poll(&mut net.stack, now);
    for _ in 0..16 {
        let Some(frame) = net.stack.transmit() else { break };
        card.send(&frame);
    }
    while let Some(notice) = net.stack.take_notice() {
        net.dhcp = match notice {
            Notice::Bound(_) => "address from DHCP",
            Notice::Failed => "no DHCP server answered; still trying",
            Notice::Lost => "the DHCP lease ended; asking again",
        };
    }
}


/// For the status row: a few words.
pub fn summary() -> String {
    match NET.get().as_ref() {
        None => String::new(),
        Some(net) if !net.link => String::from("net: no cable"),
        Some(net) => match net.stack.config() {
            Some(config) => format!("net: {}", config.ip),
            None => String::from("net: no address yet"),
        },
    }
}

/// For `net`.
pub fn describe() -> String {
    let mut text = ethernet::describe();
    let Some(net) = NET.get().as_ref() else { return text };
    text += if net.link { "\ncable:   connected" } else { "\ncable:   not connected" };
    match net.stack.config() {
        Some(config) => {
            text += &format!("\naddress: {}/{} ({})", config.ip, config.prefix, net.dhcp);
            if let Some(gateway) = config.gateway {
                text += &format!("\ngateway: {}", gateway);
            }
        }
        None => text += &format!("\naddress: none ({})", net.dhcp),
    }
    text
}

pub enum Ping {
    Reply { micros: u64, ttl: u8 },
    Timeout,
    Failed(&'static str),
}

/// One echo request to `to`, and the wait for its answer (at most a second).
pub fn ping(to: Ipv4, sequence: u16, size: usize) -> Ping {
    let payload: alloc::vec::Vec<u8> = (0..size.min(1400)).map(|i| b'a' + (i % 26) as u8).collect();
    let Some(net) = NET.get().as_mut() else { return Ping::Failed("no network card") };
    while net.stack.take_event().is_some() {}
    let start = timer::micros();
    if let Err(error) = net.stack.ping(to, 0xBEE, sequence, &payload, start / 1000) {
        return Ping::Failed(error.message());
    }
    loop {
        poll();
        let Some(net) = NET.get().as_mut() else { return Ping::Failed("no network card") };
        while let Some(event) = net.stack.take_event() {
            match event {
                Event::EchoReply { from, seq, ttl, .. } if from == to && seq == sequence => {
                    return Ping::Reply { micros: timer::micros() - start, ttl };
                }
                Event::Unreachable { dst, reason: _ } if dst == to => return Ping::Failed("unreachable"),
                _ => {}
            }
        }
        if timer::micros() - start > 1_000_000 && !net.stack.resolving() {
            return Ping::Timeout;
        }
    }
}

/// Keep the network going until beehive has everything that was queued
/// for it, for at most `ms` milliseconds.
pub fn deliver(ms: u64) {
    let end = now_ms() + ms;
    while now_ms() < end {
        poll();
        match NET.get().as_ref() {
            Some(net) if !crate::hive::delivered(&net.stack) => crate::irq::wait(),
            _ => break,
        }
    }
}

/// Wait `ms` milliseconds with the network kept going.
pub fn sleep(ms: u64) {
    let end = now_ms() + ms;
    while now_ms() < end {
        poll();
        crate::irq::wait();
    }
}
