// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which permissions let an app get around the protection of Panpak: make code run, or act, outside its isolated view with the powers of the person. One decision for the
//! row of the permission and for the row "Protection" of the app, so that the two say the same. Reading or changing the data of the person is not getting around it: the
//! row of the permission says that by itself.
//!
//! X11 is not counted (the maintainer, 2026-12-23): nearly every converted app has it, and a row that says "Limited" for all of them would tell nothing. What an app can do
//! to the other X11 windows is said by the warning of `x11`, which is always shown.
//!
//! What is not known counts as a way out (`May`): a local service that is not in the list below, a hidden place of the home that may hold a file that starts programs.
use crate::permissions::Item;
use crate::soundserver::Sound;

/// Whether a permission lets the app get around the protection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Leaves {
    No,
    /// It may: Panpak cannot know (an unknown service), or it was never proven that it cannot.
    May,
    Yes,
}

/// What a local service that is known by the name of its socket gives to who can talk to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    /// docker, podman, containerd, buildkit, cri-o, LXD, Incus: programs and containers, often as the administrator.
    Containers,
    /// libvirt: virtual machines that reach the files of the computer.
    Machines,
    /// The user's systemd: any program.
    Programs,
    /// ydotool, keyd: keys and clicks in every app.
    Keyboard,
    /// tmux, screen, emacs: commands in the programs that are open.
    Terminals,
    /// sway, i3, Hyprland, the accessibility bus: the other apps and the desktop.
    Desktop,
    /// snapd, the daemon of nix: software of the system.
    Installs,
    /// The agents of SSH and GPG, the smart cards: the keys of the person.
    Keys,
    /// The administration of the printers.
    Printers,
    /// mpd, avahi: nothing outside of what they are for.
    Harmless,
    Unknown,
}

/// The agents of the keys, each at its own place.
const KEYS: &[&str] = &[
    "$XDG_RUNTIME_DIR/gnupg/S.gpg-agent",
    "$XDG_RUNTIME_DIR/gnupg/S.gpg-agent.extra",
    "$XDG_RUNTIME_DIR/gnupg/S.gpg-agent.ssh",
    "$XDG_RUNTIME_DIR/gcr/ssh",
    "$XDG_RUNTIME_DIR/keyring/ssh",
    "$XDG_RUNTIME_DIR/ssh-agent",
    "$XDG_RUNTIME_DIR/ssh-agent.socket",
    "$XDG_RUNTIME_DIR/openssh_agent",
    "/run/pcscd/pcscd.comm",
];
const HARMLESS: &[&str] = &[
    "/run/mpd/socket",
    "$XDG_RUNTIME_DIR/mpd/socket",
    "/run/avahi-daemon/socket",
];

