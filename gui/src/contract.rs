// SPDX-License-Identifier: MIT OR Apache-2.0
//! The JSON contract of `panpak` (docs/JSON.md), read by the window. Fields that the window does not use are not here: a reader ignores what it does not know.
use crate::channel::{Channel, Given, No};
use serde::Deserialize;
use std::{
    io::{BufRead, BufReader, ErrorKind, Read},
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

pub const CONTRACT: u32 = 1;

/// How long `panpak` may take for a page: a list on a slow disk after the computer was started takes a few seconds.
pub const PATIENCE: Duration = Duration::from_secs(15);

/// The most that is read of what `panpak` writes: a list of a thousand apps is about 2 MiB.
pub const MOST: usize = 16 << 20;

/// The most that the details keep of what `panpak` wrote for people.
const DETAILS: usize = 4000;

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Keyed {
    pub key: String,
    pub text: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Protection {
    pub key: String,
    pub title: String,
    pub text: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Waiting {
    pub kind: String,
    pub text: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Updates {
    pub state: String,
    /// Where the new versions come from; none for an app that the person updates by hand.
    #[serde(default)]
    pub host: Option<String>,
    pub text: String,
    /// The version that waits for the next start of the app; empty when it says no version.
    pub ready: Option<String>,
    /// What `update` takes so that only that version enters.
    pub offer: Option<String>,
    /// There is something to press: the update enters at once, or, for an app that is open and whose version does not start by itself, the next time.
    pub now: bool,
    /// Why an app in protected mode has to be updated.
    pub why: String,
    pub refused: Option<Refused>,
    /// What the author changed since the app was installed here: the address, the key.
    pub changes: Vec<Keyed>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Refused {
    pub code: String,
    pub title: String,
    pub text: String,
    /// Two paragraphs; the second starts with `calm`.
    pub detail: String,
    pub why: String,
    pub calm: String,
}

/// Who made the app, and where its new versions come from (empty for none).
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Made {
    pub text: String,
    pub from: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct FullAccess {
    pub title: String,
    pub text: String,
    pub without: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct State {
    pub key: String,
    pub text: String,
    /// The line below, in smaller words; empty when there is nothing more to say.
    pub note: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    /// What tells the app from another one with its name; none when no other has it.
    #[serde(default)]
    pub apart: Option<String>,
    pub version: String,
    pub version_text: String,
    pub status: String,
    pub problems: Vec<String>,
    pub lines: Vec<Keyed>,
    /// Said in the page only.
    #[serde(default)]
    pub sound: Option<String>,
    pub updates: Updates,
    pub made: Made,
    pub full_access: Option<FullAccess>,
    pub waiting: Vec<Waiting>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct List {
    pub summary: String,
    pub protection: Protection,
    pub apps: Vec<App>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub subjects: Vec<String>,
    #[cfg(test)]
    pub level: Keyed,
    pub icon: String,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub more: String,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Permissions {
    pub protection: State,
    pub can: Vec<Row>,
    pub know: Vec<Know>,
}

/// A line of "Good to know".
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Know {
    pub key: String,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub more: String,
}

#[derive(Deserialize)]
pub struct Size {
    pub text: String,
}

#[derive(Deserialize)]
pub struct Sizes {
    pub app: Size,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Inspected {
    pub app: Option<App>,
    pub permissions: Permissions,
}

#[derive(Deserialize)]
pub struct Icon {
    #[serde(rename = "type")]
    pub kind: String,
    pub data: String,
}

#[derive(Deserialize)]
struct Spoken {
    min: u32,
    max: u32,
}

#[derive(Deserialize)]
struct Version {
    json: Spoken,
    #[serde(default)]
    how_to_update: String,
}

#[derive(Deserialize)]
struct Envelope<T> {
    panpak_json: u32,
    data: Option<T>,
    error: Option<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    text: String,
    #[serde(default)]
    technical: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    retry: bool,
}

/// A line of an operation.
#[derive(Deserialize)]
struct Event {
    event: String,
    #[serde(default)]
    phase: String,
    #[serde(default)]
    documents: bool,
    #[serde(default)]
    result: String,
    #[serde(default)]
    text: String,
}

/// How an operation ended.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// The `result`; empty when nobody said it, and the list has to be read again.
    Result(String),
    Failed(Failure),
    /// The way to `panpak` is gone, or there was none.
    Trouble(Trouble),
    /// A copy of the app is open: the version starts the next time, in the words for the person.
    Staged(String),
}

/// How much of a new version came.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Progress {
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub total: u64,
    /// None for a version that says no number.
    #[serde(default)]
    pub version: Option<String>,
}

/// What a removal says while it goes on.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// The question is being opened, in the words for the person.
    Opens(String),
    /// It is on the screen.
    Asked,
}

/// What is said of an app that was removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Removed {
    pub text: String,
    /// Files of the person stayed, and `panpak` can show them.
    pub documents: bool,
}

/// Why an operation did not do its work, in the words for the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub code: String,
    pub class: String,
    /// Empty for a start.
    pub title: String,
    pub text: String,
    /// The explanation behind a link, or the message of the command line.
    pub detail: String,
    pub retry: bool,
}

/// Why there is nothing to show. `details` is for "Copy the details".
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// There is no `panpak` that can be started.
    Missing { details: String },
    /// It does not speak this version of the contract. `how` is the line that says how it is updated, empty when it does not know.
    Old { how: String, details: String },
    /// This Panpak is in protected mode. Every start of it looks for the version that ends the mode, unless the automatic updates are off (`by_hand`).
    Protected { by_hand: bool },
    /// It took too long, it ended before it could answer, or what it wrote is no answer.
    Silent { details: String },
    /// The way to `panpak` is gone while the window is open: only opening it again makes another.
    Gone { details: String },
    /// This window is not the installed one of this Panpak, so it has no way to `panpak`.
    Copy,
    /// It answered with an error, in the words for the person.
    Said { text: String, details: String },
}

/// What `panpak` wrote, read as the document of `T`. `how`: how this `panpak` is updated.
fn read<T: for<'a> Deserialize<'a>>(out: &[u8], how: &str) -> Result<T, Trouble> {
    let old = |details: String| Trouble::Old {
        how: how.to_string(),
        details,
    };
    let doc: Envelope<T> = match serde_json::from_slice(out) {
        Ok(d) => d,
        // A document, of another form.
        Err(e) if e.is_data() => return Err(old(e.to_string())),
        Err(e) => {
            return Err(Trouble::Silent {
                details: format!("no document: {e}"),
            })
        }
    };
    match (doc.data, doc.error) {
        _ if doc.panpak_json != CONTRACT => {
            Err(old(format!("version {} of the contract", doc.panpak_json)))
        }
        (Some(d), None) => Ok(d),
        (_, Some(e)) => Err(Trouble::Said {
            text: e.text,
            details: e.technical,
        }),
        (None, None) => Err(old("an empty document".into())),
    }
}

/// What `panpak` wrote for people, fit to be pasted in a report: no character that is not seen or that changes how the others are, and the home as `~`: the
/// rules of `own_text` in panpak/src/json.rs.
fn shown(text: &str, home: &str) -> String {
    let hidden = |c: char| {
        (c.is_control() && c != '\n')
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    let clean: String = text.chars().filter(|c| !hidden(*c)).collect();
    if home.len() < 2 {
        return clean;
    }
    let mut parts = clean.split(home);
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        // Only as a whole name: `/home/ann` is not the start of `/home/anna`.
        let longer = p.starts_with(|c: char| c.is_alphanumeric() || "-_".contains(c));
        out.push_str(if longer { home } else { "~" });
        out.push_str(p);
    }
    out
}

/// What was read of a stream so far. The channel closes at its end.
struct Stream {
    read: Arc<Mutex<Vec<u8>>>,
    end: mpsc::Receiver<()>,
}

impl Stream {
    /// Reads to the end, or to the limit, in a thread of its own: a full pipe would stop the program, and one that is held open would stop the window.
    fn of(stream: Option<impl Read + Send + 'static>) -> Stream {
        let (open, end) = mpsc::channel();
        let read = Arc::new(Mutex::new(Vec::new()));
        let into = read.clone();
        std::thread::spawn(move || {
            let _open: mpsc::Sender<()> = open;
            let mut part = [0; 1 << 16];
            let Some(mut s) = stream else { return };
            while let Ok(n @ 1..) = s.read(&mut part) {
                let mut all = into.lock().unwrap();
                all.extend_from_slice(&part[..n]);
                if all.len() >= MOST {
                    break;
                }
            }
        });
        Stream { read, end }
    }

    /// Whether the stream came to its end in this time.
    fn ends_in(&self, time: Duration) -> bool {
        self.end.recv_timeout(time) == Err(mpsc::RecvTimeoutError::Disconnected)
    }

    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.read.lock().unwrap())
    }
}

/// How the window reaches `panpak`.
#[derive(Clone)]
pub enum Way {
    /// It runs it: a window that no runtime started, for the tests and for who works on it.
    Program(PathBuf),
    Channel(Arc<Channel>),
    /// It cannot, and this is why.
    None(Trouble),
}

/// The `panpak` that the window asks.
#[derive(Clone)]
pub struct Panpak {
    pub way: Way,
    pub patience: Duration,
}

impl Panpak {
    /// The channel that the runtime gave. With no runtime, `PANPAK_BIN` or the `panpak` of the `PATH`. Called first of all, see `channel::given`.
    pub fn of_this_computer(given: Given) -> Panpak {
        let way = match given {
            Given::Channel(c) => Way::Channel(c),
            Given::Old { by_hand } => Way::None(Trouble::Protected { by_hand }),
            // (the window of a question never comes here)
            Given::Copy | Given::Question(_) => Way::None(Trouble::Copy),
            Given::Nothing => {
                Way::Program(std::env::var_os("PANPAK_BIN").map_or("panpak".into(), PathBuf::from))
            }
        };
        Panpak {
            way,
            patience: PATIENCE,
        }
    }

    /// Opens a page of Panpak in the browser; false when the window has to do it by itself.
    pub fn link(&self, name: &'static str) -> bool {
        match &self.way {
            Way::Channel(c) => {
                c.link(name);
                true
            }
            _ => false,
        }
    }

    fn end(&self) -> Instant {
        Instant::now() + self.patience
    }

    /// Runs `panpak` with these arguments, each apart, never through a shell, and gives what it wrote on standard output. After `end` it is stopped. It waits, so
    /// it is never called from the thread of the window.
    fn run(&self, args: &[&str], end: Instant) -> Result<Vec<u8>, Trouble> {
        let program = match &self.way {
            Way::Program(p) => p,
            Way::None(why) => return Err(why.clone()),
            Way::Channel(c) => {
                // The version of the contract is a word of its own there.
                let words = args.iter().filter(|a| !a.starts_with("--"));
                let words: Vec<&str> = words.copied().collect();
                let page = ["version", "list", "inspect"].contains(&words[0]);
                let got = match page {
                    true => c.page(CONTRACT, &words, end),
                    false => c.document(CONTRACT, &words, end),
                };
                return got.map_err(|no| {
                    let details = format!("the channel, {}: {no:?}", words.join(" "));
                    match no {
                        No::Channel => Trouble::Gone { details },
                        No::Time | No::Document => Trouble::Silent { details },
                    }
                });
            }
        };
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                let details = format!("{}: {e}", program.display());
                match e.kind() {
                    ErrorKind::NotFound | ErrorKind::PermissionDenied => {
                        Trouble::Missing { details }
                    }
                    // Too many open files, no memory: the program may well be there.
                    _ => Trouble::Silent { details },
                }
            })?;
        let left = || end.saturating_duration_since(Instant::now());
        let (out, err) = (
            Stream::of(child.stdout.take()),
            Stream::of(child.stderr.take()),
        );
        let answered = out.ends_in(left());
        let ended = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if answered && !left().is_zero() => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => break None,
            }
        };
        if ended.is_none() {
            let _ = child.kill();
            // One that the kernel cannot end yet must not hold the window.
            std::thread::spawn(move || child.wait());
        }
        let out = out.take();
        let how = match ended {
            Some(s) if answered && s.signal().is_none() && out.len() < MOST => return Ok(out),
            Some(s) => s.to_string(),
            None => format!("no answer in {} s", self.patience.as_secs_f32()),
        };
        err.ends_in(Duration::from_millis(200));
        let home = std::env::var("HOME").unwrap_or_default();
        let said = shown(&String::from_utf8_lossy(&err.take()), &home);
        let from = said.char_indices().rev().nth(DETAILS).map_or(0, |c| c.0);
        Err(Trouble::Silent {
            details: format!("panpak {}: {how}\n{}", args.join(" "), &said[from..])
                .trim_end()
                .to_string(),
        })
    }

    fn ask<T: for<'a> Deserialize<'a>>(
        &self,
        command: &str,
        args: &[&str],
        how: &str,
        end: Instant,
    ) -> Result<T, Trouble> {
        read(
            &self.run(&[&[command, "--json=1"], args].concat(), end)?,
            how,
        )
    }

    /// Whether this `panpak` speaks the contract of the window, and how it is updated. The form of this one document never changes, so the number in front is
    /// looked at only for an error.
    fn speaks(&self, end: Instant) -> Result<String, Trouble> {
        let out = self.run(&["version", "--json"], end)?;
        let doc = serde_json::from_slice::<Envelope<Version>>(&out).ok();
        // It speaks this version and cannot answer now ("wait a few seconds"): it is not old.
        if let Some(Envelope {
            panpak_json: CONTRACT,
            data: None,
            error: Some(e),
        }) = doc
        {
            return Err(Trouble::Said {
                text: e.text,
                details: e.technical,
            });
        }
        match doc.and_then(|e| e.data) {
            Some(v) if (v.json.min..=v.json.max).contains(&CONTRACT) => Ok(v.how_to_update),
            Some(v) => Err(Trouble::Old {
                how: v.how_to_update,
                details: format!("versions {} to {} of the contract", v.json.min, v.json.max),
            }),
            // From before the contract.
            None => Err(Trouble::Old {
                how: String::new(),
                details: "panpak version --json: no document".into(),
            }),
        }
    }

    /// Everything the first page shows.
    pub fn list(&self) -> Result<List, Trouble> {
        let end = self.end();
        let how = self.speaks(end)?;
        self.ask("list", &[], &how, end)
    }

    pub fn inspect(&self, id: &str) -> Result<Inspected, Trouble> {
        self.ask("inspect", &[id], "", self.end())
    }

    /// Stops the `check` that is being done; what it says at its end tells whether it did.
    pub fn cancel(&self) {
        if let Way::Channel(c) = &self.way {
            let c = c.clone();
            std::thread::spawn(move || c.send(CONTRACT, &["cancel"]).map(|l| l.iter().count()));
        }
    }

    /// `check`: as `operation`, with what comes of the download meanwhile.
    pub fn follow(&self, words: &[&str], mut f: impl FnMut(Progress)) -> End {
        self.lines(words, |line| {
            if let Ok(Envelope {
                data: Some(d @ Progress { total: 1.., .. }),
                ..
            }) = serde_json::from_slice(line)
            {
                f(d);
            }
        })
    }

    /// `start` or `update`: until its last line. `started` says that the app was started, not that it opened: a question of the app may still be on the screen. It goes on when the window is closed.
    pub fn operation(&self, words: &[&str]) -> End {
        self.lines(words, |_| {})
    }

    /// Has `panpak` ask the person whether the app goes, in a window of its own. `Result("unanswered")` is a no.
    pub fn remove(&self, id: &str, mut step: impl FnMut(Step)) -> (End, Removed) {
        let mut removed = Removed::default();
        let end = self.lines(&["remove", id], |line| {
            let doc = serde_json::from_slice::<Envelope<Event>>(line).ok();
            let Some(e) = doc.and_then(|d| d.data) else {
                return;
            };
            match (e.event.as_str(), e.phase.as_str()) {
                ("progress", "ask") => step(Step::Opens(e.text)),
                ("progress", "asked") => step(Step::Asked),
                ("end", _) => {
                    removed = Removed {
                        text: e.text,
                        documents: e.documents,
                    }
                }
                _ => {}
            }
        });
        (end, removed)
    }

    /// Opens the folder of the files that stayed; the sentence when it does not.
    pub fn show_documents(&self, id: &str) -> Result<(), String> {
        #[derive(Deserialize)]
        struct Done {}
        match self.ask::<Done>("show-documents", &[id], "", self.end()) {
            Ok(Done {}) => Ok(()),
            Err(Trouble::Said { text, .. }) => Err(text),
            Err(_) => Err(String::new()),
        }
    }

    fn lines(&self, words: &[&str], mut each: impl FnMut(&[u8])) -> End {
        let mut last = Vec::new();
        match &self.way {
            Way::None(why) => return End::Trouble(why.clone()),
            Way::Channel(c) => {
                let gone = || {
                    End::Trouble(Trouble::Gone {
                        details: format!("the channel, {}", words.join(" ")),
                    })
                };
                let Ok(lines) = c.send(CONTRACT, words) else {
                    return gone();
                };
                lines.iter().for_each(|l| {
                    each(&l);
                    last = l;
                });
                if last.is_empty() && c.ended() {
                    return gone();
                }
            }
            Way::Program(p) => {
                // As the runtime does it: never the command that does not ask.
                let command = if words[0] == "remove" {
                    "ask-remove"
                } else {
                    words[0]
                };
                let args = [&[command, "--json=1"], &words[1..]].concat();
                let out = Command::new(p)
                    .args(args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn();
                match out {
                    Ok(mut child) => {
                        let out = child.stdout.take().into_iter().map(BufReader::new);
                        for l in out.flat_map(|o| o.split(b'\n')).map_while(Result::ok) {
                            each(&l);
                            last = l;
                        }
                        let _ = child.wait();
                    }
                    Err(e) => {
                        return End::Trouble(Trouble::Missing {
                            details: format!("{}: {e}", p.display()),
                        })
                    }
                }
            }
        }
        ended(&last)
    }

    pub fn sizes(&self, id: &str) -> Option<Sizes> {
        self.ask("sizes", &[id], "", self.end()).ok()
    }

    pub fn icon(&self, id: &str) -> Option<Icon> {
        self.ask("icon", &[id], "", self.end()).ok()
    }
}

