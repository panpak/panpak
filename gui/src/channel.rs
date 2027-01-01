// SPDX-License-Identifier: MIT OR Apache-2.0
//! How the window reaches `panpak` from inside its view: the channel that the runtime gives to the installed window alone (PANPAK-FORMAT.md §9.11, panpak-core/src/window.rs). A request
//! is a line of words, `<contract> <number> <operation> [<app id>] [<offer>]`; each line of the answer starts with its number, and an empty one ends it.
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    os::{fd::FromRawFd, unix::net::UnixStream},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

/// How long the other side may take to say which `panpak` it is, when a request had no answer in time.
const SIGN_OF_LIFE: Duration = Duration::from_secs(5);

/// What the runtime says in `PANPAK_WINDOW`.
pub enum Given {
    /// Not started by a runtime that knows the window: a build that is tried by hand, and the tests.
    Nothing,
    Channel(Arc<Channel>),
    /// This is the window of a question: the other end is a `panpak` that waits for the answer.
    Question(UnixStream),
    /// This start is in protected mode. `by_hand`: the automatic updates are off.
    Old {
        by_hand: bool,
    },
    /// Not the installed window of this Panpak.
    Copy,
}

/// Called before any thread or program is started: the variable goes away, and the programs that the window starts do not get the descriptor.
pub fn given() -> Given {
    let mark = std::env::var_os("PANPAK_WINDOW");
    std::env::remove_var("PANPAK_WINDOW");
    of_mark(mark, std::env::var_os("PANPAK_APP_ID").is_some())
}

/// `packaged`: a runtime started this program, so it never looks for a `panpak` by itself. A runtime from before the channel says nothing of the window. (A build started by hand from a terminal that is a Panpak app counts as one too.)
fn of_mark(mark: Option<std::ffi::OsString>, packaged: bool) -> Given {
    let Some(v) = mark else {
        return if packaged {
            Given::Copy
        } else {
            Given::Nothing
        };
    };
    let text = v.to_str().unwrap_or_default();
    let of_a_question = text.strip_prefix("question:");
    let fd = of_a_question
        .unwrap_or(text)
        .parse::<i32>()
        .ok()
        .filter(|n| *n > 2);
    match fd {
        // SAFETY: the runtime gave this descriptor to this process, and says so once. The copy is closed in every program that is started; the first one ends here.
        Some(n) => match unsafe { UnixStream::from_raw_fd(n) }.try_clone() {
            Ok(s) if of_a_question.is_some() => Given::Question(s),
            Ok(s) => Channel::of(s).map_or(Given::Copy, Given::Channel),
            Err(_) => Given::Copy,
        },
        None if v == "old" => Given::Old { by_hand: false },
        None if v == "old-by-hand" => Given::Old { by_hand: true },
        None => Given::Copy,
    }
}

type Waiting = HashMap<u32, mpsc::Sender<Vec<u8>>>;

pub struct Channel {
    out: Mutex<UnixStream>,
    /// Who waits for which number; `None` when the channel ended.
    waiting: Arc<Mutex<Option<Waiting>>>,
    last: Mutex<u32>,
}

/// Why there is no answer.
#[derive(Debug, PartialEq)]
pub enum No {
    /// The other side is gone, or stopped and answers nothing. Nobody can make the channel again: the window has to be opened again.
    Channel,
    Time,
    /// The answer ended with nothing in it: `panpak` could not be run, or it was stopped.
    Document,
}

