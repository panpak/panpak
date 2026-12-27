// SPDX-License-Identifier: MIT OR Apache-2.0
//! The icon of a package, chosen and made ready when the package is made (PANPAK-FORMAT.md §3.1.3): one road for `convert`, `pack` and `panpak build`.
//!
//! First a PNG of the author of at least 256 pixels, as it is. Else an SVG of the author, or a PNG that a package cannot hold (16 bits, not square), prepared as a PNG
//! of 512 pixels. Else a smaller PNG of the author. Else none, and the app shows its initial (`panpak_core::initial`), which `install` writes.
//!
//! What prepares a picture is the image library of the system (GdkPixbuf, by Python), in a closed process: no network, no file but those of the system, one GiB of
//! memory, twenty seconds; at most three pictures are tried. The picture goes in and the PNG comes out as bytes, and the PNG passes the check of every icon. No icon ever stops a package.
use panpak_core::i18n::{fill, tr};
use panpak_core::messages as m;
use std::io::{Read, Write};
use std::process::{Command, Stdio};

const GOOD: u32 = 256;
const PREPARED: u32 = 512;
/// The most pixels of a PNG that is drawn again: a small file can say that it is a huge image.
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const MEMORY: u64 = 1 << 30;
const SECONDS: u32 = 20;

#[derive(Clone)]
pub struct IconInput {
    pub label: String,
    pub data: Vec<u8>,
}

enum Picture {
    /// A PNG that a package can hold, cleaned.
    Ready(u32, Vec<u8>),
    /// Its longest side (an SVG has none: the largest number), and what the closed process reads.
    ToPrepare(u32, Vec<u8>),
}

/// What a file is, by its bytes. The error is for the author of the package.
fn look(label: &str, data: Vec<u8>) -> Result<Picture, String> {
    if !data.starts_with(b"\x89PNG") {
        let head = String::from_utf8_lossy(&data[..data.len().min(16 * 1024)]);
        if data.starts_with(b"\x1f\x8b") || head.contains("<svg") {
            return Ok(Picture::ToPrepare(u32::MAX, data));
        }
        return Err("neither a PNG nor an SVG".into());
    }
    let n = panpak_icon::clean(&data)?;
    let why = match panpak_icon::check(&n.data) {
        Ok(i) => {
            if !n.dropped.is_empty() {
                let what = crate::dropped_note(&n.dropped);
                eprintln!("panpak pack: icon {label}: {what}");
            }
            return Ok(Picture::Ready(i.side, n.data));
        }
        Err(why) => why,
    };
    // The width and the height, in the first chunk.
    let side = |at: usize| {
        let b = n.data.get(at..at + 4).unwrap_or_default();
        b.try_into().map_or(0, u32::from_be_bytes)
    };
    let (w, h) = (side(16), side(20));
    let fits = (1..=MAX_PIXELS).contains(&(u64::from(w) * u64::from(h)));
    if n.data.get(12..16) != Some(b"IHDR") || !fits {
        return Err(why);
    }
    Ok(Picture::ToPrepare(w.max(h), n.data))
}

/// The icons of a package, as `(side, file)`, the largest first and at most 6, and what was done, for the person.
pub fn choose(name: &str, sources: Vec<IconInput>) -> (Vec<(u32, Vec<u8>)>, String) {
    let (mut ready, mut pictures) = (Vec::<(u32, Vec<u8>)>::new(), Vec::new());
    let mut why = None;
    for s in sources {
        match look(&s.label, s.data) {
            // Of two with one side the first stays.
            Ok(Picture::Ready(side, data)) if ready.iter().all(|r| r.0 != side) => {
                ready.push((side, data))
            }
            Ok(Picture::Ready(..)) => {}
            Ok(Picture::ToPrepare(side, data)) => pictures.push((side, data, s.label)),
            Err(e) => {
                eprintln!("panpak pack: icon {}: {e}", s.label);
                why.get_or_insert(tr(m::ICON_UNREADABLE).into_owned());
            }
        }
    }
    ready.sort_by_key(|r| std::cmp::Reverse(r.0));
    let best = ready.first().map_or(0, |r| r.0);
    if best < GOOD {
        // An SVG, then the largest PNG; one that is smaller than what is there would only be blown up.
        pictures.sort_by_key(|p| std::cmp::Reverse(p.0));
        for (_, data, label) in pictures.into_iter().filter(|p| p.0 > best).take(3) {
            match prepare(data) {
                Ok(png) => {
                    ready.insert(0, (PREPARED, png));
                    ready.truncate(6);
                    return (ready, tr(m::ICON_PREPARED).into_owned());
                }
                // The last reason is the one that is said: what is missing comes after a file that is wrong.
                Err((reason, note)) => {
                    eprintln!("panpak pack: icon {label}: {note}");
                    why = Some(reason);
                }
            }
        }
    }
    ready.truncate(6);
    let name = name.chars().filter(|c| !c.is_control()).collect();
    let said = match (why.filter(|_| best < GOOD), best) {
        (Some(why), _) => {
            let icon = [m::ICON_IS_INITIAL, m::ICON_IS_PNG][usize::from(best > 0)];
            let vals = [("name", name), ("why", why), ("icon", tr(icon).into())];
            fill(&tr(m::ICON_INSTEAD), &vals)
        }
        (None, 0) => tr(m::ICON_NONE).into(),
        (None, side) => fill(&tr(m::ICON_AS_IT_IS), &[("side", side.to_string())]),
    };
    (ready, said)
}

