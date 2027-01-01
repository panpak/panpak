// SPDX-License-Identifier: MIT OR Apache-2.0
//! The channel of the window of Panpak: how it asks `panpak`, which is outside its view (PANPAK-FORMAT.md §9.11). Only the start that `panpakapp::is_ours` knows gets one: a socket
//! pair with no name, whose one end the window inherits. What the window writes is read by a process with no rights (`main_reader`, confined like the receiver), which passes on
//! only lines that are requests (`panpak_core::window`). The outer stub reads them again and runs the `panpak` of the store. It never reads what the window wrote.
use crate::{opener, receiver};
use anyhow::{ensure, Context, Result};
use panpak_core::i18n::tr;
use panpak_core::window::{Request, MAX_LINE, START_LOCK};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::{fs::OpenOptionsExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The argument that makes the stub the reader.
pub const FLAG: &str = "--panpak-window-reader";

/// Lines that are not requests, after which the channel ends: a window that is in order writes none.
const MAX_BAD: u32 = 3;
/// Commands that run at the same time. The window asks for a few.
const MAX_LIVE: usize = 8;
/// The longest document that is passed on: a list of a thousand apps is about 2 MiB.
const MAX_DOCUMENT: u64 = 4 << 20;
/// A command that only reads is ended after this time.
const READ_SECONDS: u32 = 60;
/// How long the window may leave an answer unread.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Apps that the windows of this person may open in a minute.
const STARTS: usize = 10;
/// The page of Panpak opens once in this time.
const LINK_EVERY: Duration = Duration::from_secs(3);

/// The process that reads the window: 0 is the end of the window, an error is a window that does not write requests.
pub fn main_reader() -> Result<()> {
    // SAFETY: the parent put these two descriptors here, and this process owns them.
    let (window, actor) = unsafe {
        (
            UnixStream::from_raw_fd(receiver::LISTEN_FD),
            UnixStream::from_raw_fd(receiver::ACTOR_FD),
        )
    };
    receiver::confine()?;
    read_requests(window, actor)
}

/// A line without its end; `None` for the end of the stream, an error or a longer line. Nobody can make this process keep more than `MAX_LINE`.
fn next_line(from: &mut impl BufRead) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    from.take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut line)
        .ok()?;
    (line.pop() == Some(b'\n')).then_some(line)
}

fn read_requests(window: impl Read, mut actor: impl Write) -> Result<()> {
    let mut lines = BufReader::new(window);
    let mut bad = 0;
    while !lines.fill_buf()?.is_empty() {
        let mut line = next_line(&mut lines).context("a line that is too long, or has no end")?;
        if Request::parse(&line).is_some() {
            line.push(b'\n');
            actor.write_all(&line)?;
        } else {
            bad += 1;
            ensure!(bad < MAX_BAD, "too many lines that are not requests");
        }
    }
    Ok(())
}

/// The channel: the end of the window, to be inherited by the view, and ours.
pub struct Channel {
    theirs: OwnedFd,
    /// `None` for the window of a question: `panpak` has the other end.
    mine: Option<UnixStream>,
}

impl Channel {
    pub fn new() -> Result<Channel> {
        let (theirs, mine) = UnixStream::pair()?;
        Ok(Channel {
            theirs: theirs.into(),
            mine: Some(mine),
        })
    }