impl Channel {
    pub fn of(stream: UnixStream) -> Option<Arc<Channel>> {
        let input = stream.try_clone().ok()?;
        // Requests are a few bytes: they wait only when nobody has read for a long time.
        stream.set_write_timeout(Some(SIGN_OF_LIFE)).ok()?;
        let waiting = Arc::new(Mutex::new(Some(Waiting::new())));
        let of = waiting.clone();
        std::thread::spawn(move || {
            let mut lines = BufReader::new(input);
            let mut line = Vec::new();
            loop {
                line.clear();
                let most = crate::contract::MOST as u64;
                match lines.by_ref().take(most).read_until(b'\n', &mut line) {
                    Ok(1..) if line.pop() == Some(b'\n') => {}
                    _ => break,
                }
                let at = line.iter().position(|b| *b == b' ').unwrap_or(line.len());
                let number = std::str::from_utf8(&line[..at])
                    .ok()
                    .and_then(|n| n.parse().ok());
                let mut held = of.lock().unwrap();
                let (Some(n), Some(all)) = (number, held.as_mut()) else {
                    break;
                };
                let text = line.get(at + 1..).unwrap_or_default();
                if text.is_empty() {
                    all.remove(&n);
                } else if let Some(s) = all.get(&n) {
                    let _ = s.send(text.to_vec());
                }
            }
            // Everybody who waits is told by the end of their sender.
            *of.lock().unwrap() = None;
        });
        Some(Arc::new(Channel {
            out: Mutex::new(stream),
            waiting,
            last: Mutex::new(0),
        }))
    }

    /// Asks, and gives where the lines of the answer come. `words`: the operation and what it takes.
    pub fn send(&self, contract: u32, words: &[&str]) -> Result<mpsc::Receiver<Vec<u8>>, No> {
        let number = {
            let mut last = self.last.lock().unwrap();
            *last += 1;
            *last
        };
        let (send, lines) = mpsc::channel();
        self.waiting
            .lock()
            .unwrap()
            .as_mut()
            .ok_or(No::Channel)?
            .insert(number, send);
        let line = format!("{contract} {number} {}\n", words.join(" "));
        let mut out = self.out.lock().unwrap();
        if out.write_all(line.as_bytes()).is_err() {
            // A part of the line may have left: nothing can follow it.
            let _ = out.shutdown(std::net::Shutdown::Both);
            return Err(No::Channel);
        }
        Ok(lines)
    }

    /// The one document that a command writes, for a page. When it does not come in time the other side is asked for its version: with no answer to that either, it is stopped, not slow.
    pub fn page(&self, contract: u32, words: &[&str], end: Instant) -> Result<Vec<u8>, No> {
        let got = self.document(contract, words, end);
        if got == Err(No::Time) {
            let sign = self.document(contract, &["version"], Instant::now() + SIGN_OF_LIFE);
            if matches!(sign, Err(No::Time | No::Channel)) {
                // What it would still say later has nobody to read it.
                let _ = self.out.lock().unwrap().shutdown(std::net::Shutdown::Both);
                return Err(No::Channel);
            }
        }
        got
    }

