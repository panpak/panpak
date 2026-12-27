// SPDX-License-Identifier: MIT OR Apache-2.0
//! The processes that a start command left behind when it ended with success (PANPAK-FORMAT.md §7.9): an app that was put in the background keeps the view, a service does not.
//!
//! An app is told by a library of the display that one of its processes has loaded (`/proc/<pid>/maps`), whatever its name. It says that the process can talk to the
//! display, not that it does. The kernel knows the connections, but the filter of the app refuses the socket that asks for them, and this process is under that filter.
//! A process that cannot be read (`gpg-agent`, `ssh-agent`) is not an app with a window.
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    time::{Duration, Instant},
};

/// How long a process may take to load a library of the display, from the end of the command or of the last process that had one.
const WAIT: Duration = Duration::from_secs(10);
const LIBRARIES: [&str; 3] = ["/libX11.so", "/libxcb.so", "/libwayland-client.so"];

extern "C" fn wake(_: libc::c_int) {}

/// Every other process of the view, with whether it has loaded a library of the display.
fn left() -> Vec<(i32, bool)> {
    let pids = fs::read_dir("/proc").into_iter().flatten().flatten();
    pids.filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|p| *p != std::process::id() as i32 && *p != 1)
        .map(|p| {
            // Bytes, for a name that is not UTF-8, and one line at a time: the app decides how many there are.
            let is = |l: &Vec<u8>, n: &str| l.windows(n.len()).any(|w| w == n.as_bytes());
            let maps = fs::File::open(format!("/proc/{p}/maps")).into_iter();
            let mut lines = maps.flat_map(|f| BufReader::new(f).split(b'\n').map_while(Result::ok));
            (p, lines.any(|l| LIBRARIES.iter().any(|n| is(&l, n))))
        })
        .collect()
}

/// Reap what has ended. False when this process has no child left.
fn reap() -> bool {
    loop {
        // SAFETY: waitpid accepts a null status.
        match unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } {
            0 => return true,
            p if p < 0 => return false,
            _ => {}
        }
    }
}

/// Wait for the end of `pid`; what else ends in the meantime is reaped. At once when the kernel gives no descriptor for it: the caller looks again.
fn wait_for(pid: i32) {
    // SAFETY: pidfd_open takes integers; the descriptor is close-on-exec and is closed here. A handler that does nothing makes `poll` return when a child ends.
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32;
        if fd < 0 {
            return;
        }
        libc::signal(libc::SIGCHLD, wake as extern "C" fn(libc::c_int) as usize);
        let mut p = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        reap();
        while libc::poll(&mut p, 1, -1) < 1 {
            reap();
        }
        libc::close(fd);
    }
}

/// Return when the view may end: no process is left, or none of those left is an app with a window.
pub fn stay(app: &str) {
    let mut until = Instant::now() + WAIT;
    while reap() {
        let all = left();
        if let Some((pid, _)) = all.iter().find(|(_, display)| *display) {
            wait_for(*pid);
            until = Instant::now() + WAIT;
        } else if Instant::now() >= until {
            let name = |(p, _): &(i32, bool)| {
                let n = fs::read(format!("/proc/{p}/comm")).unwrap_or_default();
                n.trim_ascii().escape_ascii().to_string()
            };
            let mut names: Vec<_> = all.iter().take(5).map(name).collect();
            if all.len() > 5 {
                names.push(format!("{} more", all.len() - 5));
            }
            // Not `eprintln!`, which panics when nobody reads the standard error any more.
            let _ = writeln!(std::io::stderr(), "panpak: {app}: its start command ended and left only {} running. Panpak found no display library in them, so it closed them.", names.join(", "));
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
