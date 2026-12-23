// SPDX-License-Identifier: MIT OR Apache-2.0
//! The process in front of the sound server of Panpak for one copy of an app, where PipeWire is older than 1.1.81 (`panpak_core::pulsefilter`).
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
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

pub const FLAG: &str = "--panpak-soundfilter";
/// Connections of one copy at once, as many as the server takes; more are closed.
const MAX_CONNS: usize = 64;
/// What is read at once in one direction. No more is read until all of it has gone on, so a connection holds at most twice this.
const PIECE: usize = 64 << 10;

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

fn poll(fds: &mut [libc::pollfd]) {
    // SAFETY: poll on a list of the stated length. An interrupted call leaves no event, and the caller asks again.
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) };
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
        poll(&mut polls);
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
}

impl Drop for SoundFilter {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl SoundFilter {
    /// The new folder `dir` with the socket: what connects waits until `start`, which also says when it could not be made.
    pub fn new(dir: PathBuf) -> SoundFilter {
        let _ = std::fs::remove_dir_all(&dir); // of a copy with the same number that was killed
        let made = std::fs::create_dir_all(&dir);
        let listener = Some(made.and_then(|()| UnixListener::bind(dir.join("native"))));
        SoundFilter { dir, listener }
    }

    /// Starts the filter in front of the socket `server`. `gone` is called when it ends before the stub does.
    pub fn start(&mut self, server: PathBuf, gone: impl FnOnce() + Send + 'static) -> Result<()> {
        use std::process::{Command, Stdio};
        let listener = self.listener.take().context("started twice")??;
        let (mine, theirs) = UnixStream::pair()?;
        let mut child = Command::new(std::env::current_exe().context("own path")?)
            .arg(FLAG)
            .env_clear()
            .stdin(OwnedFd::from(theirs))
            .stdout(Stdio::null())
            .spawn()?;
        std::thread::Builder::new().spawn(move || {
            loop {
                let mut on = [
                    wait_for(mine.as_raw_fd(), libc::POLLIN),
                    wait_for(listener.as_raw_fd(), libc::POLLIN),
                ];
                poll(&mut on);
                if on[0].revents != 0 {
                    break; // the filter writes nothing: this is its end
                }
                if on[1].revents != 0 && join(&listener, &server, &mine).is_err() {
                    // The server is not there now, or there are no more descriptors: the app sees its connection end, as with any server that stops.
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            let _ = child.wait();
            gone();
        })?;
        Ok(())
    }
}

/// Takes one connection of the app, makes one to the server and gives both to the filter.
fn join(listener: &UnixListener, server: &Path, filter: &UnixStream) -> std::io::Result<usize> {
    let app = listener.accept()?.0;
    let server = UnixStream::connect(server)?;
    app.set_nonblocking(true)?;
    server.set_nonblocking(true)?;
    let both = [app.as_raw_fd(), server.as_raw_fd()];
    send_with_fds(filter.as_raw_fd(), &[0], &both)
}
