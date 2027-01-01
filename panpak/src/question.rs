// SPDX-License-Identifier: MIT OR Apache-2.0
//! A question that the person answers in a window of its own (PANPAK-FORMAT.md §9.11): `panpak` starts the Panpak app once more, with folders that the main window does not have, and speaks with it on a
//! socket that nobody else has. For a removal, the channel of the main window can only have it asked.
//!
//! `panpak` sends one line, the question. The window reads it and says `ready`; it is told `show`, says `shown`, and at the end `answer <id> <word>`. It shows itself only when it was told to, so
//! one that is late never appears. Before `shown`, anything else or its end is no answer of the person; after it, it is a no.
use crate::*;
use panpak_core::{i18n::tr, messages as m, ErrorCode};
use serde::Serialize;
use std::{
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{fs::OpenOptionsExt, net::UnixStream, process::CommandExt},
    },
    time::{Duration, Instant},
};

/// How long the window may take to appear.
const TO_APPEAR: Duration = Duration::from_secs(15);
/// How long it may take to go away by itself.
const TO_END: Duration = Duration::from_secs(2);
/// From the second no in a row, nothing is asked for this time.
const PAUSE: u64 = 30;
/// After this time without a question the count begins again.
const FORGET: u64 = 300;
/// The longest line of the window.
const MOST: usize = 200;

/// What the person said: a word of the question, or no. A window that did not appear is neither.
#[derive(Debug, PartialEq, Clone)]
pub enum Answer {
    Said(String),
    No,
    NotShown,
}

/// The turn of a question: one for each person at a time. It keeps how many times in a row the answer was no.
pub struct Turn {
    file: File,
    noes: u64,
}

/// Seconds since the computer was started: nobody sets this clock.
fn now() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a plain call that fills `t`.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) };
    t.tv_sec as u64
}

/// How many noes count at `now`, and whether nothing may be asked yet. `text`: `<noes> <when the last question ended>`.
fn noes(text: &str, now: u64) -> (u64, bool) {
    let mut w = text.split_whitespace().map(|w| w.parse::<u64>().ok());
    let (Some(Some(noes)), Some(Some(last))) = (w.next(), w.next()) else {
        return (0, false);
    };
    let since = now.saturating_sub(last);
    if since >= FORGET {
        return (0, false);
    }
    (noes, noes >= 2 && since < PAUSE)
}

impl Turn {
    pub fn take() -> Result<Turn> {
        let wait = || panpak_core::told(ErrorCode::E2008, tr(m::WINDOW_WAIT));
        let folder = runtime()?.join("panpak-window");
        std::os::unix::fs::DirBuilderExt::mode(fs::DirBuilder::new().recursive(true), 0o700)
            .create(&folder)?;
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(folder.join("questions"))?;
        // SAFETY: flock on a descriptor that the file owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(wait());
        }
        let mut text = String::new();
        (&mut file).take(100).read_to_string(&mut text)?;
        match noes(&text, now()) {
            (_, true) => Err(wait()),
            (noes, false) => Ok(Turn { file, noes }),
        }
    }

    /// Counts the answer: a no is one more, a yes begins again, and a window that did not appear is not of the person.
    fn end(&mut self, answer: &Answer) -> Result<()> {
        use std::os::unix::fs::FileExt;
        self.noes = match answer {
            Answer::Said(_) => 0,
            Answer::No => self.noes + 1,
            Answer::NotShown => return Ok(()),
        };
        self.file.set_len(0)?;
        self.file
            .write_all_at(format!("{} {}\n", self.noes, now()).as_bytes(), 0)?;
        Ok(())
    }
}

fn runtime() -> Result<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("XDG_RUNTIME_DIR is not set")
}

#[derive(Serialize)]
struct Asked<'a, Q: Serialize> {
    panpak_json: u32,
    panpak: &'a str,
    lang: &'a str,
    /// Named by the answer: one to another question is none.
    id: &'a str,
    /// The words that the window may answer, `cancel` besides.
    answers: &'a [&'a str],
    question: Q,
}

/// Asks, and waits as long as the person needs. `answers`: what a yes can be.
pub fn ask(turn: &mut Turn, question: impl Serialize, answers: &[&str]) -> Result<Answer> {
    let mut id = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut id)?;
    let id = panpak_core::hex(&id);
    let line = serde_json::to_string(&Asked {
        panpak_json: json::CONTRACT,
        panpak: env!("CARGO_PKG_VERSION"),
        lang: panpak_core::i18n::current().map_or("en", |c| c.name),
        id: &id,
        answers,
        question,
    })?;
    let (ours, theirs) = UnixStream::pair()?;
    let mut window = start(&theirs)?;
    drop(theirs);
    let answer = talk(&ours, &line, &id, answers);
    let _ = ours.shutdown(std::net::Shutdown::Both);
    end(&mut window);
    if let Err(e) = panpak_core::question::sweep(&runtime()?) {
        eprintln!("panpak: {}", panpak_core::err_text(&e));
    }
    turn.end(&answer)?;
    Ok(answer)
}

