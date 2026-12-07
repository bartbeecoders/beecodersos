//! The `llm` command: the language model that runs inside the OS
//! (crate::llm): fetching a model, loading it, asking, talking.

use super::{error, human_size, Download, Shell};
use crate::editor::Line;
use crate::llm::{self, Session};
use crate::{console, net, smp, time};
use alloc::format;
use alloc::string::String;
use beenet::llm::{tiny, Stop};

const USAGE: &str = "usage: llm [list | install [NAME|URL] | remove NAME | load [NAME] | unload | ask QUESTION | chat | test]";
const NONE_INSTALLED: &str = "no model is installed: 'llm install' fetches one (see llm list)";

impl Shell {
    pub(super) fn llm(&mut self, args: &[&str]) {
        match args {
            [] => self.llm_status(),
            ["list"] => self.llm_list(),
            ["install"] => self.llm_install(llm::CATALOG[0].name),
            ["install", what] => self.llm_install(what),
            ["remove", name] => self.llm_remove(name),
            ["load"] => {
                self.llm_load(None);
            }
            ["load", name] => {
                self.llm_load(Some(name));
            }
            ["unload"] => match (llm::info(), llm::unload()) {
                (None, _) => println!("no model is loaded"),
                (Some(info), true) => println!("unloaded {} ({} of memory free again)", info.name, human_size(info.memory as u64)),
                (Some(_), false) => error("llm: the model is answering in another window"),
            },
            ["ask", words @ ..] if !words.is_empty() => self.llm_ask(&words.join(" ")),
            ["chat"] => self.llm_chat(),
            ["test"] => self.llm_test(),
            _ => error(USAGE),
        }
    }

    fn llm_status(&mut self) {
        let processors = smp::running();
        println!("engine: {} arithmetic on {processors} processor{}", llm::level().name(), if processors == 1 { "" } else { "s" });
        let models = llm::installed(&mut self.storage);
        if models.is_empty() {
            println!("{NONE_INSTALLED}");
        }
        let loaded = llm::info();
        for (name, size) in &models {
            match loaded.as_ref().filter(|l| l.name == *name) {
                Some(l) => println!(
                    "  {name:<10} {:>10}  loaded: {} (looks back {} tokens, {} in use; {} of memory{})",
                    human_size(*size),
                    l.title,
                    l.context,
                    l.used,
                    human_size(l.memory as u64),
                    if l.swapped { ", its file on the swap disk" } else { "" }
                ),
                None => println!("  {name:<10} {:>10}", human_size(*size)),
            }
        }
    }

    fn llm_list(&mut self) {
        let have = llm::installed(&mut self.storage);
        let mark = |name: &str| if have.iter().any(|(n, _)| n == name) { "  (installed)" } else { "" };
        println!("models that 'llm install NAME' fetches from huggingface.co:");
        for o in llm::CATALOG {
            println!("  {:<8} {:>10}  {}{}", o.name, human_size(o.bytes), o.about, mark(o.name));
        }
        println!("  {:<8} {:>10}  the test model that is part of this OS: it has one answer{}", llm::TINY, human_size(tiny::MODEL.len() as u64), mark(llm::TINY));
        println!("another GGUF file of the llama family with Q8_0 weights: llm install URL");
    }

