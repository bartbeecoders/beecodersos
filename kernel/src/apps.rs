//! Apps: programs that run in the WebAssembly sandbox (roadmap phase 9).
//!
//! An app is a `.wasm` file. `NAME.wasm` in `/apps` is the command `NAME`;
//! a few small ones are part of the kernel (`BUILT_IN`, made from `apps/` by
//! `tools/build-apps.sh`). The interpreter is `beenet::wasm`; this file is
//! the other half: what an app may ask the OS for. That is all it can do:
//!
//!   bee.print(text, len)            print text
//!   bee.read_line(buffer, size)     a typed (or piped) line; -1: no more
//!   bee.args(buffer, size)          the words after the command's name
//!   bee.time_ms()                   milliseconds since the machine started
//!   bee.exit(code)                  end now
//!   bee.file_read(name, len, buffer, size)    a file of its own: its size (-1: none)
//!   bee.file_write(name, len, data, size)     write one (0: done, -1: refused)
//!   bee.file_remove(name, len)                remove one
//!
//!   bee.show(pixels, width, height)           a picture in its window (0; -1: closed)
//!   bee.key(wait_ms)                          a key typed in its window (0: none; -1: closed)
//!
//!   bee.ui_add(kind, x, y, w, h, text, len, a, b)   a widget in its window: its number (-1: refused)
//!   bee.ui_set(widget, what, value)                 its value, enabled, visible, symbol, secret; the dark theme
//!   bee.ui_get(widget)                              its value
//!   bee.ui_text(widget, text, len)                  other text (a list: other lines)
//!   bee.ui_read(widget, buffer, size)               its text (a list: the chosen line): how long
//!   bee.ui_hint(widget, text, len)                  pale words in a field while it is empty
//!   bee.ui_notice(text, len)                        a few words in a corner of the window, for a moment
//!   bee.ui_tip(widget, text, len)                   a few words shown when the pointer rests on it
//!   bee.ui_picture(widget, pixels, width, height)   the pixels a picture widget shows
//!   bee.ui_ask(title, len, text, len, buttons, len) a question over the form
//!   bee.ui_event(wait_ms)                           what the user did (0: nothing; -1: closed)
//!
//! An app that asks for a `ui_` function builds its window from the
//! widgets of `ui.rs` (buttons, sliders, lists...; the numbers are listed in
//! `appui.rs`) instead of drawing pixels: `ui_event` draws the form, waits,
//! and tells which widget was clicked, changed or chosen.
//!
//! An app that asks for `show` gets a window on the desktop and a thread of
//! its own (`desk::open_app`); the shell goes on. Its picture is `width` x
//! `height` pixels of 0xRRGGBB, scaled to the window whatever its size.
//!
//! An app's files are in a folder of its own, `/apps/data/NAME`: at most
//! `MAX_FILES` of them, `MAX_DATA` each, with plain names (no folders, no
//! `..`), and only for an app run as a command (`run FILE.wasm` gets none:
//! any file could call itself by another app's name). No other files, no
//! network, no hardware. An app has at most `MAX_PAGES` of
//! memory; Ctrl+C stops it, and where nobody can press Ctrl+C (a command
//! sent by beehive, a script from the AI) it gets `MAX_UNATTENDED_MS`.
//! A broken app ends with a message; the kernel carries on.

use crate::input::{self, Key};
use crate::{console, thread, time};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use beenet::wasm::{Host, Instance, Limits, Module, Trap};

/// The apps that come with the kernel: name, what it does, the program.
pub const BUILT_IN: &[(&str, &str, &[u8])] = &[
    ("hello", "says hello (the smallest app)", include_bytes!("apps/hello.wasm")),
    ("primes", "the prime numbers up to N", include_bytes!("apps/primes.wasm")),
    ("guess", "guess the number it thinks of", include_bytes!("apps/guess.wasm")),
    ("mandel", "the Mandelbrot set in characters", include_bytes!("apps/mandel.wasm")),
    ("todo", "a list of things to do, kept on the disk", include_bytes!("apps/todo.wasm")),
    ("life", "cells that live and die, in a window", include_bytes!("apps/life.wasm")),
    ("tasks", "a list of tasks in a window, made of widgets", include_bytes!("apps/tasks.wasm")),
    ("paint", "draw with the mouse, in a window", include_bytes!("apps/paint.wasm")),
    ("memo", "a page of notes in a window, kept in a file", include_bytes!("apps/memo.wasm")),
    ("planets", "the planets in a table to sort, in a window", include_bytes!("apps/planets.wasm")),
];

