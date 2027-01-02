// SPDX-License-Identifier: MIT OR Apache-2.0
//! The process in front of the sound server of Panpak for one copy of an app, where PipeWire is older than 1.1.81 (`panpak_core::pulsefilter`), or where the server did not
//! answer yet when the copy started: what the app asks then waits here for a moment.
//!
//! ```text
//! app --(native, in a folder of the copy)--> filter --(a connection made by the stub of the copy)--> the sound server of Panpak
//! ```
//!
//! It is the stub started again with `--panpak-soundfilter`, with no rights, as the router of the bus (`busrouter::confine`): it never opens or connects to a path. The
//! stub takes each connection of the app, makes one to the server and gives it both, over a socket pair; the stub reads nothing of what the app writes. It is not in the
//! router because that one runs only with xdg-dbus-proxy, and sound does not need it. The app sees only the folder of the copy: without this process there is no sound.
//! Descriptors and credentials that the app sends stay here: it reads without asking for them, so the kernel closes them; the server does not take them either.

use crate::busrouter::{confine, recv_with_fds, send_with_fds};
use anyhow::{Context, Result};
use panpak_core::pulsefilter::Filter;
use panpak_core::soundserver::{connect_now, Mute};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const FLAG: &str = "--panpak-soundfilter";
/// Connections of one copy at once, as many as the server takes; more are closed.
const MAX_CONNS: usize = 64;
/// What is read at once in one direction. No more is read until all of it has gone on, so a connection holds at most twice this.
const PIECE: usize = 64 << 10;
/// How long the app waits for a server that is not there, from the first connection that did not reach it. Many apps open no window before the answer, and a closed
/// connection is an answer: they go on without sound.
const HOLD: Duration = Duration::from_millis(900);
/// How often the server is tried while connections wait.
const TRY: Duration = Duration::from_millis(10);
/// A connection that finds no server so long after the first one that did not waits again: a server may have come and gone with nobody asking.
const COUNT: Duration = Duration::from_secs(60);
/// The server is asked to start at most this often by one copy.
const WAKE_EVERY: Duration = Duration::from_secs(2);

#[cfg(target_arch = "x86_64")]
const ALLOWED: &[i64] = &[
    libc::SYS_poll,
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_sendto,
    libc::SYS_recvfrom,
    libc::SYS_recvmsg,
    libc::SYS_close,
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_mremap,
    libc::SYS_brk,
    libc::SYS_madvise,
    libc::SYS_rt_sigprocmask,
    libc::SYS_exit_group,
    libc::SYS_exit,
];
#[cfg(not(target_arch = "x86_64"))]
const ALLOWED: &[i64] = &[];

/// One connection: the app first, the server second; `waiting[i]` came from the first or the second and the other side has not taken it yet.
struct Conn {
    ends: [UnixStream; 2],
    waiting: [Vec<u8>; 2],
    filter: Filter,
}

fn wait_for(fd: RawFd, events: i16) -> libc::pollfd {
    libc::pollfd {
        // With nothing to wait for the descriptor is left out: `poll` would report its end again and again.
        fd: if events == 0 { -1 } else { fd },
        events,
        revents: 0,
    }
}

fn poll(fds: &mut [libc::pollfd], wait: Option<Duration>) {
    let ms = wait.map_or(-1, |w| w.as_millis() as libc::c_int);
    // SAFETY: poll on a list of the stated length. An interrupted call leaves no event, and the caller asks again.
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) };
}

impl Conn {
    fn polls(&self) -> [libc::pollfd; 2] {
        std::array::from_fn(|i| {
            let read = if self.waiting[i].is_empty() {
                libc::POLLIN
            } else {
                0
            };
            let write = if self.waiting[1 - i].is_empty() {
                0
            } else {
                libc::POLLOUT
            };
            wait_for(self.ends[i].as_raw_fd(), read | write)
        })
    }

    /// Moves what can be moved from the end `from` to the other one. False when the connection is over.
    fn pump(&mut self, from: usize, buf: &mut [u8]) -> bool {
        if self.waiting[from].is_empty() {
            let n = match self.ends[from].read(buf) {
                Ok(0) => return false,
                Ok(n) => n,
                Err(e) => return e.kind() == ErrorKind::WouldBlock,
            };
            if from == 0 && self.filter.pass(&mut buf[..n]).is_err() {
                return false;
            }
            self.waiting[from].extend_from_slice(&buf[..n]);
        }
        match self.ends[1 - from].write(&self.waiting[from]) {
            Ok(n) => {
                self.waiting[from].drain(..n);
                true
            }
            Err(e) => e.kind() == ErrorKind::WouldBlock,
        }
    }
}