/// The installed Panpak app, in a session of its own, with its end of the socket at descriptor 3 and no other of ours.
fn start(theirs: &UnixStream) -> Result<std::process::Child> {
    let store = store_dir()?;
    let current = store
        .join("apps")
        .join(panpak_core::panpakapp::ID)
        .join("current");
    let fd = theirs.as_raw_fd();
    let mut cmd = std::process::Command::new(dsk::stable_stub(&store));
    cmd.arg("run")
        .arg(&current)
        .env(panpak_core::question::ENV, "3")
        .env_remove(panpak_core::window::START_LOCK)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .current_dir(dirs::home_dir().context("no home dir")?);
    // SAFETY: only async-signal-safe calls.
    unsafe {
        cmd.pre_exec(move || {
            libc::setsid();
            // The same number twice would keep the mark that closes it.
            let placed = if fd == 3 {
                libc::fcntl(3, libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, 3)
            };
            if placed < 0
                || libc::syscall(
                    libc::SYS_close_range,
                    4,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn().context("start the window of the question")
}

fn talk(window: &UnixStream, question: &str, id: &str, answers: &[&str]) -> Answer {
    let end = Instant::now() + TO_APPEAR;
    let mut lines = Lines {
        from: window,
        kept: Vec::new(),
    };
    let say = |text: &str| {
        window.set_write_timeout(Some(TO_APPEAR)).is_ok()
            && (&mut &*window)
                .write_all(format!("{text}\n").as_bytes())
                .is_ok()
    };
    if !(say(question)
        && lines.next(Some(end)).as_deref() == Some("ready")
        && say("show")
        && lines.next(Some(end)).as_deref() == Some("shown"))
    {
        return Answer::NotShown;
    }
    json::phase("asked", m::STEP_ASK);
    let said = lines.next(None).unwrap_or_default();
    let word = said
        .strip_prefix("answer ")
        .and_then(|s| s.split_once(' '))
        .filter(|(of, _)| *of == id)
        .map(|(_, word)| word);
    match word.filter(|w| answers.contains(w)) {
        Some(w) => Answer::Said(w.to_string()),
        None => Answer::No,
    }
}

struct Lines<'a> {
    from: &'a UnixStream,
    kept: Vec<u8>,
}

impl Lines<'_> {
    /// The next line without its end; `None` for the end of the window, one that is too long or no text, or no time left.
    fn next(&mut self, until: Option<Instant>) -> Option<String> {
        loop {
            if let Some(at) = self.kept.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.kept.drain(..=at).collect();
                return String::from_utf8(line[..at].to_vec()).ok();
            }
            if self.kept.len() > MOST {
                return None;
            }
            let left = match until {
                None => None,
                Some(end) => Some(
                    end.checked_duration_since(Instant::now())
                        .filter(|d| !d.is_zero())?,
                ),
            };
            self.from.set_read_timeout(left).ok()?;
            let mut some = [0; MOST];
            match self.from.read(&mut some) {
                Ok(0) => return None,
                Ok(n) => self.kept.extend_from_slice(&some[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
}

/// Its channel is closed, so it ends by itself; else it is killed with all that it started. Waited for in both cases.
fn end(window: &mut std::process::Child) {
    let until = Instant::now() + TO_END;
    while Instant::now() < until {
        if !matches!(window.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // SAFETY: the group that `start` made for this child, which was not waited for yet, so the number is still its own.
    unsafe { libc::kill(-(window.id() as i32), libc::SIGKILL) };
    let _ = window.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_no_in_a_row_makes_a_pause_and_time_forgets() {
        assert_eq!(noes("", 1000), (0, false));
        assert_eq!(noes("x y", 1000), (0, false));
        assert_eq!(noes("1 999", 1000), (1, false));
        assert_eq!(noes("2 971", 1000), (2, true));
        assert_eq!(noes("2 970", 1000), (2, false));
        assert_eq!(noes("7 701", 1000), (7, false));
        assert_eq!(noes("7 700", 1000), (0, false));
    }

    /// What `talk` makes of a window that says `lines`, and what the window got.
    fn window(lines: &'static [&'static str]) -> (Answer, String) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let w = std::thread::spawn(move || {
            let mut got = String::new();
            for l in lines {
                (&theirs).write_all(l.as_bytes()).unwrap();
            }
            theirs.shutdown(std::net::Shutdown::Write).unwrap();
            let _ = (&theirs).read_to_string(&mut got);
            got
        });
        let a = talk(&ours, "{}", "aa", &["remove", "remove-data"]);
        drop(ours);
        (a, w.join().unwrap())
    }

    #[test]
    fn only_a_word_of_the_question_is_a_yes() {
        let said = |w: &str| Answer::Said(w.into());
        let shown: &[&str] = &["ready\nshown\nanswer aa remove-data\n"];
        assert_eq!(window(shown), (said("remove-data"), "{}\nshow\n".into()));
        for (lines, answer) in [
            (
                &["ready\n", "shown\n", "answer aa rem", "ove\n"][..],
                said("remove"),
            ),
            // The first answer holds.
            (
                &["ready\nshown\nanswer aa cancel\nanswer aa remove\n"],
                Answer::No,
            ),
            (&["ready\nshown\nanswer bb remove\n"], Answer::No),
            (
                &["ready\nshown\nanswer aa remove --purge-data\n"],
                Answer::No,
            ),
            (&["ready\nshown\nanswer aa remove"], Answer::No),
            (&["ready\nshown\nremove\n"], Answer::No),
            (&["ready\nshown\n"], Answer::No),
            // It never said that it was there: whatever follows is not of a person.
            (&["ready\nanswer aa remove\n"], Answer::NotShown),
            (&["shown\nanswer aa remove\n"], Answer::NotShown),
            (&[], Answer::NotShown),
        ] {
            assert_eq!(window(lines).0, answer, "{lines:?}");
        }
    }
}