/// The package of this system for what `prepare_icon.py` did not find: Python's `gi` (3), the description of GdkPixbuf (4), its reader of SVG (5).
fn package(missing: i32, system: &str) -> &'static str {
    let ids = || system.lines().filter(|l| l.starts_with("ID"));
    let is = |id| ids().any(|l| l.split(['=', '"', ' ']).any(|w| w == id));
    let others = [
        ("fedora", "python3-gobject-base gdk-pixbuf2 librsvg2"),
        ("arch", "python-gobject gdk-pixbuf2 librsvg"),
        (
            "suse",
            "python3-gobject typelib-1_0-GdkPixbuf-2_0 gdk-pixbuf-loader-rsvg",
        ),
    ];
    let debian = "python3-gi gir1.2-gdkpixbuf-2.0 librsvg2-common";
    let names = others.iter().find(|o| is(o.0)).map_or(debian, |o| o.1);
    names.split(' ').nth(missing as usize - 3).unwrap()
}

/// `bwrap` with the picture on its standard input.
fn closed() -> anyhow::Result<Command> {
    use std::os::{fd::AsRawFd, unix::process::CommandExt};
    let mut c = panpak_core::bwrap_command()?;
    let room = "--unshare-all --die-with-parent --new-session --clearenv --setenv PATH /usr/bin --setenv HOME /tmp --setenv LC_ALL C.UTF-8 --ro-bind /usr /usr \
                --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin --proc /proc --dev /dev --size 16777216 --tmpfs /tmp \
                --ro-bind-try /etc/fonts /etc/fonts --ro-bind-try /etc/ld.so.cache /etc/ld.so.cache --ro-bind-try /etc/alternatives /etc/alternatives \
                --remount-ro /dev --remount-ro /";
    // Its first process keeps the environment that it was started with, where the program inside can read it.
    c.env_clear().args(room.split_whitespace());
    // The filter of the apps: it fits in a pipe.
    let (filter, mut to) = std::io::pipe()?;
    let program = panpak_core::seccomp::build_options(false, false)?;
    to.write_all(&program.iter().flat_map(|i| i.bytes()).collect::<Vec<u8>>())?;
    let fd = filter.as_raw_fd();
    c.arg("--seccomp").arg(fd.to_string());
    c.args(["/usr/bin/python3", "-I", "-c"])
        .arg(include_str!("prepare_icon.py"));
    // SAFETY: only system calls between fork and exec; `filter` is moved into the closure, so the descriptor is open until the command goes.
    unsafe {
        c.pre_exec(move || {
            let (rlim_cur, rlim_max) = (MEMORY, MEMORY);
            let memory = libc::rlimit { rlim_cur, rlim_max };
            // No descriptor that the caller left open goes in.
            libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 4u32); // CLOSE_RANGE_CLOEXEC
            let ok = libc::setrlimit(libc::RLIMIT_AS, &memory) == 0
                && libc::fcntl(filter.as_raw_fd(), libc::F_SETFD, 0) == 0;
            // Kept over the exec, out of the reach of what runs inside, which ends with `bwrap`.
            // An empty set of signals is all zeros.
            libc::sigprocmask(libc::SIG_SETMASK, &std::mem::zeroed(), std::ptr::null_mut());
            libc::signal(libc::SIGALRM, libc::SIG_DFL);
            libc::alarm(SECONDS);
            ok.then_some(()).ok_or_else(std::io::Error::last_os_error)
        });
    }
    Ok(c)
}