/// `panpak-stub --panpak-soundfilter`: its standard input is the socket pair with the stub.
pub fn main_filter() -> Result<()> {
    // Out of the terminal of the app, with no other descriptor of the stub, and not ended by a stop of the unit of the app: it ends with the stub.
    // SAFETY: calls with integer arguments; nothing here holds a descriptor yet.
    unsafe {
        libc::setsid();
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
        libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32);
    }
    confine(ALLOWED)?;
    let (mut conns, mut buf) = (Vec::<Conn>::new(), vec![0u8; PIECE]);
    loop {
        let mut polls = vec![wait_for(0, libc::POLLIN)];
        polls.extend(conns.iter().flat_map(Conn::polls));
        poll(&mut polls, None);
        let mut events = polls[1..].chunks(2);
        conns.retain_mut(|c| {
            let e = events.next().unwrap_or_default();
            e.iter().all(|p| p.revents == 0) || (c.pump(0, &mut buf) && c.pump(1, &mut buf))
        });
        if polls[0].revents != 0 {
            let mut fds = VecDeque::new();
            if recv_with_fds(0, &mut [0], &mut fds, 2)? == 0 {
                return Ok(()); // the copy has ended
            }
            if let (Some(app), Some(server), true) =
                (fds.pop_front(), fds.pop_front(), conns.len() < MAX_CONNS)
            {
                conns.push(Conn {
                    ends: [app.into(), server.into()],
                    waiting: Default::default(),
                    filter: Filter::default(),
                });
            }
        }
    }
}

// ---- the side of the stub ------------------------------------------------------------------------------------------

/// The folder of the filter of a copy, removed when this is dropped. The filter itself ends with the stub, whose end of the socket pair closes.
pub struct SoundFilter {
    /// What the app sees in the place of the folder of the server: the socket `native`, and nothing else.
    pub dir: PathBuf,
    listener: Option<std::io::Result<UnixListener>>,
    /// Whether the copy is without sound, for its page.
    mute: Arc<Mutex<Mute>>,
}

impl Drop for SoundFilter {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        set(&self.mute, false);
    }
}

fn set(mute: &Mutex<Mute>, on: bool) {
    mute.lock().unwrap_or_else(|e| e.into_inner()).set(on);
}

impl SoundFilter {
    /// The new folder `dir` with the socket: what connects waits until `start`, which also says when it could not be made.
    pub fn new(dir: PathBuf, mute: Mute) -> SoundFilter {
        let _ = std::fs::remove_dir_all(&dir); // of a copy with the same number that was killed
        let made = std::fs::create_dir_all(&dir);
        let listener = Some(made.and_then(|()| UnixListener::bind(dir.join("native"))));
        let mute = Arc::new(Mutex::new(mute));
        SoundFilter {
            dir,
            listener,
            mute,
        }
    }

