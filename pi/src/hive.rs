//! The link to beehive on the developer's PC, as the PC kernel has it
//! (kernel/src/aibridge.rs and hivectl.rs; the proof and the sealed lines
//! are `beenet::hive`). Over it the PC runs commands here and reads the
//! screen's text: tools/beectl.py run|text.
//!
//! The Pi has no disk of its own yet, so the settings come from the card's
//! cmdline.txt, which the firmware hands over:
//!
//!   bee.hive=ADDRESS[:PORT] bee.name=NAME bee.key=KEY [bee.control=on]
//!
//! Without them there is no link. Without `bee.control=on` (or `beehive
//! control on`, typed at the Pi itself) the link is up but every request
//! from the PC is refused: running commands from afar is something the
//! owner of the card switches on.
//!
//! There are no threads here: `poll` (called from the network's `poll`)
//! moves the link one step and never waits.

extern crate alloc;

use crate::json::{self, Obj, Object};
use crate::mmio::Global;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use beenet::hive::{self, Key};
use beenet::{Ipv4, Stack, TcpHandle, TcpStatus};

const PROOF_MS: u64 = 10_000;
const PING_EVERY_MS: u64 = 30_000;
const SILENCE_MS: u64 = 75_000;
const RETRY_MS: u64 = 2_000;
const RETRY_MAX_MS: u64 = 60_000;
/// Requests and lines that may wait; more are dropped.
const MAX_REQUESTS: usize = 8;
const MAX_OUTGOING: usize = 512;
/// Text per message.
pub const TEXT_PIECE: usize = 1500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub host: Ipv4,
    pub port: u16,
    pub name: String,
    pub key: Key,
    pub control: bool,
}

impl Settings {
    /// From the kernel command line. None: not there, or not complete.
    pub fn parse(line: &str) -> Option<Settings> {
        let host = crate::dtb::setting(line, "bee.hive")?;
        let (host, port) = match host.split_once(':') {
            Some((host, port)) => (host, port.parse().ok().filter(|p| *p != 0)?),
            None => (host, hive::DEFAULT_PORT),
        };
        let name = crate::dtb::setting(line, "bee.name").filter(|n| hive::valid_name(n))?;
        Some(Settings {
            host: Ipv4::parse(host)?,
            port,
            name: name.into(),
            key: hive::key_bytes(crate::dtb::setting(line, "bee.key")?)?,
            control: crate::dtb::setting(line, "bee.control") == Some("on"),
        })
    }
}

enum Phase {
    /// Not connected; try (again) at this time.
    Waiting(u64),
    Connecting(TcpHandle, u64),
    /// Our hello is out: waiting for the challenge.
    Challenge(TcpHandle, String, u64),
    /// Our proof is out: waiting for beehive's.
    Welcome(TcpHandle, String, String, u64),
    Up { stream: TcpHandle, key: [u8; 32], sent: u64, received: u64, heard: u64, pinged: u64 },
}

struct Link {
    settings: Settings,
    phase: Phase,
    retry: u64,
    /// Received bytes that are not a whole line yet.
    pending: Vec<u8>,
    /// Bytes of a sealed line the connection has not taken yet.
    unsent: Vec<u8>,
    outgoing: VecDeque<String>,
    requests: VecDeque<Object>,
    problem: &'static str,
    connections: u32,
    runs: u32,
}

static LINK: Global<Option<Link>> = Global::new(None);

pub fn init(bootargs: &str) {
    if let Some(settings) = Settings::parse(bootargs) {
        *LINK.get() = Some(Link {
            settings,
            phase: Phase::Waiting(0),
            retry: RETRY_MS,
            pending: Vec::new(),
            unsent: Vec::new(),
            outgoing: VecDeque::new(),
            requests: VecDeque::new(),
            problem: "",
            connections: 0,
            runs: 0,
        });
    }
}

/// A whole line from `pending`, without its line end. Err: too long.
pub fn take_line(pending: &mut Vec<u8>) -> Result<Option<String>, ()> {
    match pending.iter().position(|b| *b == b'\n') {
        Some(end) if end <= hive::MAX_LINE => {
            let line = String::from_utf8_lossy(&pending[..end]).trim_end_matches('\r').into();
            pending.drain(..=end);
            Ok(Some(line))
        }
        Some(_) => Err(()),
        None if pending.len() > hive::MAX_LINE => Err(()),
        None => Ok(None),
    }
}

/// `text` in pieces of at most `TEXT_PIECE` bytes, cut between characters.
pub fn pieces(text: &str) -> Vec<&str> {
    let (mut list, mut at) = (Vec::new(), 0);
    while at < text.len() {
        let mut end = (at + TEXT_PIECE).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        list.push(&text[at..end]);
        at = end;
    }
    list
}