    /// The end that `panpak` left at descriptor 3 for the window of a question.
    pub fn of_a_question() -> Result<Channel> {
        // SAFETY: `panpak` put it there for this process, and nothing else here owns it. A number that is not open is an error of fcntl.
        let theirs = unsafe {
            ensure!(
                libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC) == 0,
                "the channel of the question is not there"
            );
            OwnedFd::from_raw_fd(3)
        };
        Ok(Channel { theirs, mine: None })
    }

    pub fn fd(&self) -> i32 {
        self.theirs.as_raw_fd()
    }

    /// Only this program inherits it. To be dropped after the start: the channel ends when the window has the last copy and closes it.
    pub fn give(&self, cmd: &mut Command) {
        let fd = self.fd();
        // SAFETY: the closure calls only fcntl (async-signal-safe).
        unsafe {
            cmd.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            })
        };
    }

    /// Starts the reader and answers from now on. Called in the scope of the app, by the main thread: the reader ends with the thread that started it. `store` is the one of this
    /// app, `runtime` the runtime folder of the person, where the limits are kept.
    pub fn serve(&self, store: &Path, runtime: &Path) -> Result<()> {
        let Some(mine) = &self.mine else {
            return Ok(());
        };
        let (from_reader, of_reader) = UnixStream::pair()?;
        let (w, a) = (mine.as_raw_fd(), of_reader.as_raw_fd());
        let mut cmd = Command::new(std::env::current_exe().context("path of the stub")?);
        cmd.arg(FLAG)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        // SAFETY: the closure calls only fcntl, dup2 and close_range (async-signal-safe).
        unsafe { cmd.pre_exec(move || opener::place_fds(w, a)) };
        let reader = cmd.spawn().context("start the reader of the window")?;
        mine.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let actor = Arc::new(Actor {
            out: Mutex::new(mine.try_clone()?),
            store: store.to_path_buf(),
            limits: runtime.join("panpak-window"),
            live: AtomicUsize::new(0),
            opener: None,
            linked: Mutex::new(None),
            checking: Mutex::new(Vec::new()),
        });
        std::thread::Builder::new()
            .name("window".into())
            .spawn(move || actor.run(from_reader, reader))?;
        Ok(())
    }
}

struct Actor {
    out: Mutex<UnixStream>,
    store: PathBuf,
    limits: PathBuf,
    live: AtomicUsize,
    /// What opens a page in the browser, for the tests; else the `xdg-open` of the system, looked for at the click.
    opener: Option<PathBuf>,
    /// Where a `cancel` goes: every `check` of this window that did not end, the ones that `panpak` is about to refuse too.
    checking: Mutex<Vec<(u32, ChildStdin)>>,
    /// When a page was opened last.
    linked: Mutex<Option<Instant>>,
}

impl Actor {
    fn run(self: Arc<Self>, requests: UnixStream, mut reader: Child) {
        let mut requests = BufReader::new(requests);
        // Read again, with the same limit: the reader is the process that a hostile window would try to take.
        while let Some(r) = next_line(&mut requests).as_deref().and_then(Request::parse) {
            self.clone().act(r);
        }
        // The window sees the end of the channel; an update that began goes on.
        if let Ok(out) = self.out.lock() {
            let _ = out.shutdown(std::net::Shutdown::Both);
        }
        let _ = reader.kill();
        let _ = reader.wait();
    }

    /// A line of the answer to `number`; an empty one is its end. One that the window does not take ends the channel.
    fn say(&self, number: u32, line: &str) {
        let Ok(mut out) = self.out.lock() else { return };
        let line = format!("{number} {line}\n");
        if out.write_all(line.as_bytes()).is_err() {
            let _ = out.shutdown(std::net::Shutdown::Both);
        }
    }

    fn busy(&self, number: u32) {
        let text = tr(panpak_core::messages::WINDOW_WAIT);
        self.say(number, &refusal("busy", &text));
        self.say(number, "");
    }

    fn act(self: Arc<Self>, r: Request) {
        // Only this thread adds.
        if self.live.load(SeqCst) >= MAX_LIVE {
            return self.busy(r.number);
        }
        self.live.fetch_add(1, SeqCst);
        let of = self.clone();
        let number = r.number;
        let work = std::thread::Builder::new().spawn(move || {
            let done = match r.address() {
                Some(address) => {
                    of.open_page(address);
                    Ok(())
                }
                None if r.ask == "cancel" => {
                    of.cancel();
                    Ok(())
                }
                None => of.command(&r),
            };
            if let Err(e) = done {
                let why = panpak_core::err_text(&e);
                // Not `eprintln!`: it stops the thread when nobody reads, and the place of this request would never come back.
                let _ = writeln!(
                    std::io::stderr(),
                    "panpak: the window asked {}: {why}",
                    r.ask
                );
            }
            of.say(r.number, "");
            of.live.fetch_sub(1, SeqCst);
        });
        if work.is_err() {
            self.live.fetch_sub(1, SeqCst);
            self.busy(number);
        }
    }