    fn llm_install(&mut self, what: &str) {
        let (name, url, expected) = match (llm::offer(what), what.starts_with("http://") || what.starts_with("https://")) {
            (Some(o), _) => (String::from(o.name), o.url, Some((o.bytes, o.sha256))),
            (None, true) => match llm::name_from_url(what) {
                Some(name) => (name, what, None),
                None => return error("llm install: the address must be that of a .gguf file"),
            },
            (None, false) if what == llm::TINY => (String::from(what), "", None),
            (None, false) => return error(&format!("llm install: no model {what} is known (see llm list)")),
        };
        let path = llm::path(&name);
        if !self.may_change(&path) {
            return;
        }
        if let Err(e) = self.storage.fs().mkdir_all(llm::FOLDER) {
            return error(&format!("{}: {e}", llm::FOLDER));
        }
        if name == llm::TINY && url.is_empty() {
            return match self.storage.fs().write_file(&path, tiny::MODEL) {
                Ok(()) => println!("installed {name} ({}): llm ask QUESTION", human_size(tiny::MODEL.len() as u64)),
                Err(e) => error(&format!("{path}: {e}")),
            };
        }
        let room = self.room_for(&path);
        if let Some((bytes, _)) = expected {
            if room < bytes {
                return error(&format!("llm install: {name} is {}, the disk has {} free", human_size(bytes), human_size(room)));
            }
        }
        match expected {
            Some((bytes, _)) => println!("fetching {name} ({}) from huggingface.co ...", human_size(bytes)),
            None => println!("fetching {name} ..."),
        }
        // Progress: every tenth when the size is known, else every 16 MiB.
        let step = expected.map_or(16 << 20, |(bytes, _)| bytes / 10).max(1);
        let (mut got, mut said) = (0u64, 0u64);
        let mut download = Download::start(&mut self.storage, &path);
        let result = net::http_get(url, room, &mut |data| {
            got += data.len() as u64;
            if got / step > said {
                said = got / step;
                match expected {
                    Some((bytes, _)) => println!("  {}%", (got * 100 / bytes.max(1)).min(100)),
                    None => println!("  {}", human_size(got)),
                }
            }
            // A fast server on a slow disk: the other threads get a turn.
            crate::thread::yield_now();
            download.write(data)
        });
        let trust = match result.and_then(|r| download.finish().map(|()| r)) {
            Ok(r) => r.trust_note(),
            Err(e) if e == "too large" => return error(&format!("llm install: {name} does not fit: the disk has {} free", human_size(room))),
            Err(e) => return error(&format!("llm install: {e}")),
        };
        if let Some((bytes, sha256)) = expected {
            // What arrived must be the file this OS was tried with.
            let sum = self.llm_checksum(&path);
            if got != bytes || sum.as_deref() != Ok(sha256) {
                let _ = self.storage.fs().remove(&path);
                return error("llm install: the file that arrived is not the expected one (its checksum differs): not kept");
            }
            println!("checksum (SHA-256) as expected");
        } else if let Some(note) = trust {
            println!("({note})");
        }
        println!("installed {name} ({}): llm ask QUESTION", human_size(got));
    }

    /// The SHA-256 of a file, in hexadecimal.
    fn llm_checksum(&mut self, path: &str) -> Result<String, String> {
        let mut hash = beenet::sha256::Sha256::new();
        let mut buf = alloc::vec![0u8; 1 << 20];
        let mut at = 0u64;
        loop {
            let got = self.storage.fs().read_at(path, at, &mut buf).map_err(|e| format!("{path}: {e}"))?;
            if got == 0 {
                break;
            }
            hash.update(&buf[..got]);
            at += got as u64;
            crate::thread::yield_now();
        }
        Ok(hash.finish().iter().map(|b| format!("{b:02x}")).collect())
    }

    fn llm_remove(&mut self, name: &str) {
        let path = llm::path(name);
        if !llm::valid_name(name) || !self.storage.fs().exists(&path) {
            return error(&format!("llm remove: no model {name} is installed"));
        }
        if !self.may_change(&path) {
            return;
        }
        if llm::info().is_some_and(|l| l.name == name) && !llm::unload() {
            return error("llm remove: the model is answering in another window");
        }
        match self.storage.fs().remove(&path) {
            Ok(()) => println!("removed {name}"),
            Err(e) => error(&format!("{path}: {e}")),
        }
    }