/// The folder whose `NAME.wasm` files are commands.
pub const FOLDER: &str = "/apps";
/// The largest program file.
pub const MAX_FILE: usize = 1 << 20;
/// An app's memory: at most 8 MiB.
const MAX_PAGES: u32 = 128;
/// The most one `print` shows.
const MAX_PRINT: usize = 64 * 1024;
/// An app's own files: how many, and how large each.
pub const MAX_FILES: usize = 32;
pub const MAX_DATA: usize = 1 << 20;
/// How long an app may run where nobody can stop it.
const MAX_UNATTENDED_MS: u64 = 30_000;

/// Is this a WebAssembly program (by its first bytes)?
pub fn is_app(file: &[u8]) -> bool {
    file.starts_with(b"\0asm")
}

/// May `name` be an app's command name? (So `/apps/NAME.wasm` is one file
/// in that folder, whatever was typed.)
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn built_in(name: &str) -> Option<&'static [u8]> {
    BUILT_IN.iter().find(|(n, _, _)| *n == name).map(|(_, _, file)| *file)
}

struct Os<'a> {
    args: &'a str,
    /// Lines piped into the app, instead of the keyboard.
    piped: Option<VecDeque<String>>,
    /// Keys typed while the app was busy, for its next `read_line`.
    typed: VecDeque<Key>,
    /// May this thread read the keyboard (so: can Ctrl+C stop the app)?
    keys: bool,
    started: u64,
    last_yield: u64,
    /// Was the last thing printed the end of a line?
    pub line_start: bool,
    /// The folder with the app's own files, if it has one.
    folder: Option<String>,
    /// Its window on the desktop, for an app that draws.
    window: Option<usize>,
    /// The widgets in that window, for an app that has some.
    ui: crate::appui::AppUi,
}

/// The largest picture an app may show, each way.
pub const MAX_PICTURE: usize = 1024;

/// A key as an app gets it from `bee.key`: a character is its code; these
/// are the others (as in apps/src/lib.rs).
pub fn key_code(key: Key) -> u32 {
    match key {
        Key::Char(c) => c as u32,
        Key::Enter => 10,
        Key::Backspace => 8,
        Key::Tab => 9,
        Key::Escape => 27,
        Key::Delete => 127,
        Key::Ctrl(c) => c as u32 & 0x1F,
        Key::Left => 0x11_0001,
        Key::Right => 0x11_0002,
        Key::Up => 0x11_0003,
        Key::Down => 0x11_0004,
        Key::Home => 0x11_0005,
        Key::End => 0x11_0006,
        Key::PageUp => 0x11_0007,
        Key::PageDown => 0x11_0008,
        _ => 0,
    }
}

/// May an app call one of its files this? A plain name: no folders.
pub fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The bytes `[at, at + len)` of the app's memory, if it has them.
fn bytes(memory: &mut [u8], at: u64, len: u64) -> Result<&mut [u8], Trap> {
    let (at, len) = (at as u32 as usize, len as u32 as usize);
    at.checked_add(len).and_then(|end| memory.get_mut(at..end)).ok_or(Trap::OutOfBounds)
}

/// Copies `text` into the app's buffer (as much as fits); how much it was.
fn give(memory: &mut [u8], at: u64, size: u64, text: &[u8]) -> Result<Option<u64>, Trap> {
    let buffer = bytes(memory, at, size)?;
    let n = text.len().min(buffer.len());
    buffer[..n].copy_from_slice(&text[..n]);
    Ok(Some(n as u64))
}

const NO: Option<u64> = Some(-1i32 as u32 as u64);