    /// The one document that a command writes. One that does not come in time says nothing about the other side: what only adds to a page (a picture, a size) can be slow.
    pub fn document(&self, contract: u32, words: &[&str], end: Instant) -> Result<Vec<u8>, No> {
        let lines = self.send(contract, words)?;
        let left = end.saturating_duration_since(Instant::now());
        lines.recv_timeout(left).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => No::Time,
            _ if self.ended() => No::Channel,
            _ => No::Document,
        })
    }

    /// Whether the other side ended.
    pub fn ended(&self) -> bool {
        self.waiting.lock().unwrap().is_none()
    }

    /// Opens a page of Panpak in the browser. The window names it: it has no way to open an address. It does not wait, so the thread of the window may ask.
    pub fn link(self: &Arc<Self>, name: &'static str) {
        let of = self.clone();
        std::thread::spawn(move || of.send(crate::contract::CONTRACT, &["link", name]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn each_answer_goes_to_who_asked_and_the_end_of_the_channel_to_everybody() {
        let (mine, theirs) = UnixStream::pair().unwrap();
        let c = Channel::of(mine).unwrap();
        let mut asked = BufReader::new(theirs.try_clone().unwrap());
        let mut say = theirs;
        let ask = |words: &'static [&'static str]| {
            let c = c.clone();
            std::thread::spawn(move || c.document(1, words, soon()))
        };
        let mut line = String::new();
        let first = ask(&["list"]);
        asked.read_line(&mut line).unwrap();
        let second = ask(&["icon", "org.example.app"]);
        asked.read_line(&mut line).unwrap();
        assert_eq!(line, "1 1 list\n1 2 icon org.example.app\n");
        // The second is answered first; a number that nobody waits for is nothing.
        say.write_all(b"2 {\"b\": 2}\n9 x\n2 \n1 {}\n1 \n").unwrap();
        assert_eq!(second.join().unwrap().unwrap(), b"{\"b\": 2}");
        assert_eq!(first.join().unwrap().unwrap(), b"{}");
        // No document, no time left, and then nobody there.
        let third = ask(&["list"]);
        asked.read_line(&mut line).unwrap();
        say.write_all(b"3 \n").unwrap();
        assert_eq!(third.join().unwrap(), Err(No::Document));
        // Too slow, but it says which version it is: this request may be tried again.
        let slow = {
            let c = c.clone();
            std::thread::spawn(move || c.page(1, &["list"], Instant::now()))
        };
        line.clear();
        while !line.contains("1 5 version") {
            asked.read_line(&mut line).unwrap();
        }
        say.write_all(b"5 {}\n5 \n").unwrap();
        assert_eq!(slow.join().unwrap(), Err(No::Time));
        let last = ask(&["list"]);
        line.clear();
        while !line.contains("1 6 list") {
            asked.read_line(&mut line).unwrap();
        }
        drop((say, asked));
        assert_eq!(last.join().unwrap(), Err(No::Channel));
        assert_eq!(c.document(1, &["list"], soon()), Err(No::Channel));
    }

    #[test]
    fn a_side_that_is_there_and_answers_nothing_is_gone_for_the_window() {
        let (mine, theirs) = UnixStream::pair().unwrap();
        let c = Channel::of(mine).unwrap();
        // A picture that does not come is no reason to give up.
        assert_eq!(
            c.document(1, &["icon", "a.b"], Instant::now()),
            Err(No::Time)
        );
        let began = Instant::now();
        assert_eq!(c.page(1, &["list"], began), Err(No::Channel));
        assert!(began.elapsed() >= SIGN_OF_LIFE);
        // At once from now on, and the other side sees the end.
        let began = Instant::now();
        assert_eq!(c.document(1, &["list"], soon()), Err(No::Channel));
        assert!(began.elapsed() < SIGN_OF_LIFE);
        let mut all = String::new();
        (&theirs).read_to_string(&mut all).unwrap();
        assert_eq!(all, "1 1 icon a.b\n1 2 list\n1 3 version\n");
    }

    #[test]
    fn the_runtime_says_which_window_this_is() {
        use std::os::fd::{AsRawFd, IntoRawFd};
        let of = |mark: Option<&str>, packaged| of_mark(mark.map(Into::into), packaged);
        assert!(matches!(of(None, false), Given::Nothing));
        // In a package it never looks for a program of its own.
        assert!(matches!(of(None, true), Given::Copy));
        assert!(matches!(
            of(Some("old"), true),
            Given::Old { by_hand: false }
        ));
        assert!(matches!(
            of(Some("old-by-hand"), true),
            Given::Old { by_hand: true }
        ));
        for mark in ["copy", "", "2", "-1", "x"] {
            assert!(matches!(of(Some(mark), true), Given::Copy), "{mark}");
        }
        let (mine, theirs) = UnixStream::pair().unwrap();
        // As the runtime gives it: a child would get this one.
        let given = mine.into_raw_fd();
        // SAFETY: a descriptor of this test.
        unsafe { libc::fcntl(given, libc::F_SETFD, 0) };
        let Given::Channel(c) = of(Some(&given.to_string()), true) else {
            panic!("no channel")
        };
        let kept = c.out.lock().unwrap().as_raw_fd();
        // SAFETY: as above.
        let flags = unsafe { libc::fcntl(kept, libc::F_GETFD) };
        assert_eq!(flags, libc::FD_CLOEXEC);
        c.link("update");
        let mut line = String::new();
        BufReader::new(theirs).read_line(&mut line).unwrap();
        assert_eq!(line, "1 1 link update\n");
    }
}