impl Failure {
    /// Its short sentence. An error of the channel has only the long one.
    pub fn said(&self) -> &str {
        if self.title.is_empty() {
            &self.text
        } else {
            &self.title
        }
    }
}

/// What the last line of an operation says.
fn ended(line: &[u8]) -> End {
    let unknown = End::Result(String::new());
    let Ok(doc) = serde_json::from_slice::<Envelope<Event>>(line) else {
        return unknown;
    };
    match (doc.data, doc.error) {
        (_, Some(e)) => End::Failed(Failure {
            detail: if e.detail.is_empty() {
                e.technical
            } else {
                e.detail
            },
            code: e.code,
            class: e.class,
            title: e.title,
            text: e.text,
            retry: e.retry,
        }),
        (Some(d), None) if d.event == "end" && d.result == "staged" => End::Staged(d.text),
        (Some(d), None) if d.event == "end" => End::Result(d.result),
        _ => unknown,
    }
}

/// Makes a shell script that can be run at once. Another process writes it: a descriptor of ours, open for writing, would go to the programs that other tests start in that moment, and
/// the script could not be run until they have it ("Text file busy").
#[cfg(test)]
pub fn program_file(p: &std::path::Path, text: &str) {
    use std::io::Write;
    // Another file each time: a program that runs cannot be written.
    let _ = std::fs::remove_file(p);
    let mut sh = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(p)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = sh.stdin.take().unwrap();
    write!(to, "#!/bin/sh\n{text}\n").unwrap();
    drop(to);
    assert!(sh.wait().unwrap().success());
}