    /// Load a model: the named one (it becomes the one loaded by default),
    /// or the default one. False (and why, printed): it is not loaded.
    fn llm_load(&mut self, name: Option<&str>) -> bool {
        let chosen = match name {
            Some(name) if llm::valid_name(name) => String::from(name),
            Some(name) => {
                error(&format!("llm load: no model {name} is installed (see llm list)"));
                return false;
            }
            None => match llm::default_model(&mut self.storage) {
                Some(name) => name,
                None => {
                    error(NONE_INSTALLED);
                    return false;
                }
            },
        };
        let start = time::uptime_ms();
        let mut said = false;
        let result = llm::load(&mut self.storage, &chosen, &mut |done, all| {
            // A large model takes a while: say so once.
            if !said && all > 8 << 20 && done < all {
                println!("loading {chosen} ({}) ...", human_size(all));
                console::flush();
                said = true;
            }
            !net::cancelled()
        });
        if let Err(why) = result {
            error(&format!("llm: {why}"));
            return false;
        }
        if name.is_some() {
            let _ = self.storage.fs().write_file(llm::CHOICE, format!("{chosen}\n").as_bytes());
        }
        if let Some(l) = llm::info() {
            let ms = time::uptime_ms() - start;
            let swapped = if l.swapped { ", its file on the swap disk: slower" } else { "" };
            println!("loaded {}: {} (looks back {} tokens; {} of memory{swapped}) in {}.{} s", l.name, l.title, l.context, human_size(l.memory as u64), ms / 1000, ms % 1000 / 100);
        }
        true
    }

    /// The loaded model, taken for a conversation; loads the default one
    /// first if none is. None (and why, printed): there is none to talk to.
    fn llm_session(&mut self) -> Option<Session> {
        if !self.ai_enabled() {
            error("AI is switched off ('ai on' to enable)");
            return None;
        }
        if llm::info().is_none() && !llm::busy() && !self.llm_load(None) {
            return None;
        }
        match llm::open() {
            Ok(session) => Some(session),
            Err(why) => {
                error(&format!("llm: {why}"));
                None
            }
        }
    }

    fn llm_ask(&mut self, question: &str) {
        if let Some(mut session) = self.llm_session() {
            session.forget();
            llm_answer(&mut session, question);
        }
    }

    /// `llm chat`: questions and answers in one conversation, so that the
    /// model knows what was said before.
    fn llm_chat(&mut self) {
        let Some(mut session) = self.llm_session() else { return };
        session.forget();
        println!("talk to the model; an empty line or Ctrl+C ends it, 'new' starts a new conversation");
        loop {
            print!("you> ");
            console::flush();
            let line = match self.editor.read_line() {
                Line::Text(line) => line,
                _ => break,
            };
            match line.trim() {
                "" => break,
                "new" => {
                    session.forget();
                    println!("(a new conversation)");
                }
                question => llm_answer(&mut session, question),
            }
        }
    }

    fn llm_test(&mut self) {
        let mut good = true;
        for (level, result, micros) in llm::self_test() {
            match result {
                Ok(off) => println!("{:<6} ok: the tiny model's scores are the reference's to within {off:.5} ({} ms)", level.name(), micros / 1000),
                Err(why) => {
                    good = false;
                    error(&format!("{:<6} FAILED: {why}", level.name()));
                }
            }
        }
        if good {
            println!("the engine works on this machine ({} arithmetic, {} in use)", llm::level().name(), match smp::running() {
                1 => String::from("1 processor"),
                n => format!("{n} processors"),
            });
        }
    }
}

/// Ask, and print the answer as it comes. Ctrl+C stops it.
fn llm_answer(session: &mut Session, question: &str) {
    let mut wrap = llm::Wrap::new(console::size().0);
    let result = session.ask(
        question,
        &mut |text| {
            print!("{}", wrap.piece(text));
            console::flush();
        },
        &mut net::cancelled,
    );
    if !wrap.at_start() {
        println!();
    }
    let answer = match result {
        Ok(answer) => answer,
        Err(why) => return error(&format!("llm: {why}")),
    };
    if answer.restarted {
        println!("(the conversation was longer than the model can look back: this started a new one)");
    }
    match answer.stop {
        Stop::End => {}
        Stop::Limit => println!("(cut off: an answer is {} tokens at most)", answer.wrote),
        Stop::Full => println!("(the model cannot look back further: the next question starts a new conversation)"),
        Stop::Cancelled => println!("(stopped)"),
    }
    println!(
        "({} tokens read at {} a second, {} written at {} a second)",
        answer.read,
        llm::per_second(answer.read, answer.read_ms),
        answer.wrote,
        llm::per_second(answer.wrote, answer.write_ms)
    );
}