impl Os<'_> {
    /// The path of the app's file whose name is in its memory; `None`: it
    /// has no folder, or that is no name for a file.
    fn file(&self, memory: &mut [u8], at: u64, len: u64) -> Result<Option<String>, Trap> {
        let name = bytes(memory, at, len.min(64))?;
        let name = core::str::from_utf8(name).ok().filter(|name| len <= 64 && valid_file_name(name));
        Ok(self.folder.as_ref().zip(name).map(|(folder, name)| format!("{folder}/{name}")))
    }

    /// Is the app's window still there, and wanted?
    fn window_open(&self) -> bool {
        self.window.is_some_and(console::pane_exists) && !thread::current_session().is_some_and(crate::session::is_closed)
    }

    /// `bee.show`: the picture in the app's memory goes to its window.
    fn show(&self, memory: &mut [u8], at: u64, width: u64, height: u64) -> Result<Option<u64>, Trap> {
        let (width, height) = (width as u32 as usize, height as u32 as usize);
        let Some(window) = self.window.filter(|_| (1..=MAX_PICTURE).contains(&width) && (1..=MAX_PICTURE).contains(&height)) else {
            return Ok(NO);
        };
        let raw = bytes(memory, at, (width * height * 4) as u64)?;
        let mut pixels: Vec<u32> = Vec::new();
        if pixels.try_reserve_exact(width * height).is_err() || !self.window_open() {
            return Ok(NO);
        }
        pixels.extend(raw.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])));
        Ok(if console::pane_pixels(window, width, height, &pixels).is_some() { Some(0) } else { NO })
    }

    /// `bee.ui_event`: draw the app's form if it changed, then wait
    /// (`wait_ms`, 10 s at most) for something to tell the app.
    fn ui_event(&mut self, wait_ms: u64) -> Option<u64> {
        const CLOSED: Option<u64> = Some(u64::MAX);
        let Some(window) = self.window else { return CLOSED };
        if !self.ui.started {
            self.ui.started = console::pane_pointer(window);
        }
        let deadline = time::uptime_ms() + (wait_ms as u32 as u64).min(10_000);
        loop {
            if !self.window_open() {
                return CLOSED;
            }
            // A tip shows when the pointer has rested: the form says when to look again.
            let tip_due = self.ui.form.tick(time::uptime_ms());
            if self.ui.form.take_dirty() {
                let form = &mut self.ui.form;
                if !console::pane_draw(window, |canvas| form.draw(canvas)) {
                    return CLOSED;
                }
            }
            if input::pending() {
                let event = match input::read_key() {
                    Key::Pointer(x, y, down) => self.ui.form.pointer(x as usize, y as usize, down),
                    Key::Resized => {
                        self.ui.form.touch();
                        None
                    }
                    // Esc closes a menu or a question; otherwise it is the app's to act on.
                    Key::Escape if !self.ui.form.popup() => return Some(crate::appui::AppUi::key_code(27)),
                    key => self.ui.form.key(key),
                };
                match event {
                    Some(event) => return Some(crate::appui::AppUi::code(event)),
                    None => continue,
                }
            }
            if time::uptime_ms() >= deadline {
                return Some(0);
            }
            let wake = tip_due.map_or(deadline, |due| due.min(deadline));
            thread::pause(|| input::pending() || time::uptime_ms() >= wake);
        }
    }

    /// The other `bee.ui_*` functions: text comes from the app's memory.
    fn ui_call(&mut self, name: &str, arg: &dyn Fn(usize) -> u64, memory: &mut [u8]) -> Result<Option<u64>, Trap> {
        use crate::appui::MAX_TEXT;
        let text = |memory: &mut [u8], at: u64, len: u64| -> Result<String, Trap> {
            Ok(String::from_utf8_lossy(bytes(memory, at, (len as u32 as u64).min(MAX_TEXT as u64))?).into_owned())
        };
        let id = arg(0) as u32 as usize;
        Ok(match name {
            "ui_add" => {
                let name = text(memory, arg(5), arg(6))?;
                let place = [arg(1) as u32 as u64, arg(2) as u32 as u64, arg(3) as u32 as u64, arg(4) as u32 as u64];
                self.ui.add(arg(0) as u32, place, &name, arg(7) as u32, arg(8) as u32).map_or(NO, |id| Some(id as u64))
            }
            "ui_set" => if self.ui.set(id, arg(1) as u32, arg(2) as u32) { Some(0) } else { NO },
            "ui_get" => Some(self.ui.form.value(id) as u64),
            "ui_text" => {
                let new = text(memory, arg(1), arg(2))?;
                if self.ui.set_text(id, &new) { Some(0) } else { NO }
            }
            "ui_read" => give(memory, arg(1), arg(2), self.ui.text(id).as_bytes())?,
            "ui_tip" => {
                let tip = text(memory, arg(1), arg(2))?;
                if self.ui.set_tip(id, &tip) { Some(0) } else { NO }
            }
            "ui_hint" => {
                let hint = text(memory, arg(1), arg(2))?;
                if self.ui.set_hint(id, &hint) { Some(0) } else { NO }
            }
            "ui_picture" => {
                let (width, height) = (arg(2) as u32 as usize, arg(3) as u32 as usize);
                if width > crate::appui::MAX_PICTURE || height > crate::appui::MAX_PICTURE {
                    return Ok(NO);
                }
                let raw = bytes(memory, arg(1), (width * height * 4) as u64)?;
                if self.ui.set_picture(id, width, height, raw) { Some(0) } else { NO }
            }
            "ui_notice" => {
                let words = text(memory, arg(0), arg(1))?;
                self.ui.form.notice(&words);
                Some(0)
            }
            "ui_ask" => {
                let (title, body, buttons) = (text(memory, arg(0), arg(1))?, text(memory, arg(2), arg(3))?, text(memory, arg(4), arg(5))?);
                self.ui.ask(&title, &body, &buttons);
                Some(0)
            }
            _ => return Err(Trap::Host("it asks for something this OS does not offer")),
        })
    }

    /// `bee.key`: the next key typed in the app's window, waiting for it
    /// `wait_ms` at most (10 s at most).
    fn key(&mut self, wait_ms: u64) -> Option<u64> {
        if self.window.is_none() {
            return NO;
        }
        let deadline = time::uptime_ms() + (wait_ms as u32 as u64).min(10_000);
        loop {
            if !self.window_open() {
                return NO;
            }
            if input::pending() {
                match key_code(input::read_key()) {
                    0 => continue, // a key that means nothing to an app (the window was resized, a click)
                    code => return Some(code as u64),
                }
            }
            if time::uptime_ms() >= deadline {
                return Some(0);
            }
            thread::pause(|| input::pending() || time::uptime_ms() >= deadline);
        }
    }

    fn file_read(&self, memory: &mut [u8], path: &str, at: u64, size: u64) -> Result<Option<u64>, Trap> {
        let buffer = bytes(memory, at, size)?;
        let Some(mut storage) = crate::storage::handle() else { return Ok(NO) };
        let mut fs = storage.fs();
        let length = match fs.metadata(path) {
            Ok(m) if m.kind == beefs::FileKind::File && m.size <= MAX_DATA as u64 => m.size as usize,
            _ => return Ok(NO),
        };
        let n = length.min(buffer.len());
        match fs.read_at(path, 0, &mut buffer[..n]) {
            Ok(read) if read == n => Ok(Some(length as u64)),
            _ => Ok(NO),
        }
    }

    fn file_write(&self, memory: &mut [u8], path: &str, at: u64, size: u64) -> Result<Option<u64>, Trap> {
        if size as u32 as usize > MAX_DATA {
            return Ok(NO);
        }
        let data = bytes(memory, at, size)?;
        let (Some(mut storage), Some(folder)) = (crate::storage::handle(), self.folder.as_ref()) else { return Ok(NO) };
        let mut fs = storage.fs();
        if fs.mkdir_all(folder).is_err() {
            return Ok(NO);
        }
        // A new file only while there is room for one more.
        if !fs.exists(path) && fs.read_dir(folder).map_or(true, |list| list.len() >= MAX_FILES) {
            return Ok(NO);
        }
        Ok(if fs.write_file(path, data).is_ok() { Some(0) } else { NO })
    }

    /// A line from the keyboard; `None`: Ctrl+D on an empty line.
    fn type_line(&mut self) -> Result<Option<String>, Trap> {
        if !self.keys {
            return Ok(None);
        }
        console::flush();
        // The line is shown as the shell shows the one it reads.
        let mark = console::mark();
        let mut line: Vec<char> = Vec::new();
        loop {
            let key = match self.typed.pop_front() {
                Some(key) => key,
                None => input::read_key(),
            };
            let old = line.len();
            match key {
                Key::Enter => {
                    console::end_line(old, old);
                    self.line_start = true;
                    return Ok(Some(line.into_iter().collect()));
                }
                Key::Ctrl('c') => {
                    console::end_line(old, old);
                    self.line_start = true;
                    return Err(Trap::Stopped);
                }
                Key::Ctrl('d') if line.is_empty() => return Ok(None),
                Key::Backspace if !line.is_empty() => {
                    line.pop();
                }
                Key::Char(c) if line.len() < 250 => line.push(c),
                _ => continue,
            }
            console::redraw_line(&mark, &line, old, line.len(), old, true);
        }
    }
}