/// Whether a `sockets_allow` entry is the socket of the X server at its own place: it is the permission `x11` by another name.
pub fn is_x11_socket(path: &str) -> bool {
    path.strip_prefix("/tmp/.X11-unix/X")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The service of a `sockets_allow` entry. One that gives no way around the protection is known only by its whole path: a folder on the way may be a link, so a name alone
/// proves nothing. The powerful ones are known by names that the distributions use, anywhere in the path. All the others are `Unknown`, which counts as a way around too.
pub fn service(path: &str) -> Service {
    let place = path.replacen("${XDG_RUNTIME_DIR}", "$XDG_RUNTIME_DIR", 1);
    let place = place
        .strip_prefix("/var")
        .filter(|p| p.starts_with("/run/"))
        .unwrap_or(&place);
    if KEYS.contains(&place) {
        return Service::Keys;
    }
    if HARMLESS.contains(&place) {
        return Service::Harmless;
    }
    let parts: Vec<&str> = path
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    let last = parts.last().copied().unwrap_or("");
    let has = |name: &str| parts.contains(&name);
    let starts = |name: &str| parts.iter().any(|p| p.starts_with(name));
    if starts("docker")
        || starts(".docker")
        || starts("podman")
        || starts("containerd")
        || starts("buildkit")
        || starts("crio")
        || has("lxd")
        || has("incus")
    {
        Service::Containers
    } else if has("libvirt") {
        Service::Machines
    } else if has("systemd") && last == "private" {
        Service::Programs
    } else if last.contains("ydotool") || starts("keyd") {
        Service::Keyboard
    } else if starts("tmux-") || has("screen") || starts("S-") || has("emacs") {
        Service::Terminals
    } else if starts("sway-ipc") || has("i3") || has("hypr") || has("at-spi") {
        Service::Desktop
    } else if starts("snapd") || has("nix") {
        Service::Installs
    } else if has("cups") {
        Service::Printers
    } else {
        Service::Unknown
    }
}

impl Service {
    fn leaves(self) -> Leaves {
        match self {
            Service::Containers
            | Service::Machines
            | Service::Programs
            | Service::Keyboard
            | Service::Terminals
            | Service::Desktop => Leaves::Yes,
            // An agent of SSH loads a library of the system for whoever talks to it (`ssh-add -s`), outside the view; the others were not checked.
            Service::Installs | Service::Printers | Service::Keys | Service::Unknown => Leaves::May,
            Service::Harmless => Leaves::No,
        }
    }
}

/// Places of the home that start programs and that the check of the manifest does not refuse (KL-14: its list is incomplete by nature).
const START_PROGRAMS: &[&str] = &[
    ".bash_aliases",
    ".zlogin",
    ".zshenv",
    ".tmux.conf",
    ".local/lib",
    ".local/share/dbus-1",
    ".local/share/systemd",
    ".local/share/gnome-shell",
    ".local/share/plasma",
    ".local/share/flatpak",
    ".config/zsh",
    ".config/plasma-workspace",
    ".config/niri",
    ".config/sway",
    ".config/hypr",
    ".config/i3",
    ".config/pipewire",
    ".config/environment.d",
    "bin",
    "go/bin",
    "Applications",
    "AppImages",
    "Desktop",
    "miniconda3",
    "miniforge3",
    "anaconda3",
];

fn home_path(path: &str) -> Leaves {
    let p = path.trim_end_matches('/');
    let inside = |a: &str, b: &str| a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'));
    if START_PROGRAMS.iter().any(|s| inside(p, s) || inside(s, p)) {
        Leaves::Yes
    } else if p.split('/').any(|c| c.starts_with('.')) {
        Leaves::May
    } else {
        Leaves::No
    }
}

/// The decision for a row of the table; `None` for a row that nobody decided (a test fails then).
fn decided(id: &str, subjects: &[String], sound: Sound) -> Option<Leaves> {
    Some(match id {
        "desktop-bus" => Leaves::Yes,
        // A request: the app opens in the view until the person gives it full access, and then the row "Protection" says that it is off.
        "outside" | "outside-on-request" => Leaves::No,
        "x11" | "x11-fallback" => Leaves::No,
        // Not a permission: where the protection is missing, the row "Protection" says that.
        "no-view" | "web-pages-open" | "session-sockets" => Leaves::No,
        // By a location that leads back to the home: the file services work outside the view.
        "gvfs" => Leaves::May,
        "home-all-write" | "home-secret-write" => Leaves::Yes,
        // The places that start programs are read-only there, by a list that is incomplete by nature.
        "home-wide-write" => Leaves::May,
        // Never proven that a client with the whole of PipeWire cannot make the server load a library.
        "pipewire" => Leaves::May,
        // The server of the session loads components outside the view for its clients; the one of Panpak never does.
        "audio" => match sound {
            Sound::Contained => Leaves::No,
            Sound::Session => Leaves::Yes,
        },
        "socket" => subjects
            .iter()
            .map(|s| service(s).leaves())
            .max()
            .unwrap_or(Leaves::May),
        "home-path-write" => subjects
            .iter()
            .map(|s| home_path(s))
            .max()
            .unwrap_or(Leaves::May),
        "home-all-read" | "home-wide-read" | "home-secret-read" | "home-path-read" => Leaves::No,
        "folder-write" | "folder-read" | "host-files" => Leaves::No,
        "network-any" | "network-connect" | "network-listen" | "network-other" => Leaves::No,
        "ssh-agent" => Leaves::May,
        "processes" | "devices" | "camera" | "inner-sandbox" | "exec-written" => Leaves::No,
        "files-chosen" | "launch-files" | "files-dropped" | "url-scheme" => Leaves::No,
        "printing" | "notifications" | "tray" | "media-keys" => Leaves::No,
        _ => return None,
    })
}

/// Whether this permission of an app lets it out, with the sound server that the app gets here.
pub fn of(item: &Item, sound: Sound) -> Leaves {
    decided(item.id, &item.subjects, sound).unwrap_or(Leaves::May)
}

/// Why the protection of an app is limited, in the order in which one is said: the first that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// Programs outside the view: the services of the desktop, containers, virtual machines, open terminals.
    Programs,
    /// The files that start programs.
    Starts,
    /// Keys and clicks, the desktop.
    Controls,
    Sound,
    /// The files of the person, through the file services of the system.
    Files,
    /// Nobody knows that it cannot.
    Might,
}

/// The reason that a permission gives, when it lets the app out.
pub fn reason(item: &Item, sound: Sound) -> Option<Reason> {
    let services = || item.subjects.iter().map(|s| service(s));
    Some(match (of(item, sound), item.id) {
        (Leaves::No, _) => return None,
        (_, "gvfs") => Reason::Files,
        (Leaves::May, _) => Reason::Might,
        (_, "audio") => Reason::Sound,
        (_, "home-all-write" | "home-secret-write" | "home-path-write") => Reason::Starts,
        (_, "socket") if services().all(|s| matches!(s, Service::Keyboard | Service::Desktop)) => {
            Reason::Controls
        }
        _ => Reason::Programs,
    })
}