impl Link {
    fn drop_connection(&mut self, stack: &mut Stack, stream: TcpHandle, now: u64, why: &'static str) {
        stack.tcp_release(stream, now);
        self.problem = why;
        self.pending.clear();
        self.unsent.clear();
        self.outgoing.clear();
        self.requests.clear();
        self.phase = Phase::Waiting(now + self.retry);
        self.retry = (self.retry * 2).min(RETRY_MAX_MS);
    }

    /// Read what arrived. Err: the connection is over.
    fn fill(&mut self, stack: &mut Stack, stream: TcpHandle, now: u64) -> Result<(), &'static str> {
        let mut buffer = [0u8; 1024];
        while self.pending.len() <= hive::MAX_LINE {
            match stack.tcp_recv(stream, &mut buffer, now) {
                Ok(0) => break,
                Ok(n) => self.pending.extend_from_slice(&buffer[..n]),
                Err(_) => return Err("beehive closed the connection"),
            }
        }
        Ok(())
    }

    fn write(&mut self, stack: &mut Stack, stream: TcpHandle, now: u64) -> Result<(), &'static str> {
        while !self.unsent.is_empty() {
            match stack.tcp_send(stream, &self.unsent, now) {
                Ok(0) => break,
                Ok(n) => drop(self.unsent.drain(..n)),
                Err(_) => return Err("the connection broke"),
            }
        }
        Ok(())
    }

    fn step(&mut self, stack: &mut Stack, now: u64) {
        match core::mem::replace(&mut self.phase, Phase::Waiting(now)) {
            Phase::Waiting(until) => {
                self.phase = Phase::Waiting(until);
                if now < until || stack.config().is_none() {
                    return;
                }
                match stack.tcp_connect(self.settings.host, self.settings.port, now) {
                    Ok(stream) => self.phase = Phase::Connecting(stream, now + PROOF_MS),
                    Err(_) => self.phase = Phase::Waiting(now + self.retry),
                }
            }
            Phase::Connecting(stream, deadline) => match stack.tcp_status(stream) {
                Ok(TcpStatus::Open) => {
                    let ours = hive::hex(&crate::board::random());
                    let hello = Obj::new()
                        .str("type", "hello")
                        .str("name", &self.settings.name)
                        .str("nonce", &ours)
                        .str("version", env!("BEECODERS_VERSION"))
                        .str("build", concat!("pi", env!("BEECODERS_PI_BUILD")))
                        .finish();
                    self.unsent = format!("{hello}\n").into_bytes();
                    self.phase = Phase::Challenge(stream, ours, deadline);
                }
                Ok(TcpStatus::Connecting) if now < deadline => self.phase = Phase::Connecting(stream, deadline),
                _ => self.drop_connection(stack, stream, now, "beehive is not reachable"),
            },
            Phase::Challenge(stream, ours, deadline) => {
                let line = self.write(stack, stream, now).and_then(|_| self.fill(stack, stream, now)).map(|_| take_line(&mut self.pending));
                match line {
                    Ok(Ok(None)) if now < deadline => self.phase = Phase::Challenge(stream, ours, deadline),
                    Ok(Ok(Some(line))) => {
                        let theirs = json::parse(&line)
                            .filter(|m| m.str("type") == Some("challenge"))
                            .and_then(|m| m.str("nonce").filter(|n| hive::valid_nonce(n)).map(String::from));
                        let Some(theirs) = theirs else {
                            return self.drop_connection(stack, stream, now, "the other side is not beehive");
                        };
                        let proof = hive::proof(&self.settings.key, "os", &ours, &theirs);
                        self.unsent = format!("{}\n", Obj::new().str("type", "auth").str("mac", &proof).finish()).into_bytes();
                        self.phase = Phase::Welcome(stream, ours, theirs, deadline);
                    }
                    _ => self.drop_connection(stack, stream, now, "the other side is not beehive (or it ignores this machine for a minute)"),
                }
            }
            Phase::Welcome(stream, ours, theirs, deadline) => {
                let line = self.write(stack, stream, now).and_then(|_| self.fill(stack, stream, now)).map(|_| take_line(&mut self.pending));
                match line {
                    Ok(Ok(None)) if now < deadline => self.phase = Phase::Welcome(stream, ours, theirs, deadline),
                    Ok(Ok(Some(line))) => {
                        let expected = hive::proof(&self.settings.key, "hive", &theirs, &ours);
                        let genuine = json::parse(&line).is_some_and(|m| {
                            m.str("type") == Some("welcome") && hive::same(m.str("mac").unwrap_or("").as_bytes(), expected.as_bytes())
                        });
                        if !genuine {
                            return self.drop_connection(stack, stream, now, "the other side could not prove it is the paired beehive");
                        }
                        let key = hive::session_key(&self.settings.key, &ours, &theirs);
                        (self.problem, self.retry) = ("", RETRY_MS);
                        self.connections += 1;
                        self.phase = Phase::Up { stream, key, sent: 0, received: 0, heard: now, pinged: now };
                    }
                    _ => self.drop_connection(stack, stream, now, "refused: wrong key or name, or not paired (beehive.py pair NAME)"),
                }
            }
            Phase::Up { stream, key, mut sent, mut received, mut heard, mut pinged } => {
                if now.saturating_sub(pinged) >= PING_EVERY_MS {
                    pinged = now;
                    self.outgoing.push_back(String::from(r#"{"type":"ping"}"#));
                }
                let mut result = if now.saturating_sub(heard) >= SILENCE_MS { Err("beehive stopped answering") } else { Ok(()) };
                // Out: one sealed line after the other, as the connection takes them.
                while result.is_ok() {
                    result = self.write(stack, stream, now);
                    if !self.unsent.is_empty() {
                        break;
                    }
                    let Some(line) = self.outgoing.pop_front() else { break };
                    sent += 1;
                    self.unsent = format!("{}\n", hive::seal(&key, "o", sent, &line)).into_bytes();
                }
                // In: whole lines, each checked.
                if result.is_ok() {
                    result = self.fill(stack, stream, now);
                }
                while result.is_ok() && self.requests.len() < MAX_REQUESTS {
                    match take_line(&mut self.pending) {
                        Ok(None) => break,
                        Err(()) => result = Err("a line that is too long"),
                        Ok(Some(line)) => {
                            received += 1;
                            match hive::unseal(&key, "h", received, &line).and_then(json::parse) {
                                Some(message) => {
                                    heard = now;
                                    if matches!(message.str("type"), Some("run" | "screenshot" | "keys" | "app")) {
                                        self.requests.push_back(message);
                                    }
                                }
                                None => result = Err("a message was not genuine"),
                            }
                        }
                    }
                }
                match result {
                    Ok(()) => self.phase = Phase::Up { stream, key, sent, received, heard, pinged },
                    Err(why) => self.drop_connection(stack, stream, now, why),
                }
            }
        }
    }
}

/// One step of the link. Never waits.
pub fn poll(stack: &mut Stack, now: u64) {
    if let Some(link) = LINK.get().as_mut() {
        link.step(stack, now);
    }
}

/// Has everything that was queued reached beehive (or is there no link)?
pub fn delivered(stack: &Stack) -> bool {
    match LINK.get().as_ref() {
        Some(Link { phase: Phase::Up { stream, .. }, outgoing, unsent, .. }) => {
            outgoing.is_empty() && unsent.is_empty() && stack.tcp_unsent(*stream).map_or(true, |left| left == 0)
        }
        _ => true,
    }
}

/// Queue a message for beehive (dropped when there is no connection, or
/// too much is waiting already).
pub fn send(message: String) {
    if let Some(link) = LINK.get().as_mut() {
        if matches!(link.phase, Phase::Up { .. }) && link.outgoing.len() < MAX_OUTGOING {
            link.outgoing.push_back(message);
        }
    }
}

pub fn reply(kind: &str, rid: &str) -> Obj {
    Obj::new().str("type", kind).str("rid", rid)
}

/// A request from the PC that may be carried out. One that may not (remote
/// control is off) is answered here.
pub fn take_request() -> Option<Object> {
    let link = LINK.get().as_mut()?;
    let request = link.requests.pop_front()?;
    if link.settings.control {
        link.runs += 1;
        return Some(request);
    }
    let kind = if request.str("type") == Some("screenshot") { "shot" } else { "ran" };
    let why = "remote control is switched off on this Pi (bee.control=on in the card's cmdline.txt, or: beehive control on, typed at the Pi)";
    send(reply(kind, request.str("rid").unwrap_or("")).bool("done", true).str("error", why).finish());
    None
}

pub fn set_control(on: bool) -> bool {
    LINK.get().as_mut().map(|link| link.settings.control = on).is_some()
}

pub fn connected() -> bool {
    matches!(LINK.get().as_ref(), Some(Link { phase: Phase::Up { .. }, .. }))
}

/// For the status row: a word, if a link is set up.
pub fn summary() -> &'static str {
    match LINK.get().as_ref() {
        None => "",
        Some(_) if connected() => "beehive: yes",
        Some(_) => "beehive: no",
    }
}

/// For `beehive`. No address: the screen may be photographed and passed on.
pub fn describe() -> String {
    let Some(link) = LINK.get().as_ref() else {
        return String::from(
            "beehive: not set up. In cmdline.txt on the card:\n  bee.hive=ADDRESS[:PORT] bee.name=NAME bee.key=KEY [bee.control=on]\n(the key comes from: beehive.py pair NAME, on the PC)",
        );
    };
    let state = match (&link.phase, link.problem) {
        (Phase::Up { .. }, _) => String::from("connected"),
        (Phase::Waiting(_), "") => String::from("not connected"),
        (Phase::Waiting(_), why) => format!("not connected ({why})"),
        _ => String::from("connecting"),
    };
    format!(
        "beehive: {} as \"{}\"; connected {} times\nremote control: {}; {} requests from the PC",
        state,
        link.settings.name,
        link.connections,
        if link.settings.control { "on" } else { "off (beehive control on)" },
        link.runs
    )
}