impl Host for Os<'_> {
    fn call(&mut self, module: &str, name: &str, args: &[u64], memory: &mut [u8]) -> Result<Option<u64>, Trap> {
        if module != "bee" {
            return Err(Trap::Host("it asks for something this OS does not offer"));
        }
        // (A program can declare these with fewer arguments than they take.)
        let arg = |i: usize| args.get(i).copied().unwrap_or(0);
        match name {
            "show" => self.show(memory, arg(0), arg(1), arg(2)),
            "key" => Ok(self.key(arg(0))),
            "ui_event" => Ok(self.ui_event(arg(0))),
            _ if name.starts_with("ui_") => self.ui_call(name, &arg, memory),
            // An app in a window has nowhere to print and nobody to ask.
            "print" if self.window.is_some() => Ok(None),
            "read_line" if self.window.is_some() => Ok(NO),
            "print" => {
                let text = bytes(memory, arg(0), arg(1).min(MAX_PRINT as u64))?;
                // Text only: an app does not get to send control codes to the screen.
                for c in String::from_utf8_lossy(text).chars() {
                    let shown = if c == '\n' || c == '\t' || !c.is_control() { c } else { '.' };
                    crate::print!("{shown}");
                    self.line_start = shown == '\n';
                }
                Ok(None)
            }
            "read_line" => {
                let line = match &mut self.piped {
                    Some(lines) => lines.pop_front(),
                    None => self.type_line()?,
                };
                match line {
                    Some(line) => give(memory, arg(0), arg(1), line.as_bytes()),
                    None => Ok(Some(-1i32 as u32 as u64)),
                }
            }
            "args" => give(memory, arg(0), arg(1), self.args.as_bytes()),
            "time_ms" => Ok(Some(time::uptime_ms())),
            "exit" => Err(Trap::Exit(arg(0) as i32)),
            "file_read" | "file_write" | "file_remove" => {
                let Some(path) = self.file(memory, arg(0), arg(1))? else { return Ok(NO) };
                match name {
                    "file_read" => self.file_read(memory, &path, arg(2), arg(3)),
                    "file_write" => self.file_write(memory, &path, arg(2), arg(3)),
                    _ => {
                        let removed = crate::storage::handle().is_some_and(|mut storage| storage.fs().remove(&path).is_ok());
                        Ok(if removed { Some(0) } else { NO })
                    }
                }
            }
            _ => Err(Trap::Host("it asks for something this OS does not offer")),
        }
    }

    /// Every few thousand instructions: let the other threads run, and see
    /// whether the app must stop.
    fn tick(&mut self) -> bool {
        let now = time::uptime_ms();
        if now != self.last_yield {
            self.last_yield = now;
            thread::yield_now();
        }
        if self.window.is_some() {
            // It runs until it ends or its window is closed; its keys wait for `bee.key`.
            return self.window_open();
        }
        if !self.keys {
            return now - self.started < MAX_UNATTENDED_MS;
        }
        while let Some(key) = input::poll_key() {
            if matches!(key, Key::Ctrl('c')) {
                return false;
            }
            if self.typed.len() < 256 {
                self.typed.push_back(key);
            }
        }
        true
    }
}