    /// Starts the filter in front of the socket `server`. `wake` has the server started, and returns at once; `broken` says that it is known not to come; `gone` is called when the filter ends before the stub does.
    pub fn start(
        &mut self,
        server: PathBuf,
        wake: impl Fn() + Send + 'static,
        broken: impl Fn() -> bool + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> Result<()> {
        let done = self.start_it(server, wake, broken, gone);
        if done.is_err() {
            set(&self.mute, true);
        }
        done
    }

    fn start_it(
        &mut self,
        server: PathBuf,
        wake: impl Fn() + Send + 'static,
        broken: impl Fn() -> bool + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> Result<()> {
        use std::process::{Command, Stdio};
        let listener = self.listener.take().context("started twice")??;
        let (mine, theirs) = UnixStream::pair()?;
        let mut child = Command::new(std::env::current_exe().context("own path")?)
            .arg(FLAG)
            .env_clear()
            .stdin(OwnedFd::from(theirs))
            .stdout(Stdio::null())
            .spawn()?;
        let mute = self.mute.clone();
        std::thread::Builder::new().spawn(move || {
            serve(&listener, &server, &mine, &wake, &broken, &|on| {
                set(&mute, on)
            });
            drop(listener);
            let _ = child.wait();
            set(&mute, true);
            gone();
        })?;
        Ok(())
    }
}

/// Takes the connections of the app, makes one to the server for each and gives both to the filter, until the filter ends. Without the server it has it started, and the
/// connections wait together, for `HOLD` from the first one, or until it is known that the server does not come (`broken`); then they are closed, and so is each new one, until
/// the server is there. `mute` says whether the last thing that
/// the app asked was refused.
fn serve(
    listener: &UnixListener,
    server: &Path,
    filter: &UnixStream,
    wake: &dyn Fn(),
    broken: &dyn Fn() -> bool,
    mute: &dyn Fn(bool),
) {
    let (mut held, mut since, mut woken) = (VecDeque::<UnixStream>::new(), None, None::<Instant>);
    loop {
        let room = if held.len() < MAX_CONNS {
            libc::POLLIN
        } else {
            0
        };
        let mut on = vec![
            wait_for(filter.as_raw_fd(), libc::POLLIN),
            wait_for(listener.as_raw_fd(), room),
        ];
        // What the app wrote stays where it is: only its end is looked at.
        on.extend(
            held.iter()
                .map(|a| wait_for(a.as_raw_fd(), libc::POLLRDHUP)),
        );
        poll(&mut on, (!held.is_empty()).then_some(TRY));
        if on[0].revents != 0 {
            return; // the filter writes nothing: this is its end
        }
        let mut left = on[2..].iter().map(|p| p.revents != 0);
        let asked = held.len();
        held.retain(|_| !left.next().unwrap_or_default());
        if held.len() < asked {
            mute(true); // it gave up: it has no sound
        }
        if on[1].revents != 0 {
            match listener.accept() {
                Ok((app, _)) => held.push_back(app),
                // No more descriptors: the connection waits in the queue.
                Err(_) => std::thread::sleep(TRY),
            }
        }
        while !held.is_empty() {
            let Some(to) = connect_now(server) else {
                break;
            };
            since = None;
            if let Some(app) = held.pop_front() {
                // A filter that is gone is seen above.
                let given = app.set_nonblocking(true).and_then(|()| {
                    send_with_fds(filter.as_raw_fd(), &[0], &[app.as_raw_fd(), to.as_raw_fd()])
                });
                mute(given.is_err());
            }
        }
        if held.is_empty() {
            continue;
        }
        if woken.is_none_or(|w| w.elapsed() >= WAKE_EVERY) {
            woken = Some(Instant::now());
            wake();
        }
        since = since.filter(|s: &Instant| s.elapsed() < COUNT);
        let known = broken();
        if since.get_or_insert_with(Instant::now).elapsed() >= HOLD || known {
            mute(true);
            held.clear();
        }
        if known {
            // Nothing waited: when it may come again, the time is whole.
            since = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    /// `serve` between a socket for the app and the place of a server, with the end of the filter in the hands of the test.
    struct Lab {
        dir: PathBuf,
        filter: Option<UnixStream>,
        woken: Arc<AtomicUsize>,
        mute: Arc<AtomicBool>,
        broken: Arc<AtomicBool>,
        serve: Option<std::thread::JoinHandle<()>>,
    }

    impl Lab {
        fn new(name: &str) -> Lab {
            let dir =
                std::env::temp_dir().join(format!("panpak-hold-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let listener = UnixListener::bind(dir.join("app")).unwrap();
            let (mine, filter) = UnixStream::pair().unwrap();
            let (woken, mute) = (
                Arc::new(AtomicUsize::new(0)),
                Arc::new(AtomicBool::new(false)),
            );
            let (w, m, server) = (woken.clone(), mute.clone(), dir.join("server"));
            let broken = Arc::new(AtomicBool::new(false));
            let b = broken.clone();
            let serve = std::thread::spawn(move || {
                let wake = || {
                    w.fetch_add(1, SeqCst);
                };
                let (known, mute) = (|| b.load(SeqCst), |on| m.store(on, SeqCst));
                serve(&listener, &server, &mine, &wake, &known, &mute);
            });
            filter
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            Lab {
                dir,
                filter: Some(filter),
                woken,
                mute,
                broken,
                serve: Some(serve),
            }
        }

        /// A client that has written something, as every client of sound does at once.
        fn ask(&self) -> UnixStream {
            let mut c = UnixStream::connect(self.dir.join("app")).unwrap();
            // One that is refused at once may be closed before this.
            let _ = c.write_all(b"hello");
            c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            c
        }

        fn server(&self) -> UnixListener {
            UnixListener::bind(self.dir.join("server")).unwrap()
        }

        /// The two ends that the filter gets for one connection.
        fn given(&self) -> VecDeque<OwnedFd> {
            let mut fds = VecDeque::new();
            let filter = self.filter.as_ref().unwrap();
            recv_with_fds(filter.as_raw_fd(), &mut [0], &mut fds, 2).unwrap();
            fds
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            drop(self.filter.take());
            self.serve.take().unwrap().join().unwrap();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// How long until the connection is closed.
    fn closed_after(mut c: &UnixStream, since: Instant) -> Duration {
        // What the client wrote was not read: its end is a reset.
        assert!(!matches!(c.read(&mut [0]), Ok(n) if n > 0));
        since.elapsed()
    }

    #[test]
    fn what_the_app_asks_waits_for_the_server_and_reaches_it() {
        let lab = Lab::new("late");
        let asked = [lab.ask(), lab.ask()];
        std::thread::sleep(Duration::from_millis(300));
        let _server = lab.server();
        for _ in &asked {
            let fds = lab.given();
            assert_eq!(fds.len(), 2);
            let mut app = UnixStream::from(fds.into_iter().next().unwrap());
            let mut said = [0; 5];
            app.set_nonblocking(false).unwrap();
            app.read_exact(&mut said).unwrap();
            assert_eq!(&said, b"hello");
        }
        assert_eq!(lab.woken.load(SeqCst), 1);
        assert!(!lab.mute.load(SeqCst));
    }

    #[test]
    fn without_a_server_all_that_waits_is_closed_together_and_then_at_once() {
        let lab = Lab::new("none");
        let began = Instant::now();
        // More than one copy holds: the others wait in the queue, and none stops the rest.
        let asked: Vec<_> = (0..100).map(|_| lab.ask()).collect();
        let times: Vec<_> = asked.iter().map(|c| closed_after(c, began)).collect();
        let (first, last) = (times.iter().min().unwrap(), times.iter().max().unwrap());
        assert!(*first >= HOLD && *last < HOLD * 3, "{first:?} {last:?}");
        assert!(lab.mute.load(SeqCst));
        // The time is over: a new one is closed at once, and has the server started again when enough time went by.
        let again = Instant::now();
        assert!(closed_after(&lab.ask(), again) < HOLD / 2);
        std::thread::sleep(WAKE_EVERY.saturating_sub(began.elapsed()) + TRY * 10);
        let woken = lab.woken.load(SeqCst);
        closed_after(&lab.ask(), again);
        assert_eq!(lab.woken.load(SeqCst), woken + 1);
        // The server is there: the next one gets it, the app is not mute any more, and the time starts from the beginning.
        let server = lab.server();
        let _app = lab.ask();
        assert_eq!(lab.given().len(), 2);
        drop(server);
        std::fs::remove_file(lab.dir.join("server")).unwrap();
        let began = Instant::now();
        let late = lab.ask();
        std::thread::sleep(HOLD / 3);
        assert!(!lab.mute.load(SeqCst));
        assert_eq!(
            lab.woken.load(SeqCst),
            woken + 1,
            "a server that comes and goes does not have it started more often"
        );
        assert!(closed_after(&late, began) >= HOLD);
        assert!(lab.mute.load(SeqCst));
    }

    #[test]
    fn a_server_that_is_known_not_to_come_is_not_waited_for() {
        let lab = Lab::new("broken");
        lab.broken.store(true, SeqCst);
        let began = Instant::now();
        assert!(closed_after(&lab.ask(), began) < HOLD / 3);
        assert!(lab.mute.load(SeqCst) && lab.woken.load(SeqCst) == 1);
        // A new try has begun: the next one waits the whole time, and no longer once that try failed too.
        lab.broken.store(false, SeqCst);
        let began = Instant::now();
        let asked = lab.ask();
        std::thread::sleep(HOLD / 3);
        lab.broken.store(true, SeqCst);
        let after = closed_after(&asked, began);
        assert!(after >= HOLD / 3 && after < HOLD, "{after:?}");
        // The server is there after all.
        let _server = lab.server();
        let _app = lab.ask();
        assert_eq!(lab.given().len(), 2);
        assert!(!lab.mute.load(SeqCst));
    }

    #[test]
    fn a_connection_that_the_app_gives_up_is_not_given_to_the_server() {
        let lab = Lab::new("gives-up");
        let (gone, stays) = (lab.ask(), lab.ask());
        drop(gone);
        std::thread::sleep(Duration::from_millis(200));
        assert!(lab.mute.load(SeqCst));
        let _server = lab.server();
        let app = lab.given().pop_front().unwrap();
        // The one that stays: what it is told arrives there.
        let mut app = UnixStream::from(app);
        app.write_all(b"!").unwrap();
        let mut said = [0];
        (&stays).read_exact(&mut said).unwrap();
        assert_eq!(&said, b"!");
        let filter = lab.filter.as_ref().unwrap();
        filter.set_nonblocking(true).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let mut fds = VecDeque::new();
        assert!(recv_with_fds(filter.as_raw_fd(), &mut [0], &mut fds, 2).is_err());
    }
}