    /// Whether a page or a folder may open now: one in `LINK_EVERY`.
    fn may_open(&self) -> bool {
        // Let go before it opens: a browser can take longer than `LINK_EVERY` to start, and the requests that waited would each open one more.
        let Ok(mut linked) = self.linked.lock() else {
            return false;
        };
        let may = linked.is_none_or(|t| t.elapsed() >= LINK_EVERY);
        if may {
            *linked = Some(Instant::now());
        }
        may
    }

    fn open_page(&self, address: &str) {
        if !self.may_open() {
            return;
        }
        let system = || panpak_core::hostprog::find("xdg-open");
        if let Some(program) = self.opener.clone().or_else(system) {
            let _ = opener::SystemXdgOpen::new(program).open_unless(address, false);
        }
    }

    /// `panpak` says itself how the search ended: this only passes the word on.
    fn cancel(&self) {
        if let Ok(mut c) = self.checking.lock() {
            for (_, c) in c.iter_mut() {
                let _ = c.write_all(b"cancel\n");
            }
        }
    }

    /// Runs the `panpak` of the store and passes on the lines that it writes.
    fn command(&self, r: &Request) -> Result<()> {
        let Some(args) = r.args() else { return Ok(()) };
        let lock = match (r.ask, &r.what) {
            ("start", Some(id)) => match may_start(&self.store, &self.limits, id)? {
                May::Start(lock) => lock,
                no => {
                    let text = tr(panpak_core::messages::WINDOW_WAIT);
                    let class = if matches!(no, May::Opening) {
                        "opening"
                    } else {
                        "busy"
                    };
                    self.say(r.number, &refusal(class, &text));
                    return Ok(());
                }
            },
            ("check", Some(id)) if !may_check(&self.store, &self.limits, id)? => {
                let text = tr(panpak_core::messages::WINDOW_CHECKED);
                self.say(r.number, &refusal("busy", &text));
                return Ok(());
            }
            ("show-documents", _) if !self.may_open() => {
                let text = tr(panpak_core::messages::WINDOW_WAIT);
                self.say(r.number, &refusal("busy", &text));
                return Ok(());
            }
            _ => None,
        };
        let held = lock.as_ref().map(|l| l.as_raw_fd());
        let checks = r.ask == "check";
        let reads = !["update", "start", "check", "remove"].contains(&r.ask);
        let mut cmd = Command::new(self.store.join("bin/panpak"));
        cmd.args(args)
            .stdin(if checks {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if held.is_some() {
            cmd.env(START_LOCK, "3");
        }
        if r.ask == "show-documents" {
            opener::give_data_dirs(&mut cmd);
        }
        // A session of its own: an update that began ends its work when the window is closed. An alarm stays through the exec.
        // SAFETY: only async-signal-safe calls.
        unsafe {
            cmd.pre_exec(move || {
                libc::setsid();
                match held {
                    // The same number twice would keep the mark that closes it.
                    Some(3) => _ = libc::fcntl(3, libc::F_SETFD, 0),
                    Some(l) => _ = libc::dup2(l, 3),
                    None => {}
                }
                opener::close_from(3 + u32::from(held.is_some()));
                if reads {
                    libc::alarm(READ_SECONDS);
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn().context("run the panpak of the store")?;
        // From here only the start that was made holds it.
        drop(lock);
        if let (true, Ok(mut c)) = (checks, self.checking.lock()) {
            c.extend(child.stdin.take().map(|i| (r.number, i)));
        }
        let mut out = BufReader::new(child.stdout.take().context("no output")?);
        let (mut line, mut silent) = (String::new(), false);
        loop {
            line.clear();
            match out.by_ref().take(MAX_DOCUMENT).read_line(&mut line) {
                Ok(1..) if line.ends_with('\n') => {
                    silent = ["network", "offline", "busy"]
                        .iter()
                        .any(|c| line.contains(&format!(r#""class":"{c}""#)));
                    self.say(r.number, line.trim_end())
                }
                _ => break,
            }
        }
        // It does not write any more: it ends by itself, or it finds nobody that reads.
        drop(out);
        let _ = child.wait();
        if checks {
            if let Ok(mut c) = self.checking.lock() {
                c.retain(|(n, _)| *n != r.number);
            }
            // One that had no answer, or did not begin because something else was at work, may be tried again soon. Not one whose download was refused, which would begin again.
            if let (Some(id), true) = (&r.what, silent) {
                // (Of an app that is not installed there is no file, and none is made.)
                if self.limits.join(format!("check-{id}")).exists() {
                    let _ = checked(&self.limits, id, CHECK_EVERY - 10);
                }
            }
        }
        Ok(())
    }
}

/// `class`: `busy`, or `opening` for an app whose start is not done, which the window says with its name.
fn refusal(class: &str, text: &str) -> String {
    // The text is ours, of the catalogs: no quote, no backslash.
    let text: String = text.chars().filter(|c| !matches!(c, '"' | '\\')).collect();
    format!(
        r#"{{"panpak_json":1,"panpak":"{}","lang":"{}","error":{{"code":"PANPAK-E2008","class":"{class}","text":"{text}","technical":"PANPAK-E2008: too many requests of the window","retry":true}}}}"#,
        env!("CARGO_PKG_VERSION"),
        panpak_core::i18n::current().map_or("en", |c| c.name)
    )
}

/// The answer to a request to start an app.
enum May {
    Start(Option<File>),
    /// The start before is not done.
    Opening,
    /// Too many starts.
    Later,
}

/// `STARTS` in a minute for all apps, and one at a time for each, whatever the number of windows. `Start` has the lock that the start holds until the app enters its view,
/// its questions included ([`keep_start_lock`]). There is none for an app that is not installed, which `panpak` refuses: an id that somebody made up leaves no file here.
fn may_start(store: &Path, limits: &Path, id: &str) -> Result<May> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(limits)?;
    let open = |name: &str| {
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(limits.join(name))
            .with_context(|| format!("{}/{name}", limits.display()))
    };
    // SAFETY: flock on a descriptor that the file owns.
    let lock = |f: &File, how| unsafe { libc::flock(f.as_raw_fd(), how) } == 0;
    let mut starts = open("starts")?;
    ensure!(lock(&starts, libc::LOCK_EX), "the lock of the starts");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let mut text = Vec::new();
    (&starts).take(4096).read_to_end(&mut text)?;
    // A time that is not of the last minute does not count, nor one that is still to come: the clock was changed.
    let mut last: Vec<u64> = String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|l| l.parse().ok())
        .filter(|t| (now.saturating_sub(59)..=now).contains(t))
        .collect();
    if last.len() >= STARTS {
        return Ok(May::Later);
    }
    let mut app = None;
    if store.join("apps").join(id).join("current").exists() {
        let f = open(&format!("start-{id}"))?;
        if !lock(&f, libc::LOCK_EX | libc::LOCK_NB) {
            return Ok(May::Opening);
        }
        app = Some(f);
    }
    last.push(now);
    let text: String = last.iter().map(|t| format!("{t}\n")).collect();
    std::io::Seek::rewind(&mut starts)?;
    starts.set_len(0)?;
    starts.write_all(text.as_bytes())?;
    Ok(May::Start(app))
}

/// How often, in seconds, the window may look for a new version of the same app: it asks the server of the author, and may download it.
const CHECK_EVERY: u64 = 60;

/// Whether a search may begin now. (That only one is done at a time is seen to by `panpak`.) An app that is not installed leaves no file: `panpak` refuses it.
fn may_check(store: &Path, limits: &Path, id: &str) -> Result<bool> {
    if !store.join("apps").join(id).join("current").exists() {
        return Ok(true);
    }
    // Two requests at once must not both find the minute over.
    let one = limit_file(limits, "checks")?;
    // SAFETY: flock on a descriptor that the file owns.
    let held = unsafe { libc::flock(one.as_raw_fd(), libc::LOCK_EX) } == 0;
    ensure!(held, "the lock of the searches");
    let last =
        std::fs::symlink_metadata(limits.join(format!("check-{id}"))).and_then(|m| m.modified());
    // A time that is still to come is of a clock that was changed.
    let since = last.ok().and_then(|t| t.elapsed().ok());
    if since.is_some_and(|s| s.as_secs() < CHECK_EVERY) {
        return Ok(false);
    }
    checked(limits, id, 0)?;
    Ok(true)
}

/// Keeps when an app was looked for: `ago` seconds before now.
fn checked(limits: &Path, id: &str, ago: u64) -> Result<()> {
    let f = limit_file(limits, &format!("check-{id}"))?;
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(ago))?;
    Ok(())
}

fn limit_file(limits: &Path, name: &str) -> Result<File> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(limits)?;
    Ok(File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(limits.join(name))?)
}

static HELD: Mutex<Option<File>> = Mutex::new(None);

/// In the stub that starts an app: the lock that came from the window through `panpak start`, if one did. No program that this start runs gets it.
pub fn keep_start_lock() {
    let given = panpak_core::window::start_lock_given();
    std::env::remove_var(START_LOCK);
    if given {
        // SAFETY: `panpak start` left the lock at this number and nothing else here owns it.
        let f = unsafe {
            if libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC) != 0 {
                return;
            }
            File::from_raw_fd(3)
        };
        if let Ok(mut h) = HELD.lock() {
            *h = Some(f);
        }
    }
}

/// The app enters its view, or starts outside it: it may be started again. A start that becomes the app, or that ends, loses the lock by itself.
pub fn release_start_lock() {
    if let Ok(mut h) = HELD.lock() {
        *h = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reader_passes_on_requests_and_gives_up_on_a_window_that_writes_others() {
        let read = |text: &str| {
            let mut out = Vec::new();
            let r = read_requests(text.as_bytes(), &mut out);
            (String::from_utf8(out).unwrap(), r.is_ok())
        };
        let ok = "1 1 list\n1 2 icon org.example.app\n";
        assert_eq!(read(ok), (ok.to_string(), true));
        assert_eq!(
            read("1 1 rm\n1 2 list\nx\n1 3 list\n"),
            ("1 2 list\n1 3 list\n".into(), true)
        );
        assert_eq!(
            read("x\nx\n1 2 list\nx\n1 3 list\n"),
            ("1 2 list\n".into(), false)
        );
        // A line with no end, and one that is too long, whatever is in it.
        assert_eq!(read("1 1 list"), (String::new(), false));
        assert!(!read(&format!("1 1 list{}\n1 2 list\n", " ".repeat(MAX_LINE))).1);
    }

    #[test]
    fn a_line_with_no_end_is_not_kept_whoever_writes_it() {
        let mut much = BufReader::new(std::io::repeat(b'x').take(1 << 20));
        assert_eq!(next_line(&mut much), None);
        let left = much.into_inner().limit();
        assert!(left > (1 << 20) - 3 * 8192, "{left} bytes were not read");
        let mut two = BufReader::new(&b"1 1 list\nx"[..]);
        assert_eq!(next_line(&mut two).as_deref(), Some(&b"1 1 list"[..]));
        assert_eq!(next_line(&mut two), None);
    }

    #[test]
    fn of_many_searches_at_once_one_goes_through() {
        let dir = std::env::temp_dir().join(format!("panpak-checks-{}", std::process::id()));
        let (store, limits) = (dir.join("store"), dir.join("limits"));
        let id = "org.example.a";
        std::fs::create_dir_all(store.join("apps").join(id).join("current")).unwrap();
        for _ in 0..50 {
            let gate = std::sync::Barrier::new(8);
            let one = || {
                gate.wait();
                may_check(&store, &limits, id).unwrap()
            };
            let went: Vec<bool> = std::thread::scope(|s| {
                let all: Vec<_> = (0..8).map(|_| s.spawn(one)).collect();
                all.into_iter().map(|t| t.join().unwrap()).collect()
            });
            assert_eq!(went.iter().filter(|w| **w).count(), 1, "{went:?}");
            // The minute is over.
            checked(&limits, id, CHECK_EVERY + 1).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_app_starts_once_at_a_time_and_all_of_them_ten_times_in_a_minute() {
        // A program that another test starts in that moment has the locks too, until it runs.
        if !crate::testutil::alone() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("panpak-window-{}", std::process::id()));
        let (store, limits) = (dir.join("store"), dir.join("limits"));
        for id in ["org.example.a", "org.example.b"] {
            std::fs::create_dir_all(store.join("apps").join(id).join("current")).unwrap();
        }
        let may = |id: &str| may_start(&store, &limits, id).unwrap();
        let goes = |id: &str| matches!(may(id), May::Start(_));
        let later = |id: &str| matches!(may(id), May::Later);
        let files = || std::fs::read_dir(&limits).unwrap().count();
        let first = may("org.example.a");
        assert!(matches!(first, May::Start(Some(_))));
        assert!(matches!(may("org.example.a"), May::Opening));
        assert!(goes("org.example.b"), "another app is not held up");
        drop(first);
        // Not installed: `panpak` says so. It counts, and leaves nothing.
        assert!(matches!(may("org.example.none"), May::Start(None)));
        for _ in 3..STARTS {
            assert!(goes("org.example.a"));
        }
        assert!(later("org.example.a") && later("org.example.b"));
        for n in 0..1000 {
            assert!(later(&format!("org.example.x{n}")));
        }
        assert_eq!(files(), 3, "the count and the two apps");
        // Starts of long ago, of a clock that was wrong, and a file that is not ours any more.
        for text in ["5\n99999999999\n".repeat(20).into_bytes(), vec![0xff; 5000]] {
            std::fs::write(limits.join("starts"), text).unwrap();
            assert!(goes("org.example.a"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_page_of_panpak_opens_at_its_own_address_and_two_requests_open_one() {
        use std::os::unix::fs::PermissionsExt;
        if !crate::testutil::alone() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("panpak-window-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (opener, opened) = (dir.join("xdg-open"), dir.join("opened"));
        // A browser that is slower to start than the time between two pages.
        let slow = LINK_EVERY.as_millis() as f32 / 1000.0 + 0.5;
        let text = format!(
            "#!/bin/sh\necho \"$#\" \"$@\" >> '{}'\nexec sleep {slow}\n",
            opened.display()
        );
        std::fs::write(&opener, text).unwrap();
        std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (mine, window) = UnixStream::pair().unwrap();
        let actor = Arc::new(Actor {
            out: Mutex::new(mine),
            store: dir.join("store"),
            limits: dir.join("limits"),
            live: AtomicUsize::new(0),
            opener: Some(opener),
            linked: Mutex::new(None),
            checking: Mutex::new(Vec::new()),
        });
        let mut answers = BufReader::new(window);
        let mut ask = |numbers: std::ops::Range<u32>| {
            for n in numbers.clone() {
                let line = format!("1 {n} link update");
                actor.clone().act(Request::parse(line.as_bytes()).unwrap());
            }
            for _ in numbers {
                answers.read_line(&mut String::new()).unwrap();
            }
        };
        // Eight at once, as many as a window may ask.
        ask(1..9);
        let once = "1 https://panpak.org/update\n";
        assert_eq!(std::fs::read_to_string(&opened).unwrap(), once);
        // Later it opens again.
        ask(9..10);
        assert_eq!(std::fs::read_to_string(&opened).unwrap(), once.repeat(2));
        // The folder of the files that stayed has the same limit, and a refusal is said.
        *actor.linked.lock().unwrap() = Some(Instant::now());
        actor
            .clone()
            .act(Request::parse(b"1 10 show-documents org.example.app").unwrap());
        let mut refused = String::new();
        answers.read_line(&mut refused).unwrap();
        answers.read_line(&mut String::new()).unwrap();
        assert!(refused.contains(r#""class":"busy""#), "{refused}");
        // The window cannot give an address, nor the name of a page that is not on the list.
        for bad in [
            "https://example.org/",
            "update https://example.org/",
            "Update",
            "",
        ] {
            assert!(
                Request::parse(format!("1 4 link {bad}").as_bytes()).is_none(),
                "{bad}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