/// Is `file` an app this OS can run? `Err`: why not.
pub fn check(name: &str, file: &[u8]) -> Result<(), String> {
    if file.len() > MAX_FILE {
        return Err(format!("{name}: an app is at most {} KiB", MAX_FILE >> 10));
    }
    let module = Module::parse(file).map_err(|trap| format!("{name}: {trap}"))?;
    match module.export("main").or_else(|| module.export("_start")).map(|main| module.signature(main)) {
        Some(Some((0, 0))) => {}
        _ => return Err(format!("{name}: not an app (it has no 'main' without arguments)")),
    }
    // What it asks for must be something this OS offers.
    match module.imports().iter().find(|i| i.module != "bee" || !OFFERED.contains(&i.name.as_str())) {
        Some(import) => Err(format!("{name}: it asks for '{}.{}', which this OS does not offer", import.module, import.name)),
        None => Ok(()),
    }
}

/// What an app may import from "bee".
const OFFERED: &[&str] = &["print", "read_line", "args", "time_ms", "exit", "file_read", "file_write", "file_remove", "show", "key", "ui_add", "ui_set", "ui_get", "ui_text", "ui_read", "ui_tip", "ui_hint", "ui_notice", "ui_picture", "ui_ask", "ui_event"];

/// Does this app draw (so: does it run in a window of its own)?
pub fn wants_window(file: &[u8]) -> bool {
    file.len() <= MAX_FILE && Module::parse(file).is_ok_and(|m| m.imports().iter().any(|i| i.module == "bee" && (i.name == "show" || i.name.starts_with("ui_"))))
}