/// The most that any of the permissions of an app gives.
pub fn any(items: &[Item], sound: Sound) -> Leaves {
    items
        .iter()
        .map(|i| of(i, sound))
        .max()
        .unwrap_or(Leaves::No)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_of_the_table_is_decided() {
        for r in crate::permissions::ROWS {
            assert!(
                decided(r.id, &["x".into()], Sound::Session).is_some(),
                "{}: does it let the app out?",
                r.id
            );
        }
        assert!(decided("a-row-of-tomorrow", &[], Sound::Contained).is_none());
    }

    #[test]
    fn a_service_that_is_not_known_counts_as_a_way_out() {
        for (path, what, out) in [
            ("/run/docker.sock", Service::Containers, Leaves::Yes),
            ("/var/run/docker.sock", Service::Containers, Leaves::Yes),
            (
                "$HOME/.docker/desktop/docker.sock",
                Service::Containers,
                Leaves::Yes,
            ),
            (
                "$XDG_RUNTIME_DIR/podman/podman.sock",
                Service::Containers,
                Leaves::Yes,
            ),
            (
                "/run/containerd/containerd.sock",
                Service::Containers,
                Leaves::Yes,
            ),
            (
                "/var/snap/lxd/common/lxd/unix.socket",
                Service::Containers,
                Leaves::Yes,
            ),
            ("/run/libvirt/libvirt-sock", Service::Machines, Leaves::Yes),
            (
                "$XDG_RUNTIME_DIR/systemd/private",
                Service::Programs,
                Leaves::Yes,
            ),
            ("/tmp/.ydotool_socket", Service::Keyboard, Leaves::Yes),
            ("/run/keyd.socket", Service::Keyboard, Leaves::Yes),
            ("/tmp/tmux-1000/default", Service::Terminals, Leaves::Yes),
            (
                "$XDG_RUNTIME_DIR/emacs/server",
                Service::Terminals,
                Leaves::Yes,
            ),
            (
                "$XDG_RUNTIME_DIR/at-spi/bus_0",
                Service::Desktop,
                Leaves::Yes,
            ),
            // The person chooses the place of this one, so its name would seldom be known.
            ("/tmp/kitty-1234", Service::Unknown, Leaves::May),
            // A name proves nothing: a folder on the way can be a link to another service.
            ("$HOME/a/mpd/socket", Service::Unknown, Leaves::May),
            ("/run/mpd/other", Service::Unknown, Leaves::May),
            ("$HOME/keyring/ssh", Service::Unknown, Leaves::May),
            ("/run/x/ssh-agent.socket", Service::Unknown, Leaves::May),
            ("/tmp/x/.X11-unix/X0", Service::Unknown, Leaves::May),
            ("/var/run/mpd/socket", Service::Harmless, Leaves::No),
            ("/run/snapd.socket", Service::Installs, Leaves::May),
            (
                "/nix/var/nix/daemon-socket/socket",
                Service::Installs,
                Leaves::May,
            ),
            (
                "$XDG_RUNTIME_DIR/gnupg/S.gpg-agent",
                Service::Keys,
                Leaves::May,
            ),
            ("/run/pcscd/pcscd.comm", Service::Keys, Leaves::May),
            (
                "$XDG_RUNTIME_DIR/ssh-agent.socket",
                Service::Keys,
                Leaves::May,
            ),
            (
                "$XDG_RUNTIME_DIR/systemd/private",
                Service::Programs,
                Leaves::Yes,
            ),
            ("/run/systemd/journal/socket", Service::Unknown, Leaves::May),
            ("/run/cups/cups.sock", Service::Printers, Leaves::May),
            ("/run/mpd/socket", Service::Harmless, Leaves::No),
            ("/run/some/service", Service::Unknown, Leaves::May),
            ("$XDG_RUNTIME_DIR/wayland-0", Service::Unknown, Leaves::May),
        ] {
            assert_eq!(
                (service(path), service(path).leaves()),
                (what, out),
                "{path}"
            );
        }
    }

    #[test]
    fn a_place_of_the_home_that_starts_programs_is_a_way_out() {
        for (path, out) in [
            ("Notes", Leaves::No),
            ("Documents/work", Leaves::No),
            ("bin", Leaves::Yes),
            ("Applications", Leaves::Yes),
            ("go", Leaves::Yes),
            (".tmux.conf", Leaves::Yes),
            (".local/share", Leaves::Yes),
            (".config/zsh/rc", Leaves::Yes),
            (".config/some-app", Leaves::May),
            ("binders", Leaves::No),
        ] {
            assert_eq!(home_path(path), out, "{path}");
        }
    }
}