/// The picture as a PNG of 512 pixels that a package can hold; or why not, for the person and for the author of the package.
fn prepare(data: Vec<u8>) -> Result<Vec<u8>, (String, String)> {
    let unreadable = || tr(m::ICON_UNREADABLE).into_owned();
    let bad = |e: String| (unreadable(), format!("it could not be prepared: {e}"));
    let missing = |package: &str| {
        let needs = fill(&tr(m::ICON_NEEDS), &[("package", package.into())]);
        (needs.clone(), needs)
    };
    if panpak_core::hostprog::find("python3").is_none() {
        return Err(missing("python3"));
    }
    let mut c = closed().map_err(|e| bad(panpak_core::err_text(&e)))?;
    c.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = (c.stderr(Stdio::null()).spawn()).map_err(|e| bad(e.to_string()))?;
    let (mut to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    // Both ends at once: neither side waits for the other. The alarm of `closed` ends the process; this end does not wait longer, whatever runs inside.
    std::thread::spawn(move || to.write_all(&data));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = (from.take(panpak_icon::MAX_FILE as u64 + 1)).read_to_end(&mut out);
        tx.send(read.map(|_| out))
    });
    let wait = std::time::Duration::from_secs(u64::from(SECONDS) + 2);
    let read = (rx.recv_timeout(wait).map_err(std::io::Error::other)).and_then(|r| r);
    let status = child.wait().map_err(|e| bad(e.to_string()))?;
    match status.code() {
        Some(0) => {}
        Some(n @ 3..=5) => {
            let system = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
            return Err(missing(package(n, &system)));
        }
        _ => return Err(bad("the image library cannot read it".into())),
    }
    let png = panpak_icon::normalize(&read.map_err(|e| bad(e.to_string()))?)
        .map_err(bad)?
        .data;
    match panpak_icon::check(&png) {
        Ok(i) if i.side == PREPARED => Ok(png),
        _ => Err(bad("the picture has another size".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(label: &str, name: &str) -> IconInput {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../panpak-icon/tests/data");
        IconInput {
            label: label.into(),
            data: std::fs::read(dir.join(name)).unwrap(),
        }
    }

    #[test]
    fn a_large_png_of_the_author_is_used_as_it_is_with_the_smaller_ones() {
        let all = [
            "bad-text.png",
            "ok-256-rgba.png",
            "bad-icc.png",
            "ok-16-rgba.png",
        ];
        let (icons, said) = choose("X", all.iter().map(|n| src(n, n)).collect());
        let sides: Vec<u32> = icons.iter().map(|o| o.0).collect();
        assert_eq!(
            sides,
            [256, 32, 16],
            "of two of 32 the first stays, the largest comes first"
        );
        assert!(said.contains("256"), "{said}");
        for (side, d) in &icons {
            assert_eq!(panpak_icon::check(d).unwrap().side, *side);
            assert_eq!(panpak_icon::normalize(d).unwrap().data, *d, "already clean");
        }
        let many = (0..8).map(|_| src("t", "ok-48-rgba.png")).collect();
        assert_eq!(choose("X", many).0.len(), 1, "one size once");
        // An SVG beside a large PNG is not looked at.
        let svg = IconInput {
            label: "s".into(),
            data: b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><path d='M0 0H8V8Z'/></svg>".to_vec(),
        };
        assert_eq!(
            choose("X", vec![svg, src("p", "ok-256-rgba.png")]).0.len(),
            1
        );
    }

    #[test]
    fn what_is_missing_has_the_name_of_the_package_of_the_system() {
        for (system, names) in [
            (
                "ID=ubuntu\nID_LIKE=debian\n",
                ["python3-gi", "gir1.2-gdkpixbuf-2.0", "librsvg2-common"],
            ),
            (
                "NAME=\"Fedora Linux\"\nID=fedora\n",
                ["python3-gobject-base", "gdk-pixbuf2", "librsvg2"],
            ),
            (
                "ID=\"cachyos\"\nID_LIKE=\"arch\"\n",
                ["python-gobject", "gdk-pixbuf2", "librsvg"],
            ),
            (
                "ID=\"aeon\"\nID_LIKE=\"suse opensuse\"\n",
                [
                    "python3-gobject",
                    "typelib-1_0-GdkPixbuf-2_0",
                    "gdk-pixbuf-loader-rsvg",
                ],
            ),
        ] {
            assert_eq!([3, 4, 5].map(|n| package(n, system)), names);
        }
    }

    #[test]
    fn what_cannot_be_an_icon_never_stops_a_package() {
        let bad = |data: &[u8]| {
            vec![IconInput {
                label: "bad".into(),
                data: data.to_vec(),
            }]
        };
        let (icons, said) = choose("Na\u{7}me", bad(b"no picture"));
        assert!(
            icons.is_empty() && said.contains(&*tr(m::ICON_IS_INITIAL)) && said.contains("Name"),
            "{said}"
        );
        let mut with_png = bad(b"no picture");
        with_png.push(src("p", "ok-48-rgba.png"));
        let (icons, said) = choose("X", with_png);
        assert!(
            icons[0].0 == 48 && said.contains(&*tr(m::ICON_IS_PNG)),
            "{said}"
        );
        assert_eq!(choose("X", vec![]), (vec![], tr(m::ICON_NONE).into_owned()));
    }

    /// A PNG of a few bytes that says that it has 40000 by 40000 pixels never reaches the image library.
    #[test]
    fn a_small_file_that_says_a_huge_image_is_not_prepared() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8; 4], body: &[u8]| {
            let mut crc = flate2::Crc::new();
            crc.update(kind);
            crc.update(body);
            png.extend((body.len() as u32).to_be_bytes());
            png.extend(kind);
            png.extend(body);
            png.extend(crc.sum().to_be_bytes());
        };
        let side = 40_000u32.to_be_bytes();
        chunk(b"IHDR", &[&side[..], &side, &[16, 6, 0, 0, 0]].concat());
        chunk(b"IDAT", b"x");
        chunk(b"IEND", b"");
        assert!(look("huge", png).is_err());
    }
}