/// The folder of the examples of the contract, for the tests.
#[cfg(test)]
pub fn examples() -> PathBuf {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../conformance/json").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example(name: &str) -> Vec<u8> {
        std::fs::read(examples().join(format!("{name}.json"))).unwrap()
    }

    #[test]
    fn the_examples_of_the_contract_are_read() {
        let l: List = read(&example("list-it"), "").unwrap();
        assert_eq!(l.apps.len(), 1);
        assert_eq!(l.apps[0].version_text, "Versione 1.0");
        let i: Inspected = read(&example("inspect-app"), "").unwrap();
        assert!(i.app.is_some() && !i.permissions.can.is_empty());
        let i: Inspected = read(&example("inspect-file"), "").unwrap();
        assert!(i.app.is_none());
        let i: Icon = read(&example("icon"), "").unwrap();
        assert_eq!(i.kind, "image/svg+xml");
    }

    /// The example is of a package that asks for a lot (panpak/tests/json.rs): what asks for attention has a name, and a long explanation has the words of its link.
    #[test]
    fn a_permission_has_all_its_words() {
        let i: Inspected = read(&example("inspect-permissions"), "").unwrap();
        assert!(i.permissions.can.len() > 12);
        for r in &i.permissions.can {
            assert!(!r.text.is_empty() && !r.icon.is_empty());
            let attention = r.level.key != "normal";
            assert_eq!(attention, !r.title.is_empty(), "{}", r.text);
            assert!(!attention || r.detail.is_empty() == r.more.is_empty());
        }
    }

    #[test]
    fn an_answer_that_is_no_list_is_told_for_what_it_is() {
        let list = |out: &[u8]| read::<List>(out, "This way.").unwrap_err();
        assert!(matches!(
            list(&example("error-not-installed")),
            Trouble::Said { text, details } if text.contains("not installed") && details.starts_with("PANPAK-E2004")
        ));
        // Another version, a list of another form: it is the panpak that has to be updated, and it said how.
        for old in [&example("error-version")[..], &example("version")] {
            assert!(matches!(list(old), Trouble::Old { how, .. } if how == "This way."));
        }
        for none in [&b"panpak 0.0"[..], b"", b"{\"panpak_json\": 1, "] {
            assert!(matches!(list(none), Trouble::Silent { .. }));
        }
    }

    #[test]
    fn a_panpak_that_is_busy_is_not_an_old_one() {
        let says = |out: &[u8]| {
            let text = String::from_utf8(out.to_vec()).unwrap();
            script("busy", &format!("cat <<'END'\n{text}\nEND"))
                .list()
                .unwrap_err()
        };
        let busy = br#"{"panpak_json":1,"error":{"code":"PANPAK-E2008","class":"busy","text":"Wait.","technical":"too many","retry":true}}"#;
        assert!(matches!(says(busy), Trouble::Said { text, .. } if text == "Wait."));
        assert!(matches!(says(b"panpak 0.0"), Trouble::Old { .. }));
        assert!(matches!(
            says(&example("error-version")),
            Trouble::Old { .. }
        ));
    }

    #[test]
    fn only_a_page_asks_whether_somebody_is_still_there() {
        let asked = |ask: &dyn Fn(&Panpak)| {
            let (mine, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            let c = Channel::of(mine).unwrap();
            ask(&Panpak {
                way: Way::Channel(c.clone()),
                patience: Duration::ZERO,
            });
            theirs.set_nonblocking(true).unwrap();
            let mut all = Vec::new();
            let _ = theirs.read_to_end(&mut all);
            String::from_utf8(all).unwrap()
        };
        let quiet = asked(&|p| assert!(p.icon("a.b").is_none() && p.sizes("a.b").is_none()));
        assert_eq!(quiet, "1 1 icon a.b\n1 2 sizes a.b\n");
        let page = asked(&|p| assert!(matches!(p.inspect("a.b"), Err(Trouble::Gone { .. }))));
        assert_eq!(page, "1 1 inspect a.b\n1 2 version\n");
    }

    #[test]
    fn an_operation_ends_with_what_its_last_line_says() {
        let of = |out: &str| {
            let text = format!("cat <<'END'\n{out}\nEND");
            script("operation", &text).operation(&["update", "a.b", "0:1"])
        };
        let line = |data: &str| format!("{{\"panpak_json\":1,\"data\":{data}}}");
        let step = line("{\"event\":\"progress\",\"phase\":\"apply\"}");
        let end = line("{\"event\":\"end\",\"result\":\"done\",\"text\":\"x\"}");
        assert_eq!(of(&format!("{step}\n{end}")), End::Result("done".into()));
        // Killed on the way, or no document: nothing is known.
        for out in [step.as_str(), "", "x"] {
            assert_eq!(of(out), End::Result(String::new()), "{out}");
        }
        let error = r#"{"panpak_json":1,"error":{"code":"PANPAK-E2008","class":"busy","title":"T","text":"W","technical":"t","retry":true}}"#;
        let End::Failed(f) = of(&format!("{step}\n{error}")) else {
            panic!("not failed")
        };
        assert_eq!(
            (f.title.as_str(), f.detail.as_str(), f.retry),
            ("T", "t", true)
        );
        // Through the channel: the lines as they come, and its end in the middle.
        let (mine, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let p = Panpak {
            way: Way::Channel(Channel::of(mine).unwrap()),
            patience: PATIENCE,
        };
        use std::io::Write;
        let mut say = &theirs;
        let mut asked = std::io::BufReader::new(theirs.try_clone().unwrap());
        let q = p.clone();
        let t = std::thread::spawn(move || q.operation(&["start", "a.b"]));
        std::io::BufRead::read_line(&mut asked, &mut String::new()).unwrap();
        let _ = write!(say, "1 {step}\n1 {end}\n1 \n");
        assert_eq!(t.join().unwrap(), End::Result("done".into()));
        let q = p.clone();
        let t = std::thread::spawn(move || q.operation(&["start", "a.b"]));
        std::io::BufRead::read_line(&mut asked, &mut String::new()).unwrap();
        theirs.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(matches!(
            t.join().unwrap(),
            End::Trouble(Trouble::Gone { .. })
        ));
    }

    #[test]
    fn what_is_copied_can_be_shown() {
        assert_eq!(
            shown(
                "a\u{1b}[1m\u{202e}b\u{61c}\n/home/ann/x /home/anna /home/ann",
                "/home/ann"
            ),
            "a[1mb\n~/x /home/anna ~"
        );
    }

    fn script(name: &str, text: &str) -> Panpak {
        let p = std::env::temp_dir().join(name);
        program_file(&p, text);
        Panpak {
            way: Way::Program(p),
            patience: Duration::from_secs(1),
        }
    }

    #[test]
    fn each_trouble_is_told_apart_in_time() {
        let silent = |p: Panpak, what: &str| {
            let start = Instant::now();
            let t = p.list().unwrap_err();
            assert!(start.elapsed() < Duration::from_secs(3), "{what}");
            assert!(
                matches!(&t, Trouble::Silent { details } if details.contains(what)),
                "{t:?}"
            );
        };
        let none = Panpak {
            way: Way::Program("/nowhere/panpak".into()),
            patience: PATIENCE,
        };
        assert!(
            matches!(none.list(), Err(Trouble::Missing { details }) if details.contains("/nowhere/panpak"))
        );
        // It holds its output open and writes no more, itself or through a program that it started.
        silent(
            script("slow", "echo working >&2; sleep 5 & exec sleep 5"),
            "no answer in 1 s\nworking",
        );
        // It closes its output and does not end.
        silent(
            script("closed", "exec >&-; exec sleep 5"),
            "no answer in 1 s",
        );
        silent(
            script(
                "killed",
                "printf \"$HOME went \\033[1m\\342\\200\\256wrong\" >&2; kill -9 $$",
            ),
            "\n~ went [1mwrong",
        );
        // It writes without end: it is stopped at the limit.
        silent(
            script("much", "exec cat /dev/zero"),
            "panpak version --json: ",
        );
        let version = String::from_utf8(example("version")).unwrap();
        silent(
            script(
                "broken",
                &format!("[ $1 = list ] && exit 101\ncat <<'E'\n{version}\nE"),
            ),
            "no document",
        );
        // From before the contract: no document.
        let p = script("before", "echo 'unknown option' >&2; exit 1");
        assert!(matches!(p.list(), Err(Trouble::Old { how, .. }) if how.is_empty()));
        // Of a later one: the document of `version` is read whatever the number in front.
        let p = script(
            "later",
            r#"echo '{"panpak_json":9,"panpak":"9","lang":"en","data":{"json":{"min":8,"max":9},"features":[],"how_to_update":"This way."}}'"#,
        );
        assert!(matches!(p.list(), Err(Trouble::Old { how, .. }) if how == "This way."));
    }
}