/// Puts an app in `/apps` as the command `name`, after checking that it
/// is one. Gives what to tell whoever sent it.
pub fn install(storage: &mut crate::storage::Storage, name: &str, file: &[u8]) -> Result<String, String> {
    if !valid_name(name) {
        return Err(String::from("an app's name is 1 to 32 letters, digits, - or _"));
    }
    if crate::shell::is_command(name) {
        return Err(format!("{name} is a command of the shell itself: pick another name"));
    }
    check(name, file)?;
    let path = format!("{FOLDER}/{name}.wasm");
    let mut fs = storage.fs();
    fs.mkdir_all(FOLDER).and_then(|()| fs.write_file(&path, file)).map_err(|e| format!("{path}: {e}"))?;
    Ok(format!("{name} is installed ({} bytes): type {name} to run it, rm {path} to remove it", file.len()))
}

/// Runs the app `file` (shown as `name` in messages) with `args`; `piped`
/// is what a pipe feeds it. `own_files`: it is the command `name`, and has
/// the folder that goes with it. `Err`: why it did not end well.
pub fn run(name: &str, file: &[u8], args: &str, piped: Option<String>, own_files: bool) -> Result<(), String> {
    run_with(name, file, args, piped, own_files, None)
}

/// The thread of an app's window (`desk::open_app`): runs it there. If it
/// ends badly, the window says why until a key is pressed.
pub fn run_in_window(window: usize, name: &str, file: &[u8], args: &str, own_files: bool) {
    if let Err(why) = run_with(name, file, args, None, own_files, Some(window)) {
        if console::pane_exists(window) && !thread::current_session().is_some_and(crate::session::is_closed) {
            console::pane_write(window, &format!("\n {why}\n\n (any key closes this window)\n"));
            loop {
                match input::read_key() {
                    Key::Resized => {}
                    _ => break,
                }
            }
        }
    }
}

fn run_with(name: &str, file: &[u8], args: &str, piped: Option<String>, own_files: bool, window: Option<usize>) -> Result<(), String> {
    if file.len() > MAX_FILE {
        return Err(format!("{name}: an app is at most {} KiB", MAX_FILE >> 10));
    }
    let module = Module::parse(file).map_err(|trap| format!("{name}: {trap}"))?;
    let Some(main) = module.export("main").or_else(|| module.export("_start")) else {
        return Err(format!("{name}: not an app (it has no 'main')"));
    };
    if module.signature(main) != Some((0, 0)) {
        return Err(format!("{name}: not an app (its 'main' takes or gives something)"));
    }
    let limits = Limits { pages: MAX_PAGES, ..Limits::default() };
    let mut instance = Instance::new(&module, limits).map_err(|trap| format!("{name}: {trap}"))?;
    let now = time::uptime_ms();
    let mut os = Os {
        args,
        piped: piped.map(|text| text.lines().map(String::from).collect()),
        typed: VecDeque::new(),
        keys: thread::on_console() || thread::current_session().is_some(),
        started: now,
        last_yield: now,
        line_start: true,
        folder: (own_files && valid_name(name)).then(|| format!("{FOLDER}/data/{name}")),
        window,
        ui: crate::appui::AppUi::new(),
    };
    let result = instance.start(&mut os).and_then(|()| instance.invoke(main, &[], &mut os));
    if !os.line_start && window.is_none() {
        crate::println!();
    }
    match result {
        Ok(_) | Err(Trap::Exit(0)) => Ok(()),
        // Its window was closed: that is how such an app ends.
        Err(Trap::Stopped) if window.is_some() => Ok(()),
        Err(Trap::Stopped) if !os.keys => Err(format!("{name}: stopped after {} seconds", MAX_UNATTENDED_MS / 1000)),
        Err(Trap::Stopped) => Err(format!("{name}: stopped")),
        Err(Trap::Exit(code)) => Err(format!("{name}: ended with code {code}")),
        Err(trap) => Err(format!("{name}: stopped: {trap}")),
    }
}
