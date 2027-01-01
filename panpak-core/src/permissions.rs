// SPDX-License-Identifier: MIT OR Apache-2.0
//! The one table of permissions: what each permission is called, how serious it is, which icon it has, and what an app without it cannot do.
//! Everything the user reads about permissions (`install`, `update`, `list`, `inspect`, the README) comes from here, in the language of the user
//! (see `i18n`). The sentences are the English source of the catalogs in `po/`.

use crate::i18n::{self, fill, tr_in, trn_in, Catalog};
use crate::{Manifest, Permissions};
use std::borrow::Cow;

/// How serious a permission is. The order is the order of the list (`NotIsolated` first when sorted descending).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Normal,
    Attention,
    High,
    /// The app can leave the isolation: it asks for full access to the computer, or it has the bus of the whole desktop (PANPAK-FORMAT.md §3.1.14).
    NotIsolated,
}

impl Level {
    /// The stable name, for `--json`.
    pub fn key(self) -> &'static str {
        match self {
            Level::Normal => "normal",
            Level::Attention => "attention",
            Level::High => "high",
            Level::NotIsolated => "very-high",
        }
    }
    /// The name in the language of the catalog.
    pub fn word(self, lang: Option<&Catalog>) -> Cow<'static, str> {
        match self {
            Level::Normal => tr_in(lang, "Normal"),
            Level::Attention => tr_in(lang, "Attention"),
            Level::High => tr_in(lang, "High risk"),
            Level::NotIsolated => tr_in(lang, "Very high risk"),
        }
    }
    /// The mark that is always shown with the word, in plain ASCII.
    pub fn mark(self) -> &'static str {
        match self {
            Level::Normal => "[ ]",
            Level::Attention => "[!]",
            Level::High => "[!!]",
            Level::NotIsolated => "[!!!]",
        }
    }
}

/// One row of the table.
pub struct Row {
    pub id: &'static str,
    pub level: Level,
    /// The name of a symbolic icon of the freedesktop theme (for the Panpak app).
    pub icon: &'static str,
    /// A symbol for a terminal that shows Unicode.
    pub glyph: &'static str,
    /// The sentence; `{subject}` is the folder, path, socket, scheme or the list of ports.
    pub text: &'static str,
    /// What it means, in a longer sentence.
    pub detail: &'static str,
}

const fn row(
    id: &'static str,
    level: Level,
    icon: &'static str,
    glyph: &'static str,
    text: &'static str,
    detail: &'static str,
) -> Row {
    Row {
        id,
        level,
        icon,
        glyph,
        text,
        detail,
    }
}

/// The table. Rows that make a promise the sandbox does not keep yet are not here.
pub static ROWS: &[Row] = &[
    row("outside", Level::NotIsolated, "security-low-symbolic", "\u{26a0}",
        "Asks to run with full access to the computer, like a normally installed program.",
        ""),
    row("outside-on-request", Level::Attention, "security-low-symbolic", "\u{26a0}",
        "Can have full access to the computer, only if you give it.",
        ""),
    row("x11-fallback", Level::Normal, "video-display-symbolic", "\u{25a1}",
        "Uses old-style windows (X11) only where the computer has no others.",
        ""),
    row("desktop-bus", Level::NotIsolated, "dialog-warning-symbolic", "\u{26a0}", "Use the message bus of your whole desktop",
        "It can talk to every service of your session, also to start programs and to read what other apps publish."),
    row("x11", Level::High, "dialog-warning-symbolic", "\u{26a0}", "See and control other X11 apps, what you type in them, and what you copy (X11)",
        "X11 has no walls between apps: this app can see the windows of other X11 apps, read what you type in them and control them. It can also read what you copy in any app, Wayland apps included, at any time. It cannot see Wayland windows."),
    row("pipewire", Level::High, "audio-card-symbolic", "\u{266b}", "Use the sound and video system of your session directly",
        "It can see and record every sound and video stream of your session, including the cameras and the screens that other apps share, without asking."),
    row("home-all-write", Level::High, "user-home-symbolic", "\u{2302}", "Read, change and delete everything in your home folder",
        "The whole home folder is open to it, with your documents, settings and everything other programs keep there."),
    row("home-all-read", Level::High, "user-home-symbolic", "\u{2302}", "Read everything in your home folder",
        "The whole home folder is open to it for reading: your documents, settings and everything other programs keep there."),
    row("home-wide-write", Level::High, "user-home-symbolic", "\u{2302}", "Read, change and delete the files of your home folder, except keys and startup files",
        ""),
    row("home-wide-read", Level::High, "user-home-symbolic", "\u{2302}", "Read the files of your home folder, except keys",
        ""),
    row("home-secret-write", Level::High, "dialog-password-symbolic", "\u{2302}", "Read, change and delete {subject} in your home folder, a place of passwords, keys or startup files",
        "This place holds passwords, keys, browser data or files that run at login. Changing it can give the app control of your account."),
    row("home-secret-read", Level::High, "dialog-password-symbolic", "\u{2302}", "Read {subject} in your home folder, a place of passwords, keys or startup files",
        "This place holds passwords, keys, browser data or files that run at login. The app can read them."),
    row("processes", Level::High, "utilities-system-monitor-symbolic", "\u{2630}", "See the programs you run, with their commands, and end them",
        ""),
    row("ssh-agent", Level::High, "dialog-password-symbolic", "\u{2387}", "Use your SSH keys to connect to servers, without reading them",
        ""),
    row("network-connect", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Connect to the network on the ports {subject}",
        "It can reach any computer on these TCP ports, also on the internet. The filter is by port, not by address."),
    row("network-listen", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Accept connections from the network on the ports {subject}",
        "Other computers can connect to this app on these TCP ports."),
    row("network-other", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Other network traffic, such as UDP, is not limited.",
        ""),
    row("network-any", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Use the network",
        "Can use the network without limits."),
    row("audio", Level::Attention, "audio-input-microphone-symbolic", "\u{266a}", "Play sound and use the microphone",
        "It can use the sound system of your session: play sounds, record from the microphone, and capture what other apps are playing. It can also change the volume and the output of other apps, and make the sound system add components that run outside the protection of Panpak and can use the network for it."),
    row("folder-write", Level::Attention, "folder-symbolic", "\u{25a3}", "Read, change and delete the files in your {subject} folder",
        "It is your own folder, not a copy."),
    row("folder-read", Level::Attention, "folder-symbolic", "\u{25a3}", "Read the files in your {subject} folder",
        "It is your own folder, not a copy. The app cannot change it."),
    row("home-path-write", Level::Attention, "user-home-symbolic", "\u{2302}", "Read, change and delete {subject} in your home folder",
        "A place in your home folder that belongs to you, not to the app, is open to it for reading and writing."),
    row("home-path-read", Level::Attention, "user-home-symbolic", "\u{2302}", "Read {subject} in your home folder",
        "A place in your home folder that belongs to you, not to the app, is open to it for reading. The app cannot change it."),
    row("host-files", Level::Attention, "drive-harddisk-symbolic", "\u{26c1}", "Read the disks you connect and the shared folders of the system",
        ""),
    row("socket", Level::Attention, "network-server-symbolic", "\u{2301}", "Talk to the local service {subject}",
        "It can connect to this Unix socket, and so to the program that listens on it."),
    row("gvfs", Level::High, "folder-remote-symbolic", "\u{2601}", "Can access network locations, shared folders and connected drives through your system's file services. This lets it read and modify any of your files.",
        "The file services of your system (GVfs) open network locations, shared folders and drives for the app, outside its isolation: what they reach, the app reaches."),
    row("devices", Level::Attention, "input-gaming-symbolic", "\u{2328}", "Be told when devices are plugged in or removed ({subject})",
        "It receives the notices that the system sends about devices that come and go, with their names and numbers."),
    row("camera", Level::Attention, "camera-web-symbolic", "\u{25c9}", "Can access the camera without requiring additional confirmation each time it is used.",
        "If a virtual camera (such as OBS's) stops while this app is open, this app can take its place for the other apps."),
    row("inner-sandbox", Level::Attention, "security-high-symbolic", "\u{25c8}", "Can protect the web pages it opens, isolating them from the rest of the app and of the computer.",
        "To do this, the app needs to create separate spaces for users, processes and network connections, and keep its processes confined to a limited part of the system. To allow this, Panpak enables certain system features that it normally keeps disabled."),
    row("exec-written", Level::Attention, "system-run-symbolic", "\u{2699}", "Run programs that it downloads",
        "Programs that the app writes into its own folders (downloaded, unpacked or built) can be run."),
    row("files-chosen", Level::Normal, "document-open-symbolic", "\u{25a4}", "Open and save the files you choose in the file window of your desktop",
        "When the app asks to open or save a file, your desktop shows its own window. The app gets only the files and folders you pick there, and keeps them until it is removed."),
    row("launch-files", Level::Normal, "document-open-symbolic", "\u{25a4}", "Open the files you start it with",
        "A file you open with this app (Open with, a double click, the command line) is given to it, and only that file."),
    row("files-dropped", Level::Normal, "document-open-symbolic", "\u{25a4}", "Get the files you drag onto it",
        "A file or folder you drag onto the app is given to it until you log out, and the app can change it if you can. In some file managers, such as GNOME Files, a file you copy can reach the app the same way while it is in front, even if you do not paste it."),
    row("url-scheme", Level::Normal, "emblem-symbolic-link", "\u{2197}", "Open the links that start with {subject}:",
        "The links of this kind, in your browser or in other apps, are given to this app."),
    row("printing", Level::Normal, "printer-symbolic", "\u{2399}", "Print on the printers set up on this computer",
        ""),
    row("notifications", Level::Normal, "preferences-system-notifications-symbolic", "\u{25d4}", "Show notifications",
        "It can show messages in the notification area of your desktop, also while it works in the background."),
    row("tray", Level::Normal, "view-pin-symbolic", "\u{25c6}", "Put an icon in the notification area",
        "It can show an icon and a menu there, and it sees which icons are there."),
    row("media-keys", Level::Normal, "multimedia-player-symbolic", "\u{25b6}", "Be controlled by the media keys",
        "The shell of your desktop and the media keys of your keyboard can play, pause and skip in it."),
];

pub fn row_by_id(id: &str) -> Option<&'static Row> {
    ROWS.iter()
        .find(|r| r.id == id)
        .or_else(|| (id == NO_VIEW_ROW.id).then_some(&NO_VIEW_ROW))
        .or_else(|| WIDER_ROWS.iter().find(|r| r.id == id))
}

/// Not permissions: what a new version can do more although it asks for nothing new (`added_with`). An app gives up the protection of its web pages, or comes with an X11
/// library for which the abstract sockets of the session stay open. Not in `ROWS`, like `NO_VIEW_ROW`.
pub static WIDER_ROWS: [Row; 2] = [
    row(
        "web-pages-open",
        Level::Attention,
        "security-low-symbolic",
        "\u{25c8}",
        "Turn off the protection of its web pages.",
        "",
    ),
    row(
        "session-sockets",
        Level::Attention,
        "dialog-warning-symbolic",
        "\u{26a0}",
        "Reach some services of your session too.",
        "",
    ),
];

/// Not a permission: the row that `install`, `update` and `inspect` add for a package converted from an AppImage on a system without the
/// isolated view, where it starts only without isolation, after the person allowed it (PANPAK-FORMAT.md §7.9). It is not in `ROWS`, so the
/// table of permissions does not list it.
pub static NO_VIEW_ROW: Row = row(
    "no-view",
    Level::NotIsolated,
    "security-low-symbolic",
    "\u{26a0}",
    "On this system it will run without isolation, like the AppImage it comes from. Panpak will ask you at its first start.",
    "",
);

/// The sentence of that row once the person allowed the app: the question is not asked any more (PANPAK-FORMAT.md §7.9).
pub const NO_VIEW_ALLOWED_TEXT: &str =
    "On this system it will run without isolation, like the AppImage it comes from.";

/// The line under the summary of that package: what Panpak still does there, in words that the measures hold (THREAT-MODEL.md KL-4).
pub const NO_VIEW_LINE: &str =
    "Panpak still limits direct access to your home folder, but the app can reach other programs on this computer.";

/// The explanation of `audio` where the app has the sound server of Panpak (`Sound::Contained`); the row has the
/// one of the socket of the session (`Sound::Session`).
pub const AUDIO_CONTAINED: &str = "It can use the sound system of your session: play sounds, record from the microphone, and capture what other apps are playing. It can also stop the sound of other apps.";
/// The explanation of the row of `audio` for what the app gets on this system (`Enforced::sound_here`). Only `audio = true` gets the sound
/// server of Panpak: a PulseAudio socket named in `sockets_allow`, shown in the same row, is the socket of the session.
pub fn set_audio_detail(lang: Option<&Catalog>, items: &mut [Item], enf: Enforced, man: &Manifest) {
    use crate::soundserver::Sound;
    if man.permissions.as_ref().and_then(|p| p.audio) != Some(true) {
        return;
    }
    for it in items.iter_mut().filter(|i| i.id == "audio") {
        it.detail = match enf.sound_here() {
            Sound::Contained => tr_in(lang, AUDIO_CONTAINED).into_owned(),
            Sound::Session => continue,
        };
    }
}

/// What the explanation of X11 adds where the app also reaches the abstract sockets of the session, because the scope of Landlock is off for it (PANPAK-FORMAT.md §9).
pub const X11_SOCKETS_OPEN: &str =
    "On this computer it can also reach some services of your session.";

pub fn set_x11_detail(lang: Option<&Catalog>, items: &mut [Item], sockets_open: bool) {
    for i in items.iter_mut().filter(|i| i.id == "x11" && sockets_open) {
        i.detail = format!("{} {}", i.detail, tr_in(lang, X11_SOCKETS_OPEN));
    }
}

/// The sound server that an app gets here: only `audio = true` gets the one of Panpak; a PulseAudio socket in `sockets_allow` is the one of the session.
pub fn sound_of(man: &Manifest, enf: Enforced) -> crate::soundserver::Sound {
    if man.permissions.as_ref().and_then(|p| p.audio) == Some(true) {
        enf.sound_here()
    } else {
        crate::soundserver::Sound::Session
    }
}

/// A permission a package asks for, ready to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: &'static str,
    pub level: Level,
    pub icon: &'static str,
    pub glyph: &'static str,
    /// The sentence, in the language asked for.
    pub text: String,
    pub detail: String,
    /// The folder, path, socket, scheme or ports that the sentence names; empty for a permission with no subject.
    pub subjects: Vec<String>,
}

fn item(lang: Option<&Catalog>, id: &'static str, subjects: Vec<String>) -> Item {
    let r = row_by_id(id).expect("known permission id");
    let subject = subjects.join(", ");
    Item {
        id,
        level: r.level,
        icon: r.icon,
        glyph: r.glyph,
        text: fill(&tr_in(lang, r.text), &[("subject", subject.clone())]),
        // A row may have no detail line (the empty string is the header of a catalog, never a message).
        detail: if r.detail.is_empty() {
            String::new()
        } else {
            fill(&tr_in(lang, r.detail), &[("subject", subject)])
        },
        subjects,
    }
}

enum HomeClass {
    /// The home folder itself.
    Whole,
    /// A place the manifest check refuses: passwords, keys, browser data, files that run at login.
    Secret,
    Plain,
}

fn home_class(path: &str) -> HomeClass {
    if path.is_empty() || path == "." || path == "~" {
        HomeClass::Whole
    } else if crate::validate::home_rel_problem(path).is_some() {
        HomeClass::Secret
    } else {
        HomeClass::Plain
    }
}

fn ports(v: &Option<Vec<u16>>) -> Vec<String> {
    v.iter().flatten().map(u16::to_string).collect()
}

/// True if this system has the document portal's folder, which the file dialog and the files given at the start need (the same test the runtime makes).
pub fn documents_available() -> bool {
    std::env::var_os("XDG_RUNTIME_DIR")
        .is_some_and(|r| std::path::Path::new(&r).join("doc/by-app").is_dir())
}

/// For a text that says what an app cannot reach (protected mode): false only when this environment shows that no document portal serves the apps.
/// A runtime folder that is not set or not absolute, and a folder of the portal that cannot be looked at, count as the portal (closed). What it does
/// not see: a portal that starts after the check (`panpak list` before the portal of the session runs).
pub fn documents_may_serve() -> bool {
    documents_may_serve_in(std::env::var_os("XDG_RUNTIME_DIR").as_deref())
}

fn documents_may_serve_in(runtime: Option<&std::ffi::OsStr>) -> bool {
    let Some(rt) = runtime
        .map(std::path::Path::new)
        .filter(|r| r.is_absolute())
    else {
        return true;
    };
    match std::fs::metadata(rt.join("doc/by-app")) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// What a manifest asks for, in the language of the environment, the most serious first, with the permissions that every app has where this system keeps
/// them: the files chosen in the dialog and the files given at the start.
pub fn items(man: &Manifest) -> Vec<Item> {
    items_with(i18n::current(), man, documents_available())
}

/// `items_in`, and the three file permissions when `documents` says that the system serves them.
pub fn items_with(lang: Option<&Catalog>, man: &Manifest, documents: bool) -> Vec<Item> {
    let mut out = items_in(lang, man);
    if documents {
        out.push(item(lang, "files-chosen", vec![]));
        out.push(item(lang, "launch-files", vec![]));
        out.push(item(lang, "files-dropped", vec![]));
        let pos = |id: &str| ROWS.iter().position(|r| r.id == id).unwrap_or(usize::MAX);
        out.sort_by(|a, b| b.level.cmp(&a.level).then(pos(a.id).cmp(&pos(b.id))));
    }
    out
}

/// What a manifest asks for. Within a level the order of the table is kept.
pub fn items_in(lang: Option<&Catalog>, man: &Manifest) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for sc in man
        .desktop
        .as_ref()
        .and_then(|d| d.schemes.as_ref())
        .into_iter()
        .flatten()
    {
        out.push(item(lang, "url-scheme", vec![sc.clone()]));
    }
    if let Some(p) = &man.permissions {
        out.extend(from_permissions(lang, p));
    }
    // Stable sort: the Very high risk rows first, then High, Attention and Normal; inside a level, the order of the table.
    let pos = |id: &str| ROWS.iter().position(|r| r.id == id).unwrap_or(usize::MAX);
    out.sort_by(|a, b| b.level.cmp(&a.level).then(pos(a.id).cmp(&pos(b.id))));
    out
}

fn from_permissions(lang: Option<&Catalog>, p: &Permissions) -> Vec<Item> {
    let mut out = Vec::new();
    // §3.1.14: "never" is the same as no key.
    if p.host.as_deref() == Some("always") {
        out.push(item(lang, "outside", vec![]));
    }
    if p.host.as_deref() == Some("on-request") {
        out.push(item(lang, "outside-on-request", vec![]));
    }
    match p.home.as_deref() {
        Some("rw") => out.push(item(lang, "home-wide-write", vec![])),
        Some("ro") => out.push(item(lang, "home-wide-read", vec![])),
        _ => {}
    }
    if p.processes == Some(true) {
        out.push(item(lang, "processes", vec![]));
    }
    if p.host_files.as_deref() == Some("ro") {
        out.push(item(lang, "host-files", vec![]));
    }
    if p.ssh_agent == Some(true) {
        out.push(item(lang, "ssh-agent", vec![]));
    }
    if p.has_x11() {
        out.push(item(lang, "x11", vec![]));
    } else if p.x11_fallback() {
        out.push(item(lang, "x11-fallback", vec![]));
    }
    if p.audio == Some(true) {
        out.push(item(lang, "audio", vec![]));
    }
    let (allow, bind) = (ports(&p.network_allow_tcp), ports(&p.network_bind_tcp));
    if !allow.is_empty() {
        out.push(item(lang, "network-connect", allow.clone()));
    }
    if !bind.is_empty() {
        out.push(item(lang, "network-listen", bind.clone()));
    }
    if !allow.is_empty() || !bind.is_empty() {
        // Said once, under the rows of the ports: the filter is of TCP ports only.
        out.push(item(lang, "network-other", vec![]));
    }
    if p.network == Some(true) && allow.is_empty() && bind.is_empty() {
        out.push(item(lang, "network-any", vec![]));
    }
    if let Some(d) = p.devices.as_ref().filter(|d| !d.is_empty()) {
        // What the app says it is for, in words: the notices are those of every device of the machine, so the row says so too.
        let words: Vec<String> = d
            .iter()
            .map(|c| {
                tr_in(
                    lang,
                    if c == "camera" {
                        crate::messages::DEVICE_CAMERA
                    } else {
                        crate::messages::DEVICE_GAMEPAD
                    },
                )
                .into_owned()
            })
            .collect();
        out.push(item(lang, "devices", words));
        // The camera is its own permission (§3.1.5): the portal and the capture devices, at the level of the microphone of `audio`.
        if p.has_camera() {
            out.push(item(lang, "camera", vec![]));
        }
    }
    if p.gvfs == Some(true) {
        out.push(item(lang, "gvfs", vec![]));
    }
    // The value is the subject, not shown (the sentence has none): an update that changes it counts as new, as one that adds the key (§3.1.13).
    if let Some(v) = &p.inner_sandbox {
        out.push(item(lang, "inner-sandbox", vec![v.clone()]));
    }
    if p.exec_written == Some(true) {
        out.push(item(lang, "exec-written", vec![]));
    }
    if p.printing == Some(true) {
        out.push(item(lang, "printing", vec![]));
    }
    if p.notifications == Some(true) {
        out.push(item(lang, "notifications", vec![]));
    }
    if p.tray == Some(true) {
        out.push(item(lang, "tray", vec![]));
    }
    if p.mpris == Some(true) {
        out.push(item(lang, "media-keys", vec![]));
    }
    // `dbus_own` is not a permission: since the private bus it has no effect.
    let socks: Vec<&String> = p.sockets_allow.iter().flatten().collect();
    for s in &socks {
        let id = if crate::is_bus_socket(s) {
            "desktop-bus"
        } else if crate::is_pipewire_socket(s) {
            "pipewire"
        } else if crate::is_pulse_socket(s) {
            "audio"
        } else if crate::leaves::is_x11_socket(s) {
            "x11"
        } else {
            "socket"
        };
        out.push(item(
            lang,
            id,
            if id == "socket" {
                vec![(*s).clone()]
            } else {
                vec![]
            },
        ));
    }
    // One line for the bus, one for PipeWire, one for sound and one for X11, however many of their sockets are listed (with `audio` too).
    let (mut seen_bus, mut seen_pipewire, mut seen_audio, mut seen_x11) =
        (false, false, false, false);
    out.retain(|i| match i.id {
        "desktop-bus" => !std::mem::replace(&mut seen_bus, true),
        "pipewire" => !std::mem::replace(&mut seen_pipewire, true),
        "audio" => !std::mem::replace(&mut seen_audio, true),
        "x11" => !std::mem::replace(&mut seen_x11, true),
        _ => true,
    });
    for d in p.xdg_dirs.iter().flatten() {
        let id = if d.access == "rw" {
            "folder-write"
        } else {
            "folder-read"
        };
        out.push(item(lang, id, vec![folder_name(lang, &d.name)]));
    }
    for h in p.home_paths.iter().flatten() {
        let rw = h.access == "rw";
        let id = match home_class(&h.path) {
            HomeClass::Whole => {
                if rw {
                    "home-all-write"
                } else {
                    "home-all-read"
                }
            }
            HomeClass::Secret => {
                if rw {
                    "home-secret-write"
                } else {
                    "home-secret-read"
                }
            }
            HomeClass::Plain => {
                if rw {
                    "home-path-write"
                } else {
                    "home-path-read"
                }
            }
        };
        let subjects = if id.starts_with("home-all") {
            vec![]
        } else {
            vec![h.path.clone()]
        };
        out.push(item(lang, id, subjects));
    }
    out
}

/// The name of a folder of the person, as their file manager shows it. The manifest has the word of the XDG folder (`documents`).
fn folder_name(lang: Option<&Catalog>, xdg: &str) -> String {
    let name = match xdg {
        "documents" => "Documents",
        "download" => "Downloads",
        "music" => "Music",
        "pictures" => "Pictures",
        "videos" => "Videos",
        other => return other.to_string(),
    };
    tr_in(lang, name).into_owned()
}

/// A permission as a window shows it: few words, and the long explanation apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortRow {
    pub id: &'static str,
    pub level: Level,
    pub icon: &'static str,
    /// A name in few words, for a row that asks for attention; empty for the others.
    pub title: String,
    pub text: String,
    /// The long explanation; empty when the text says it all.
    pub detail: String,
    /// The words of the link that opens the explanation: they say of what, for who hears the links alone.
    pub more: String,
    pub subjects: Vec<String>,
    /// The permissions of the table (`Item::id`) that this row says.
    pub says: Vec<&'static str>,
}

/// The words of a window for a permission that asks for attention: a name, a sentence and, when the table has a long explanation, the link that opens it.
struct Short {
    id: &'static str,
    title: &'static str,
    text: &'static str,
    more: &'static str,
}

const fn short(
    id: &'static str,
    title: &'static str,
    text: &'static str,
    more: &'static str,
) -> Short {
    Short {
        id,
        title,
        text,
        more,
    }
}

/// Every row of the table that asks for attention and has a long explanation is here (a test compares the two).
const SHORT_ROWS: &[Short] = &[
    short("audio", "Sound and microphone", "It can use the microphone, hear other apps and stop their sound.", "About the microphone"),
    short("x11", "Old-style windows (X11)", "It can see and control other apps of this kind, and read what you copy at any time.", "About X11"),
    short("exec-written", "Downloaded programs", "It can run programs that it downloads.", "About downloaded programs"),
    short("network-connect", "Network", "It can connect to other computers, also on the internet, on the ports {subject}.", "About the network"),
    short("network-listen", "Incoming connections", "Other computers can connect to the app on the ports {subject}.", "About incoming connections"),
    short("camera", "Camera", "It can use the camera without asking each time.", "About the camera"),
    short("devices", "Devices", "It is told when any device is plugged in or removed. It needs this for: {subject}.", "About devices"),
    short("inner-sandbox", "Web pages", "To protect the pages it opens, it uses parts of the system that Panpak keeps closed to other apps: a flaw in them would be easier to exploit.", "About web page protection"),
    // The sentence of each kind of service is `service_text`.
    short("socket", "Local service", SOCKET_UNKNOWN, "About the local service"),
    short("gvfs", "Network files and drives", "It can reach network locations, shared folders and connected drives, and through them read and change all your files.", "About network files and drives"),
    short("home-path-write", "Part of your home folder", "It can read, change and delete {subject}.", "About your home folder"),
    short("home-path-read", "Part of your home folder", "It can read {subject}.", "About your home folder"),
    short("home-secret-write", "Passwords and keys", "It can read, change and delete {subject}, a place of passwords, keys or startup files.", "About passwords and keys"),
    short("home-secret-read", "Passwords and keys", "It can read {subject}, a place of passwords, keys or startup files.", "About passwords and keys"),
    short("home-all-write", "Your whole home folder", "It can read, change and delete everything in it.", "About your home folder"),
    short("home-all-read", "Your whole home folder", "It can read everything in it.", "About your home folder"),
    short("pipewire", "Session sound and video", "It can see and record every sound and video stream, cameras and shared screens included, without asking.", "About session sound and video"),
    short("desktop-bus", "Desktop services", "It can talk to every service of your session.", "About desktop services"),
];

const SOCKET_UNKNOWN: &str = "Panpak does not know what {subject} allows.";

/// What a local service gives to the app, in a sentence: "it can talk to it" would not say.
fn service_text(path: &str) -> &'static str {
    use crate::leaves::Service::*;
    match crate::leaves::service(path) {
        Containers => "Through {subject} it can run other programs, often with administrator rights.",
        Machines => "Through {subject} it can make and control virtual machines, which reach the files of this computer.",
        Programs => "Through {subject} it can control the services of your session.",
        Keyboard => "Through {subject} it can type and click as if it were you, in every app.",
        Terminals => "Through {subject} it can run commands in the programs you have open.",
        Desktop => "Through {subject} it can control your desktop and the other apps.",
        Installs => "Through {subject} it can ask to install software on this computer.",
        Keys => "Through {subject} it can use your keys to connect, sign and open encrypted files.",
        Printers => "Through {subject} it can manage the printers of this computer.",
        Harmless => "It can talk to {subject}.",
        Unknown => SOCKET_UNKNOWN,
    }
}
/// The sentences above, for the template of the translations: one path for each kind.
const SERVICES: &[&str] = &[
    "/run/docker.sock",
    "/run/libvirt/libvirt-sock",
    "$XDG_RUNTIME_DIR/systemd/private",
    "/tmp/.ydotool_socket",
    "/tmp/tmux-1000/default",
    "$XDG_RUNTIME_DIR/at-spi/bus_0",
    "/run/snapd.socket",
    "$XDG_RUNTIME_DIR/gnupg/S.gpg-agent",
    "/run/cups/cups.sock",
    "/run/mpd/socket",
];

/// "Documents, Pictures and Music", in the language of the catalog.
fn listed(lang: Option<&Catalog>, names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => fill(
            &tr_in(lang, SHORT_AND),
            &[("first", first.join(", ")), ("last", last.clone())],
        ),
    }
}

/// The words of a warning, the same in the window and on the command line: a name (empty for a row that has none) and a sentence. The one of a permission that lets the
/// app get around the protection says so, by the decision that the row "Protection" uses (`leaves`).
fn warning(lang: Option<&Catalog>, i: &Item, sound: crate::soundserver::Sound) -> (String, String) {
    let (title, text) = words(lang, i, sound);
    let why = match crate::leaves::of(i, sound) {
        crate::leaves::Leaves::No => return (title, text),
        crate::leaves::Leaves::May => MAY_LEAVE,
        crate::leaves::Leaves::Yes => LEAVES,
    };
    // Some sentences of the table have no full stop.
    let text = format!("{}. {}", text.trim_end_matches('.'), tr_in(lang, why));
    (title, text)
}

/// The same without why the protection is limited.
fn words(lang: Option<&Catalog>, i: &Item, sound: crate::soundserver::Sound) -> (String, String) {
    let say = |t: &'static str| tr_in(lang, t).into_owned();
    let subject = || [("subject", i.subjects.join(", "))];
    match SHORT_ROWS.iter().find(|s| s.id == i.id) {
        // Where the sound server of the session is used, the app can also make it load components.
        Some(s) if i.id == "audio" && sound != crate::soundserver::Sound::Contained => {
            (say(s.title), say(SHORT_SOUND_OPEN_TEXT))
        }
        Some(s) if i.id == "socket" => {
            let text = service_text(i.subjects.first().map_or("", |p| p.as_str()));
            (say(s.title), fill(&say(text), &subject()))
        }
        Some(s) => (say(s.title), fill(&say(s.text), &subject())),
        None => (String::new(), i.text.clone()),
    }
}

/// The rows of a window: first an app that opens without the protection, because nothing below holds then; what most apps do; the warnings, and among them first those that
/// say why the protection is "Limited". The folders of the person are one row, and so are the files that the person gives. `items` are those of the text (`items_with`,
/// `set_audio_detail`, `add_no_view_row`). `why`: whether a row says that it limits the protection. An item is taken out of the list only by the row that says it, and each one that is left gets a row of its own, so none can be lost.
pub fn short_rows(
    lang: Option<&Catalog>,
    items: &[Item],
    graphical: bool,
    sound: crate::soundserver::Sound,
    why: bool,
) -> Vec<ShortRow> {
    let say = |t: &'static str| tr_in(lang, t).into_owned();
    let mut left: Vec<&Item> = items.iter().collect();
    let mut take = |ids: &[&str]| -> Vec<&Item> {
        let (taken, rest) = left.iter().partition(|i| ids.contains(&i.id));
        left = rest;
        taken
    };
    let normal = |id, icon, text: String, of: &[&Item]| {
        let mut says: Vec<&'static str> = of.iter().map(|i| i.id).collect();
        says.dedup();
        ShortRow {
            id,
            level: Level::Normal,
            icon,
            title: String::new(),
            text,
            detail: String::new(),
            more: String::new(),
            subjects: of.iter().flat_map(|i| i.subjects.clone()).collect(),
            says,
        }
    };
    let mut out = Vec::new();
    for (id, text) in [
        ("folder-write", SHORT_FOLDERS_WRITE),
        ("folder-read", SHORT_FOLDERS_READ),
    ] {
        let of = take(&[id]);
        if !of.is_empty() {
            let names: Vec<String> = of.iter().flat_map(|i| i.subjects.clone()).collect();
            let text = fill(&say(text), &[("folders", listed(lang, &names))]);
            out.push(normal(id, "folder-symbolic", text, &of));
        }
    }
    let of = take(&["network-any"]);
    if !of.is_empty() {
        let text = say(SHORT_INTERNET);
        out.push(normal("network-any", "web-browser-symbolic", text, &of));
    }
    if graphical {
        let text = say(SHORT_WINDOWS);
        out.push(normal("windows", "video-display-symbolic", text, &[]));
    }
    let of = take(&["files-chosen", "launch-files", "files-dropped"]);
    if !of.is_empty() {
        let text = say(SHORT_FILES);
        out.push(normal("files-chosen", "document-open-symbolic", text, &of));
    }
    let mut warnings = Vec::new();
    for i in left {
        let (title, text) = if why {
            warning(lang, i, sound)
        } else {
            words(lang, i, sound)
        };
        let more = SHORT_ROWS
            .iter()
            .find(|s| s.id == i.id)
            .map_or(String::new(), |s| say(s.more));
        let row = ShortRow {
            id: i.id,
            level: i.level,
            icon: i.icon,
            title,
            text,
            detail: i.detail.clone(),
            more: if i.detail.is_empty() {
                String::new()
            } else {
                more
            },
            subjects: i.subjects.clone(),
            says: vec![i.id],
        };
        warnings.push((crate::leaves::of(i, sound), row));
    }
    // Stable: inside a level the order above and of the table. Each row by its own decision: two sockets have the same id, and only one of them may say why.
    let mut all: Vec<_> = out
        .into_iter()
        .map(|r| (crate::leaves::Leaves::No, r))
        .chain(warnings)
        .collect();
    all.sort_by_key(|(around, r)| {
        (
            r.id != NO_VIEW_ROW.id,
            r.level != Level::Normal,
            std::cmp::Reverse(*around),
            r.level,
        )
    });
    all.into_iter().map(|(_, r)| r).collect()
}

/// A line of "Good to know", under the permissions: a sentence in bold, what follows it, and the long explanation behind its link.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Know {
    /// `limited` or `x11`.
    pub key: &'static str,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub more: String,
    /// Whether `text` says that programs start outside the protection.
    #[serde(skip)]
    pub says_outside: bool,
}

/// What a person should know of an app that opens protected: why its protection is limited, in one line also when there are more reasons (the explanation has them all), and X11.
pub fn know(
    lang: Option<&Catalog>,
    items: &[Item],
    limited: bool,
    sound: crate::soundserver::Sound,
) -> Vec<Know> {
    use crate::leaves::{reason, Reason};
    use crate::messages as m;
    let say = |t: &'static str| tr_in(lang, t).into_owned();
    let mut why: Vec<(Reason, &Item)> = (items.iter())
        .filter_map(|i| Some((reason(i, sound)?, i)))
        .collect();
    why.sort_by_key(|w| w.0);
    let mut out = Vec::new();
    if let (true, Some((first, _))) = (limited, why.first()) {
        let text = say(match first {
            Reason::Programs => m::KNOW_PROGRAMS,
            Reason::Starts => m::KNOW_STARTS,
            Reason::Controls => m::KNOW_CONTROLS,
            Reason::Sound => m::KNOW_SOUND,
            Reason::Files => m::KNOW_FILES,
            Reason::Might => m::KNOW_MIGHT,
        });
        let long = why.iter().map(|(_, i)| {
            let (title, text) = warning(lang, i, sound);
            let said = [title, text, i.detail.clone()];
            let said: Vec<&str> = said.iter().map(|s| s.trim_end_matches('.')).collect();
            let said: Vec<&str> = said.into_iter().filter(|s| !s.is_empty()).collect();
            format!("{}.", said.join(". "))
        });
        out.push(Know {
            key: "limited",
            title: say(m::KNOW_LIMITED),
            // The sounds are the one reason that the person can turn off.
            text: if *first == Reason::Sound {
                text
            } else {
                format!("{text} {}", say(m::KNOW_ALWAYS))
            },
            detail: long.collect::<Vec<_>>().join("\n\n"),
            more: say(m::KNOW_MORE),
            says_outside: matches!(first, Reason::Programs | Reason::Sound | Reason::Might),
        });
    }
    if let Some(i) = items.iter().find(|i| i.id == "x11") {
        out.push(Know {
            key: "x11",
            title: say(m::KNOW_X11),
            text: say(m::KNOW_X11_TEXT),
            detail: i.detail.clone(),
            more: say(m::KNOW_MORE),
            says_outside: false,
        });
    }
    out
}

const SHORT_AND: &str = "{first} and {last}";
const SHORT_FOLDERS_WRITE: &str = "Read, change and delete the files in {folders}";
const SHORT_FOLDERS_READ: &str = "Read the files in {folders}";
const SHORT_INTERNET: &str = "Use the internet";
const SHORT_WINDOWS: &str = "Show its windows and use the graphics card";
const SHORT_FILES: &str = "Open the files you choose";
const SHORT_SOUND_OPEN_TEXT: &str =
    "It can use the microphone, hear other apps and make the sound system load other components.";
/// The end of the text of a permission that lets the app get around the protection, and of one that may: why the row "Protection" says "Limited".
const LEAVES: &str = "This way it can start programs outside the protection.";
const MAY_LEAVE: &str = "This way it might start programs outside the protection.";
/// The texts above, and the names of the folders, for the template of the translations.
const SHORT_TEXTS: &[&str] = &[
    SHORT_AND,
    SHORT_FOLDERS_WRITE,
    SHORT_FOLDERS_READ,
    SHORT_INTERNET,
    SHORT_WINDOWS,
    SHORT_FILES,
    SHORT_SOUND_OPEN_TEXT,
    LEAVES,
    MAY_LEAVE,
    "Documents",
    "Downloads",
    "Music",
    "Pictures",
    "Videos",
];

/// The row that makes `id` unnecessary when the old version had it for the same subject.
fn covered_by(id: &str) -> Option<&'static str> {
    match id {
        "outside-on-request" => Some("outside"),
        "x11-fallback" => Some("x11"),
        "folder-read" => Some("folder-write"),
        "home-path-read" => Some("home-path-write"),
        "home-secret-read" => Some("home-secret-write"),
        "home-all-read" => Some("home-all-write"),
        "home-wide-read" => Some("home-wide-write"),
        _ => None,
    }
}

/// The items of `new` that `old` did not have: a permission turned on, a new subject (a port, a folder, a path, a socket, a scheme), or a read
/// raised to a write. An item that only goes away, or goes down, is not listed.
pub fn added(old: &Manifest, new: &Manifest) -> Vec<Item> {
    added_in(i18n::current(), old, new)
}

/// `added`, with what only the files of the two versions tell: `sockets` is true when the new one opens the abstract sockets of the session and the installed one does not.
fn added_with(lang: Option<&Catalog>, old: &Manifest, new: &Manifest, sockets: bool) -> Vec<Item> {
    let mut out = added_in(lang, old, new);
    if sockets {
        out.push(item(lang, "session-sockets", vec![]));
    }
    out
}

/// A socket of the bus, of PipeWire or of sound that `new` lists and `old` does not: they share one row, but the bus of the system is not the one of the session, and the
/// socket of the manager tools of PipeWire (`-manager`) gives more than the other, so the other after it is not new.
fn more_sockets(old: &Manifest, new: &Manifest, of: impl Fn(&str) -> bool) -> bool {
    let list = |m: &Manifest| -> Vec<String> {
        let all = m.permissions.iter().flat_map(|p| p.sockets_allow.iter());
        // One socket written in two ways is one socket.
        let one = |s: &String| match s.strip_prefix("/var/run/") {
            Some(rest) => format!("/run/{rest}"),
            None => s.replace("${XDG_RUNTIME_DIR}", "$XDG_RUNTIME_DIR"),
        };
        all.flatten().map(one).filter(|s| of(s)).collect()
    };
    let had = list(old);
    let covered = |s: &String| had.contains(s) || had.contains(&format!("{s}-manager"));
    !list(new).iter().all(covered)
}

/// `added`, shown in `lang`. The two manifests are compared in English: the subjects of some rows are words that the catalog translates (the
/// categories of `devices`), and an old list in English never matches a new one in another language.
fn added_in(lang: Option<&Catalog>, old: &Manifest, new: &Manifest) -> Vec<Item> {
    let (o, n, shown) = (
        items_in(None, old),
        items_in(None, new),
        items_in(lang, new),
    );
    let mut out = Vec::new();
    // Two rows have one word for two things, and going from the lesser to the greater is new. Sound: the server of Panpak (`audio = true`), or the socket of the session.
    // X11: the socket alone, or `x11 = true`, which also gives the key of the display and may open the abstract sockets.
    let has_field = |m: &Manifest, f: fn(&Permissions) -> Option<bool>| {
        m.permissions.as_ref().and_then(f) == Some(true)
    };
    let session_sound = |m: &Manifest, items: &[Item]| {
        items.iter().any(|i| i.id == "audio") && !has_field(m, |p| p.audio)
    };
    // Another socket with the name of the one of sound may be of another service, so it asks, also beside `audio = true`: where Panpak has no sound server the
    // app gets every socket that it lists. Only the socket of sound itself gives nothing beyond `audio`.
    let both_audio = has_field(old, |p| p.audio) && has_field(new, |p| p.audio);
    let more_native = more_sockets(old, new, |s| {
        crate::is_pulse_socket(s) && !(both_audio && s == "$XDG_RUNTIME_DIR/pulse/native")
    });
    let more_sound = more_native || session_sound(new, &n) && !session_sound(old, &o);
    let x11 = |m: &Manifest| m.permissions.as_ref().is_some_and(Permissions::has_x11);
    // Another server of X11 has other windows: its socket is new also beside the first.
    // From `x11 = true` alone to one socket alone the server is taken as the same, without its key.
    let listed = |m: &Manifest| -> usize {
        let all = m.permissions.iter().flat_map(|p| p.sockets_allow.iter());
        all.flatten()
            .filter(|s| crate::leaves::is_x11_socket(s))
            .count()
    };
    let may = |m: &Manifest| {
        m.permissions
            .as_ref()
            .is_some_and(Permissions::may_have_x11)
    };
    let one_alone = x11(old) && listed(old) == 0 && !may(new) && listed(new) == 1;
    let more_server = !one_alone && more_sockets(old, new, crate::leaves::is_x11_socket);
    let more_x11 = x11(new) && !x11(old) || more_server;
    let fallback = |m: &Manifest| {
        m.permissions
            .as_ref()
            .is_some_and(Permissions::x11_fallback)
    };
    let more_fallback = !x11(old) && !fallback(old);
    // The whole network covers any list of ports, and the note about the other traffic: going from it to ports takes nothing away.
    let had_whole_network = o.iter().any(|x| x.id == "network-any");
    // A converted app that was closed when its own sandbox did not come on, and is not any more (`inner_sandbox_else`, PANPAK-FORMAT.md §3.1.13).
    let goes_on = crate::inner_sandbox::goes_on;
    let less_strict = !goes_on(old) && goes_on(new);
    let more_bus = more_sockets(old, new, crate::is_bus_socket);
    let more_pipewire = more_sockets(old, new, crate::is_pipewire_socket);
    // The two lists come from the same manifest, so they have the same rows in the same order; a row that sorted or merged translated subjects would break that.
    debug_assert!(
        n.len() == shown.len()
            && n.iter()
                .zip(&shown)
                .all(|(a, b)| a.id == b.id && a.subjects.len() == b.subjects.len()),
        "the rows of one manifest differ between two languages"
    );
    for (it, mut show) in n.into_iter().zip(shown) {
        if had_whole_network
            && matches!(
                it.id,
                "network-connect" | "network-listen" | "network-other"
            )
        {
            continue;
        }
        let has = |id: &str, s: &str| {
            o.iter()
                .any(|x| x.id == id && (s.is_empty() || x.subjects.iter().any(|y| y == s)))
        };
        if it.subjects.is_empty() {
            let more = match it.id {
                "audio" => more_sound,
                "x11" => more_x11,
                "x11-fallback" => more_fallback,
                "desktop-bus" => more_bus,
                "pipewire" => more_pipewire,
                _ => false,
            };
            // A read of the whole home after a write of it goes down, so it is not new.
            if more || !has(it.id, "") && !covered_by(it.id).is_some_and(|c| has(c, "")) {
                out.push(show);
            }
            continue;
        }
        // A list of subjects (ports, or one name): keep only the subjects that are new, in the words of `lang`.
        let fresh: Vec<String> = it
            .subjects
            .iter()
            .zip(&show.subjects)
            .filter(|(s, _)| {
                (it.id == "inner-sandbox" && less_strict)
                    || !has(it.id, s) && !covered_by(it.id).is_some_and(|c| has(c, s))
            })
            .map(|(_, w)| w.clone())
            .collect();
        if fresh.is_empty() {
            continue;
        }
        if fresh.len() != show.subjects.len() {
            show = item(lang, show.id, fresh);
        }
        out.push(show);
    }
    // The app gives up its own sandbox: a hostile page that breaks into it reaches all that the app reaches.
    let own = |m: &Manifest| {
        m.permissions
            .as_ref()
            .is_some_and(|p| p.inner_sandbox.is_some())
    };
    if own(old) && !own(new) {
        out.push(item(lang, "web-pages-open", vec![]));
    }
    out
}

/// The highest level of a list of items, if there is one.
pub fn top_level(items: &[Item]) -> Option<Level> {
    items.iter().map(|i| i.level).max()
}

/// What the sandbox of this system enforces: the isolated view (bubblewrap), the Landlock version and the seccomp filter. A sentence about what an app
/// cannot do is shown only when this system keeps it (see THREAT-MODEL.md, section on socket isolation), and the first line of the summary says what the
/// system takes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enforced {
    pub view: bool,
    pub abi: Option<landlock::ABI>,
    /// The kernel can install a seccomp filter; without it apps do not start (PANPAK-E3002).
    pub seccomp: bool,
    /// What the apps with `audio` get in the isolated view: the sound server of Panpak, which keeps them from the streams of other programs
    /// and from module loading, or the socket of the session (`soundserver::sound_state`, PANPAK-FORMAT.md §9.2).
    pub sound: crate::soundserver::Sound,
}

/// What this system takes away from the isolation that the permissions describe, the first case that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemLimit {
    /// No Landlock (PANPAK-E3001) or no seccomp filter (PANPAK-E3002): apps do not start.
    AppsDoNotStart,
    /// No isolated view: only a package converted from an AppImage starts, without isolation and after the person allowed it.
    NoView,
    /// The view, but a kernel below Landlock V6: abstract Unix sockets and signals are not scoped.
    FewerProtections,
    /// Every layer that the summary counts on.
    None,
}

impl Enforced {
    /// The layers of this system.
    pub fn detect() -> Enforced {
        Enforced {
            view: crate::view_status().usable(),
            abi: crate::detect_abi().ok(),
            seccomp: crate::seccomp::kernel_supports(),
            sound: crate::soundserver::sound_state(
                std::env::var_os("XDG_RUNTIME_DIR")
                    .map(std::path::PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .as_deref(),
            ),
        }
    }
    /// What this system takes away; the order is the order of the summary.
    pub fn limit(self) -> SystemLimit {
        match self.abi {
            None => SystemLimit::AppsDoNotStart,
            _ if !self.seccomp => SystemLimit::AppsDoNotStart,
            _ if !self.view => SystemLimit::NoView,
            Some(a) if a < landlock::ABI::V6 => SystemLimit::FewerProtections,
            Some(_) => SystemLimit::None,
        }
    }
    /// What an app with `audio` gets: without the isolated view, the socket of the session.
    pub fn sound_here(self) -> crate::soundserver::Sound {
        if self.view {
            self.sound
        } else {
            crate::soundserver::Sound::Session
        }
    }
    /// Abstract Unix sockets outside the sandbox cannot be reached (Landlock V6 scope; `x11 = true` turns it off).
    fn abstract_blocked(self, x11: bool) -> bool {
        !x11 && self.abi.is_some_and(|a| a >= landlock::ABI::V6)
    }
}

/// What the app cannot do, in short sentences, from the permissions it does not have, and only what this system enforces. Without the isolated
/// view none is said, whatever the kernel: there only a package converted from an AppImage starts, as Very high risk (PANPAK-FORMAT.md §9.2).
pub fn cannot(lang: Option<&Catalog>, man: &Manifest, enf: Enforced) -> Vec<String> {
    let p = man.permissions.clone();
    let has = |f: &dyn Fn(&Permissions) -> bool| p.as_ref().is_some_and(f);
    // An app that is "Limited" can start programs outside its view, or might, and one that asks for full access may get it: no sentence about what it cannot do holds.
    // One that has it on request does not ask: the sentences hold until it has it, which the caller knows.
    if (crate::fullaccess::asks(man) && !crate::fullaccess::on_request(man))
        || crate::leaves::any(&items_in(None, man), sound_of(man, enf)) != crate::leaves::Leaves::No
    {
        return Vec::new();
    }
    // Without the view nothing is promised: what Landlock still does there is described in THREAT-MODEL.md KL-4, as a fact and not as a promise.
    if !enf.view {
        return Vec::new();
    }
    let list = |v: &Option<Vec<String>>| v.as_ref().is_some_and(|l| !l.is_empty());
    let net = has(&|p| {
        p.network == Some(true)
            || !ports(&p.network_allow_tcp).is_empty()
            || !ports(&p.network_bind_tcp).is_empty()
    });
    // The file services of the system open any file of the user, so the app that has them is not told that it cannot see the personal files.
    let homes = has(&|p| {
        p.home_paths.as_ref().is_some_and(|h| !h.is_empty())
            || p.gvfs == Some(true)
            || p.home.is_some()
            || p.host_files.is_some()
    });
    // The programs of the person: the app sees their command lines and can end them.
    let processes = has(&|p| p.processes == Some(true));
    let agent = has(&|p| p.ssh_agent == Some(true));
    let dirs = has(&|p| p.xdg_dirs.as_ref().is_some_and(|d| !d.is_empty()));
    let socks = has(&|p| list(&p.sockets_allow));
    let x11 = has(&|p| {
        p.may_have_x11()
            || p.sockets_allow
                .iter()
                .flatten()
                .any(|s| crate::leaves::is_x11_socket(s))
    });
    // The sound server of Panpak: its clients can end the streams of other programs (THREAT-MODEL.md KL-30). Any other sound makes the app "Limited".
    let audio = has(&|p| p.audio == Some(true));
    // In the view the path sockets that the app does not list are not there; with the abstract sockets closed by the Landlock scope too, the
    // session bus, the X server and the agents are out of reach.
    let sockets_closed = enf.abstract_blocked(x11);
    let mut out = Vec::new();
    if !net {
        // The view puts the app in a network namespace of its own, so nothing leaves.
        out.push("It cannot use the internet or the network.");
    }
    if !homes {
        // The file rules of Landlock are always on: the runtime does not start an app without them.
        out.push(if dirs {
            "It cannot see your files outside the folders above."
        } else {
            "It cannot see your documents, photos or other personal files."
        });
    }
    if !x11 && !processes && sockets_closed {
        out.push("It cannot watch other apps or read what you type in them.");
    }
    if !processes && sockets_closed && !audio {
        out.push("It cannot control your other apps or the services of your desktop.");
    }
    if !audio {
        out.push("It cannot record sound.");
    }
    if !homes && !socks && !agent && sockets_closed {
        out.push("It cannot read your passwords, keys or the saved logins of other programs.");
    }
    out.into_iter()
        .map(|s| tr_in(lang, s).into_owned())
        .collect()
}

/// How a terminal is written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub unicode: bool,
    pub color: bool,
}

impl Style {
    pub const PLAIN: Style = Style {
        unicode: false,
        color: false,
    };

    /// From the environment: Unicode when the locale is UTF-8 and `TERM` is not `dumb`; color on a terminal when `NO_COLOR` is not set.
    pub fn detect(stdout_is_terminal: bool) -> Style {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let dumb = var("TERM").is_none_or(|t| t == "dumb");
        let loc = var("LC_ALL")
            .or_else(|| var("LC_CTYPE"))
            .or_else(|| var("LANG"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let utf8 = loc.contains("utf-8") || loc.contains("utf8");
        Style {
            unicode: utf8 && !dumb,
            color: stdout_is_terminal && !dumb && std::env::var_os("NO_COLOR").is_none(),
        }
    }
}

fn paint(style: Style, level: Level, s: &str) -> String {
    if !style.color {
        return s.to_string();
    }
    let code = match level {
        Level::Normal => "32",
        Level::Attention => "33",
        Level::High => "1;31",
        Level::NotIsolated => "1;35",
    };
    format!("\x1b[{code}m{s}\x1b[0m")
}

/// One line for an item: the mark and the word of the level (never the color alone), the glyph, the sentence.
pub fn render_item(lang: Option<&Catalog>, style: Style, it: &Item) -> String {
    // The mark and the word together, so that the sentences start in one column whatever the length of the mark.
    let label = |l: Level| format!("{} {}", l.mark(), l.word(lang));
    let width = [
        Level::Normal,
        Level::Attention,
        Level::High,
        Level::NotIsolated,
    ]
    .iter()
    .map(|l| label(*l).chars().count())
    .max()
    .unwrap_or(0);
    let plain = label(it.level);
    let pad = " ".repeat(width.saturating_sub(plain.chars().count()));
    let tag = paint(style, it.level, &plain);
    let glyph = if style.unicode {
        format!("{} ", it.glyph)
    } else {
        String::new()
    };
    format!("{tag}{pad}  {glyph}{}", it.text)
}

/// The first row of an app that runs without isolation on this system: nothing below it holds without that being said. `allowed`: the person said yes to it.
pub fn add_no_view_row(
    lang: Option<&Catalog>,
    items: &mut Vec<Item>,
    enf: Enforced,
    starts_without_view: bool,
    allowed: bool,
) {
    if enf.limit() != SystemLimit::NoView || !starts_without_view {
        return;
    }
    let mut row = item(lang, NO_VIEW_ROW.id, vec![]);
    if allowed {
        row.text = tr_in(lang, NO_VIEW_ALLOWED_TEXT).into_owned();
    }
    items.insert(0, row);
}

/// The items as the command line says them: the warnings with the words of the window, those that say why the protection is "Limited" first.
pub fn with_warnings(
    lang: Option<&Catalog>,
    mut items: Vec<Item>,
    sound: crate::soundserver::Sound,
) -> Vec<Item> {
    for i in items.iter_mut().filter(|i| i.level > Level::Normal) {
        let named = SHORT_ROWS.iter().any(|s| s.id == i.id);
        if named || crate::leaves::of(i, sound) != crate::leaves::Leaves::No {
            let (title, text) = warning(lang, i, sound);
            i.text = if title.is_empty() {
                text
            } else {
                format!("{title}. {text}")
            };
        }
    }
    // Stable: the most serious first, as they come.
    items.sort_by_key(|i| std::cmp::Reverse(crate::leaves::of(i, sound)));
    items
}

/// What a new version asks for more than the installed one, for a terminal: the line of the protection when the new permissions make it "Limited", and each of them.
pub fn render_added(
    lang: Option<&Catalog>,
    style: Style,
    old: &Manifest,
    new: &Manifest,
    sockets: bool,
    enf: Enforced,
) -> (Option<String>, Vec<String>) {
    // Where the computer lacks more, the protection has a worse word than "Limited", and the new version does not change it.
    let limited =
        |m: &Manifest| crate::protection::of(None, m, enf, false, None, None).key == "limited";
    let added = with_warnings(
        lang,
        added_with(lang, old, new, sockets),
        sound_of(new, enf),
    );
    let line = (!added.is_empty() && limited(new) && !limited(old))
        .then(|| crate::protection::limited_line(lang));
    let rows = added.iter().map(|a| render_item(lang, style, a)).collect();
    (line, rows)
}

/// What the block of the command line needs beside the manifest and the computer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Shown<'a> {
    /// The system serves the file permissions (`documents_available`).
    pub documents: bool,
    /// `outside::starts_without_view`.
    pub starts: bool,
    /// The date on which the person allowed the installed app of that id to start without the view.
    pub allowed: Option<&'a str>,
    /// The date on which the person gave the installed app of that id full access, when it has it now.
    pub full: Option<&'a str>,
    /// How the app gets full access (`FULL_ACCESS_WILL_ASK` or `FULL_ACCESS_HOW`), for one that can have it.
    pub full_how: Option<&'static str>,
    /// X11 opens the abstract sockets for this app here (`set_x11_detail`).
    pub x11_sockets_open: bool,
    /// Each permission is followed by what it means.
    pub explain: bool,
}

/// The whole block for a manifest: the protection, what the app can do, and what it cannot. The warnings have the words of the window and are right under the protection,
/// the ones that say why it is "Limited" first.
pub fn render_block(
    lang: Option<&Catalog>,
    style: Style,
    man: &Manifest,
    enf: Enforced,
    shown: Shown,
) -> Vec<String> {
    let Shown {
        documents,
        starts,
        allowed,
        full,
        full_how,
        explain,
        ..
    } = shown;
    let sound = sound_of(man, enf);
    let mut its = items_with(lang, man, documents);
    set_x11_detail(lang, &mut its, shown.x11_sockets_open);
    set_audio_detail(lang, &mut its, enf, man);
    let mut its = with_warnings(lang, its, sound);
    if full.is_none() {
        add_no_view_row(lang, &mut its, enf, starts, allowed.is_some());
    }
    let mut out = crate::protection::of(lang, man, enf, starts, allowed, full).lines(lang, enf);
    if full.is_none() && enf.limit() == SystemLimit::NoView && starts {
        out.push(tr_in(lang, NO_VIEW_LINE).into_owned());
    }
    if its.is_empty() {
        out.push(tr_in(lang, "It asks for nothing beyond its own private folders.").into_owned());
    } else {
        out.push(tr_in(lang, "What it can do:").into_owned());
        for i in &its {
            out.push(format!("  {}", render_item(lang, style, i)));
            if explain && !i.detail.is_empty() {
                out.push(format!("        {}", i.detail));
            }
            if let (true, None, Some(how)) = (i.id.starts_with("outside"), full, full_how) {
                let how = tr_in(lang, how);
                let how = fill(&how, &[("id", man.app.id.clone())]);
                out.push(format!("        {how}"));
            }
        }
    }
    let no = cannot(lang, man, enf);
    if !no.is_empty() && full.is_none() {
        out.push(tr_in(lang, "What it cannot do:").into_owned());
        out.extend(no.iter().map(|s| format!("  - {s}")));
    }
    out
}

/// The count for `list`: the highest level and the number of permissions, such as `Attention, 4 permissions`; `none` for no permission.
pub fn short_summary(lang: Option<&Catalog>, items: &[Item]) -> String {
    match top_level(items) {
        None => tr_in(lang, "none").into_owned(),
        Some(l) => {
            // The note on the other traffic is a row under the ports, not a permission of its own.
            let n = items.iter().filter(|i| i.id != "network-other").count() as u64;
            let count = fill(
                &trn_in(lang, "{n} permission", "{n} permissions", n),
                &[("n", n.to_string())],
            );
            format!("{}, {count}", l.word(lang))
        }
    }
}

/// The table as Markdown, in English, for the README, with the words that `install` shows: a warning has a name. `panpak permissions --markdown` prints it.
pub fn markdown() -> String {
    let mut s = String::from("| Level | What the app may do | What it means |\n|---|---|---|\n");
    for r in ROWS {
        let text = match SHORT_ROWS.iter().find(|s| s.id == r.id) {
            // What it says depends on the service: the one of a service that Panpak does not know.
            Some(s) if r.id == "socket" => format!("**{}.** {SOCKET_UNKNOWN}", s.title),
            Some(s) => format!("**{}.** {}", s.title, s.text),
            None => r.text.to_string(),
        };
        s.push_str(&format!(
            "| {} {} | {} | {} |\n",
            r.level.mark().replace('[', "\\[").replace(']', "\\]"),
            r.level.word(None),
            text.replace("{subject}", "*x*"),
            r.detail
        ));
    }
    s
}

/// Every message of this module that a catalog translates, for the template and its test.
pub fn msgids() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = vec![
        "Normal",
        "Attention",
        "High risk",
        "Very high risk",
        NO_VIEW_LINE,
        NO_VIEW_ROW.text,
        NO_VIEW_ALLOWED_TEXT,
        AUDIO_CONTAINED,
        X11_SOCKETS_OPEN,
        "It asks for nothing beyond its own private folders.",
        "What it can do:",
        "What it cannot do:",
        "none",
        "{n} permission",
        crate::messages::FRONT_APPS_ONE,
        "It cannot use the internet or the network.",
        "It cannot see your files outside the folders above.",
        "It cannot see your documents, photos or other personal files.",
        "It cannot watch other apps or read what you type in them.",
        "It cannot control your other apps or the services of your desktop.",
        "It cannot record sound.",
        "It cannot read your passwords, keys or the saved logins of other programs.",
        "This update asks for more than the version you have:",
        "This package asks for more than the version you have:",
        "If you do not accept, you stay on the current version.",
        "Accept them?",
    ];
    v.extend_from_slice(crate::messages::ALL);
    v.extend_from_slice(SHORT_TEXTS);
    v.extend(SHORT_ROWS.iter().flat_map(|s| [s.title, s.text, s.more]));
    v.extend(SERVICES.iter().map(|p| service_text(p)));
    for r in ROWS.iter().chain(&WIDER_ROWS) {
        v.push(r.text);
        if !r.detail.is_empty() {
            v.push(r.detail);
        }
    }
    v.sort_unstable();
    v.dedup();
    v
}

/// The plural forms of the template: msgid and msgid_plural.
pub const PLURALS: &[(&str, &str)] = &[
    ("{n} permission", "{n} permissions"),
    (
        crate::messages::FRONT_APPS_ONE,
        crate::messages::FRONT_APPS_MANY,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every permission that a manifest can ask for, each alone. A new field of `Permissions` does not compile here until it has its case.
    fn one_manifest_for_each_permission() -> Vec<(&'static str, String)> {
        let Permissions {
            x11: _,
            network: _,
            network_allow_tcp: _,
            network_bind_tcp: _,
            audio: _,
            sockets_allow: _,
            home_paths: _,
            xdg_dirs: _,
            notifications: _,
            tray: _,
            mpris: _,
            devices: _,
            exec_written: _,
            gvfs: _,
            printing: _,
            // Not a permission: every name is the app's own on its private bus, so it gives nothing and has no row (PANPAK-FORMAT.md §3.1.5).
            dbus_own: _,
            inner_sandbox: _,
            // Not a permission: what `inner_sandbox` does where it cannot come on (PANPAK-FORMAT.md §3.1.13); the row of `inner_sandbox` says it.
            inner_sandbox_else: _,
            host: _,
            home: _,
            processes: _,
            host_files: _,
            ssh_agent: _,
        } = Permissions::default();
        let mut all: Vec<(&'static str, String)> = [
            ("x11", "x11 = true"),
            ("x11 as a fallback", "x11 = \"fallback\""),
            ("network", "network = true"),
            (
                "network_allow_tcp",
                "network = true\nnetwork_allow_tcp = [443]",
            ),
            (
                "network_bind_tcp",
                "network = true\nnetwork_bind_tcp = [8080]",
            ),
            ("audio", "audio = true"),
            ("sockets_allow", "sockets_allow = [\"/run/some/service\"]"),
            (
                "sockets_allow, the bus",
                "sockets_allow = [\"$XDG_RUNTIME_DIR/bus\"]",
            ),
            (
                "sockets_allow, PipeWire",
                "sockets_allow = [\"$XDG_RUNTIME_DIR/pipewire-0\"]",
            ),
            ("notifications", "notifications = true"),
            ("tray", "tray = true"),
            ("mpris", "mpris = true"),
            ("devices, gamepad", "devices = [\"gamepad\"]"),
            ("devices, camera", "devices = [\"camera\"]"),
            ("exec_written", "exec_written = true"),
            ("gvfs", "gvfs = true"),
            ("printing", "printing = true"),
            ("inner_sandbox", "inner_sandbox = \"chromium\""),
            ("host", "host = \"always\""),
            ("host, on request", "host = \"on-request\""),
            ("home, rw", "home = \"rw\""),
            ("home, ro", "home = \"ro\""),
            ("processes", "processes = true"),
            ("host_files", "host_files = \"ro\""),
            ("ssh_agent", "ssh_agent = true"),
        ]
        .map(|(n, t)| (n, format!("[permissions]\n{t}\n")))
        .to_vec();
        for access in ["ro", "rw"] {
            for path in ["Notes", ".ssh", "."] {
                all.push((
                    "home_paths",
                    format!(
                        "[[permissions.home_paths]]\npath = \"{path}\"\naccess = \"{access}\"\n"
                    ),
                ));
            }
            for name in crate::userdirs::XDG_DIR_NAMES {
                all.push((
                    "xdg_dirs",
                    format!("[[permissions.xdg_dirs]]\nname = \"{name}\"\naccess = \"{access}\"\n"),
                ));
            }
        }
        all.push(("a link", "[desktop]\nschemes = [\"example\"]\n".into()));
        all
    }

    const SOUND: crate::soundserver::Sound = crate::soundserver::Sound::Contained;

    #[test]
    fn a_limited_protection_says_the_first_reason_that_holds() {
        use crate::messages as m;
        use crate::soundserver::Sound;
        let one = |id, s: &[&str]| item(None, id, s.iter().map(|s| s.to_string()).collect());
        let all = [
            one("socket", &["$HOME/unknown.sock"]),
            one("gvfs", &[]),
            one("audio", &[]),
            one("socket", &["$XDG_RUNTIME_DIR/.ydotool_socket"]),
            one("home-all-write", &[]),
            one("desktop-bus", &[]),
        ];
        let words = [
            m::KNOW_MIGHT,
            m::KNOW_FILES,
            m::KNOW_SOUND,
            m::KNOW_CONTROLS,
            m::KNOW_STARTS,
            m::KNOW_PROGRAMS,
        ];
        for (n, first) in words.into_iter().enumerate() {
            let said = know(None, &all[..=n], true, Sound::Session);
            assert_eq!(said.len(), 1);
            assert!(said[0].text.starts_with(first), "{first}: {}", said[0].text);
            // Only the sounds can be turned off.
            let always = said[0].text.ends_with(m::KNOW_ALWAYS);
            assert_eq!(always, first != m::KNOW_SOUND);
            // The explanation has every reason.
            assert_eq!(said[0].detail.split("\n\n").count(), n + 1);
        }
        assert!(know(None, &all, false, Sound::Session).is_empty());
        assert!(know(None, &[one("network-any", &[])], true, Sound::Session).is_empty());
    }

    /// The permissions that the rows say are those of the package: none is missing and none is made up. "Shows its windows" is the one row that no permission asks.
    fn window_says(items: &[Item]) -> Vec<ShortRow> {
        let rows = short_rows(None, items, true, SOUND, true);
        let have: std::collections::BTreeSet<_> =
            rows.iter().flat_map(|r| r.says.clone()).collect();
        let want: std::collections::BTreeSet<_> = items.iter().map(|i| i.id).collect();
        assert_eq!(have, want, "a permission has no row in the window");
        for i in items {
            // What it is about is said too: the folder, the port, the path.
            let row = rows.iter().find(|r| r.says.contains(&i.id)).unwrap();
            assert!(!row.text.is_empty() && !row.icon.is_empty(), "{}", i.id);
            for s in &i.subjects {
                assert!(
                    i.id == "inner-sandbox" || rows.iter().any(|r| r.text.contains(s.as_str())),
                    "{}: {s} is not in the window",
                    i.id
                );
            }
        }
        rows
    }

    #[test]
    fn every_permission_of_a_package_has_a_row_in_the_window() {
        let mut together = Vec::new();
        for (name, text) in one_manifest_for_each_permission() {
            let items = items_in(None, &man(&text));
            assert!(
                !items.is_empty(),
                "{name}: the package asks for it and nothing says so: {text}"
            );
            window_says(&items);
            together.extend(items);
        }
        window_says(&together);
        // The rows of the table that no manifest above gives are known.
        let seen: std::collections::BTreeSet<_> = together.iter().map(|i| i.id).collect();
        let other: Vec<_> = ROWS
            .iter()
            .map(|r| r.id)
            .filter(|id| !seen.contains(id))
            .collect();
        assert_eq!(other, ["files-chosen", "launch-files", "files-dropped"]);
    }

    /// The two places that say it, for each permission alone, for all of them together, and with each sound server: a row of a permission that ends with the sentence, and
    /// the decision that the row "Protection" takes.
    /// What a manifest gives in every place that says it: the row "Protection", the rows of the window, the block of the command line.
    fn says(m: &Manifest, enf: Enforced) -> (crate::protection::State, Vec<ShortRow>, Vec<String>) {
        let mut items = items_with(None, m, true);
        set_audio_detail(None, &mut items, enf, m);
        (
            crate::protection::of(None, m, enf, false, None, None),
            short_rows(None, &items, true, sound_of(m, enf), true),
            render_block(
                None,
                Style::PLAIN,
                m,
                enf,
                Shown {
                    documents: true,
                    ..Shown::default()
                },
            ),
        )
    }

    /// The maintainer's rule of 2026-12-23. The lists are written by hand, so that they do not come from the code that they check.
    #[test]
    fn limited_is_only_for_what_gets_around_the_protection_and_never_said_on() {
        let sockets = |s: &str| format!("sockets_allow = [\"{s}\"]");
        let home = |p: &str| format!("[[permissions.home_paths]]\npath = \"{p}\"\naccess = \"rw\"");
        for (key, asks) in [
            ("limited", sockets("$XDG_RUNTIME_DIR/bus")),
            ("limited", sockets("/run/docker.sock")),
            ("limited", sockets("/var/run/docker.sock")),
            ("limited", sockets("$XDG_RUNTIME_DIR/podman/podman.sock")),
            ("limited", sockets("$XDG_RUNTIME_DIR/systemd/private")),
            ("limited", sockets("/run/libvirt/libvirt-sock")),
            ("limited", sockets("/tmp/.ydotool_socket")),
            ("limited", sockets("/tmp/tmux-1000/default")),
            ("limited", sockets("/run/a-service-that-nobody-knows")),
            ("limited", sockets("$XDG_RUNTIME_DIR/pipewire-0")),
            // A request: the app opens protected until the person gives it (the maintainer, 2026-12-28).
            ("on", "host = \"always\"".into()),
            ("limited", "home = \"rw\"".into()),
            ("limited", "gvfs = true".into()),
            ("limited", home(".")),
            ("limited", home(".bashrc")),
            ("limited", home(".config/sway")),
            ("on", "x11 = true".into()),
            ("on", sockets("/tmp/.X11-unix/X0")),
            ("on", sockets("/run/mpd/socket")),
            ("limited", sockets("$HOME/mpd/socket")),
            ("limited", sockets("$XDG_RUNTIME_DIR/pulse/native")),
            ("limited", home("Applications")),
            (
                "on",
                "network = true\naudio = true\nnotifications = true\nprinting = true\nx11 = true"
                    .into(),
            ),
            ("on", "home = \"ro\"".into()),
            ("on", "processes = true".into()),
            ("limited", "ssh_agent = true".into()),
            ("limited", sockets("$XDG_RUNTIME_DIR/ssh-agent.socket")),
            ("limited", home("AppImages")),
            ("limited", home("Desktop")),
            ("on", "exec_written = true".into()),
            ("on", "inner_sandbox = \"chromium\"".into()),
            ("on", home("Notes")),
            ("on", String::new()),
        ] {
            for x11 in ["", "x11 = true\n"] {
                if !x11.is_empty() && asks.contains("x11 = true") {
                    continue;
                }
                let m = man(&format!("[permissions]\n{x11}{asks}\n"));
                for abi in [ABI::V9, ABI::V5] {
                    let enf = Enforced {
                        abi: Some(abi),
                        ..ALL
                    };
                    let (state, _, block) = says(&m, enf);
                    let want = match key {
                        "on" if abi < ABI::V6 => "partial",
                        k => k,
                    };
                    assert_eq!(state.key, want, "{asks} {x11} {abi:?}");
                    assert_eq!(block[0], format!("Protection: {}", state.text), "{asks}");
                }
            }
        }
    }

    /// For each permission alone and for all of them together, with each sound server: "Limited" has a warning that says why, it comes before the other warnings, and no
    /// other app has that sentence. In the window and on the command line.
    #[test]
    fn an_app_that_is_limited_has_the_warning_that_says_why_before_the_others() {
        use crate::soundserver::Sound;
        let mut all = one_manifest_for_each_permission();
        for s in SERVICES {
            for x11 in ["", "x11 = true\nexec_written = true\n"] {
                all.push((
                    "a service",
                    format!("[permissions]\n{x11}sockets_allow = [\"{s}\"]\n"),
                ));
            }
        }
        all.push(("nothing", "[permissions]\n".into()));
        // Several of one kind, the harmless one first in the manifest.
        for s in [
            "\"/run/mpd/socket\", \"/run/docker.sock\"",
            "\"/tmp/.X11-unix/X0\", \"/run/docker.sock\"",
            "\"/run/mpd/socket\", \"/run/a\", \"/run/docker.sock\", \"/run/pcscd/pcscd.comm\"",
        ] {
            all.push((
                "several services",
                format!("[permissions]\nsockets_allow = [{s}]\n"),
            ));
        }
        let path =
            |p: &str| format!("[[permissions.home_paths]]\npath = \"{p}\"\naccess = \"rw\"\n");
        all.push((
            "several places",
            path("Notes") + &path(".config/some-app") + &path("Papers") + &path("bin"),
        ));
        all.push(("everything", format!("[permissions]\nx11 = true\nnetwork = true\naudio = true\nexec_written = true\ngvfs = true\nprocesses = true\nssh_agent = true\ndevices = [\"camera\"]\nhome = \"rw\"\nhost = \"always\"\nsockets_allow = [\"/run/mpd/socket\", \"/run/docker.sock\", \"$XDG_RUNTIME_DIR/bus\", \"$XDG_RUNTIME_DIR/pipewire-0\"]\n{}", path("Notes") + &path("bin"))));
        let mut keys = std::collections::BTreeSet::new();
        for sound in [Sound::Contained, Sound::Session] {
            for (name, text) in &all {
                let (state, rows, block) = says(&man(text), Enforced { sound, ..ALL });
                keys.insert(state.key);
                let why = |t: &str| t.ends_with(LEAVES) || t.ends_with(MAY_LEAVE);
                let warnings: Vec<bool> = rows
                    .iter()
                    .filter(|r| r.level > Level::Normal)
                    .map(|r| why(&r.text))
                    .collect();
                let lines: Vec<bool> = block
                    .iter()
                    .filter(|l| l.starts_with("  ["))
                    .map(|l| why(l))
                    .collect();
                for said in [&warnings, &lines] {
                    assert_eq!(
                        said.contains(&true),
                        state.key == "limited",
                        "{name}, {sound:?}: {text}"
                    );
                    assert!(
                        said.windows(2).all(|w| w[0] || !w[1]),
                        "{name}, {sound:?}: the reason is not first: {text}"
                    );
                }
                assert!(
                    rows.iter()
                        .all(|r| r.level > Level::Normal || !why(&r.text)),
                    "{name}"
                );
                // The normal rows come before every warning.
                assert!(
                    rows.windows(2)
                        .all(|w| w[0].level == Level::Normal || w[1].level > Level::Normal),
                    "{name}: {text}"
                );
            }
        }
        assert_eq!(keys.into_iter().collect::<Vec<_>>(), ["limited", "on"]);
        // By hand, not from the code that decides: sound is a way around only where the server can load modules.
        for (sound, key) in [(Sound::Contained, "on"), (Sound::Session, "limited")] {
            let m = man("[permissions]\naudio = true\nx11 = true\n");
            assert_eq!(says(&m, Enforced { sound, ..ALL }).0.key, key, "{sound:?}");
        }
    }

    #[test]
    fn an_update_that_makes_an_app_limited_says_so_before_it_asks() {
        let old = man("[permissions]\nx11 = true\n");
        let new = man("[permissions]\nx11 = true\nexec_written = true\nsockets_allow = [\"/run/mpd/socket\", \"/run/docker.sock\"]\n");
        let (line, rows) = render_added(None, Style::PLAIN, &old, &new, false, ALL);
        assert_eq!(line.as_deref(), Some("Protection: Limited"));
        assert!(
            rows[0].contains("Local service. Through /run/docker.sock"),
            "{rows:?}"
        );
        assert!(rows[0].ends_with(LEAVES), "{rows:?}");
        assert_eq!(rows.len(), 3, "{rows:?}");
        // Already limited, or still not: only what is new.
        let more = man("[permissions]\nx11 = true\nexec_written = true\nnetwork = true\nsockets_allow = [\"/run/mpd/socket\", \"/run/docker.sock\"]\n");
        let (line, rows) = render_added(None, Style::PLAIN, &new, &more, false, ALL);
        assert!(line.is_none() && rows.len() == 1, "{rows:?}");
        let (line, rows) = render_added(None, Style::PLAIN, &man(""), &old, false, ALL);
        assert!(
            line.is_none() && rows.len() == 1 && rows[0].contains("Old-style windows (X11)."),
            "{rows:?}"
        );
    }

    #[test]
    fn a_row_whose_word_is_the_same_but_gives_more_is_shown_as_new() {
        let ours = man("[permissions]\naudio = true\n");
        let session = man("[permissions]\nsockets_allow = [\"$XDG_RUNTIME_DIR/pulse/native\"]\n");
        let (line, rows) = render_added(None, Style::PLAIN, &ours, &session, false, ALL);
        assert_eq!(line.as_deref(), Some("Protection: Limited"));
        assert!(
            rows.len() == 1 && rows[0].contains("Sound and microphone."),
            "{rows:?}"
        );
        assert!(added(&session, &ours).is_empty() && added(&session, &session).is_empty());
        // The socket of the X server alone gives less than `x11 = true`.
        let socket = man("[permissions]\nsockets_allow = [\"/tmp/.X11-unix/X0\"]\n");
        let x11 = man("[permissions]\nx11 = true\n");
        assert_eq!(added(&socket, &x11).len(), 1);
        assert!(added(&x11, &socket).is_empty() && added(&x11, &x11).is_empty());
        // Where the protection is missing for another reason the line would say less than `inspect`.
        for enf in [
            Enforced { view: false, ..ALL },
            Enforced { abi: None, ..ALL },
        ] {
            assert!(
                render_added(None, Style::PLAIN, &ours, &session, false, enf)
                    .0
                    .is_none()
            );
        }
    }

    #[test]
    fn an_app_with_x11_always_has_its_warning_with_the_same_words_everywhere() {
        let words =
            "It can see and control other apps of this kind, and read what you copy at any time.";
        let mut all = one_manifest_for_each_permission();
        all.push((
            "x11",
            "[permissions]\nsockets_allow = [\"/tmp/.X11-unix/X0\"]\n".into(),
        ));
        for (name, text) in all {
            let text = if name.starts_with("x11") {
                text.replace("\"fallback\"", "true")
            } else {
                format!(
                    "[permissions]\nx11 = true\n{}",
                    text.replacen("[permissions]\n", "", 1)
                )
            };
            for enf in [
                ALL,
                Enforced {
                    abi: Some(ABI::V5),
                    ..ALL
                },
                Enforced { view: false, ..ALL },
                Enforced { abi: None, ..ALL },
            ] {
                let (_, rows, block) = says(&man(&text), enf);
                let row = rows.iter().find(|r| r.id == "x11").unwrap();
                assert!(row.level > Level::Normal, "{name}");
                assert_eq!(
                    (row.title.as_str(), row.text.as_str()),
                    ("Old-style windows (X11)", words),
                    "{name}"
                );
                assert!(
                    block
                        .iter()
                        .any(|l| l.contains(&format!("Old-style windows (X11). {words}"))),
                    "{name}: {block:?}"
                );
            }
        }
    }

    #[test]
    fn a_version_made_from_the_time_is_no_version() {
        let mut m = man("[permissions]\n");
        for (v, made) in [
            ("0.20261223.073314", true),
            ("0.2026122.073314", false),
            ("0.20261223", false),
            ("0.20261223.073314.1", false),
            ("1.20261223.073314", false),
            ("4.0.1", false),
        ] {
            m.app.version = v.into();
            // A package of an author may have any version: only `convert` makes one.
            m.origin = None;
            assert!(!crate::version_is_made(&m), "{v}");
            m.origin = Some(toml::from_str("converted_from = \"a.AppImage\"\nsha256 = \"x\"\nversion = \"1\"\nsigned_by_upstream = false\n").unwrap());
            assert_eq!(crate::version_is_made(&m), made, "{v}");
            assert_eq!(crate::version_label(&m) == v, !made, "{v}");
        }
    }

    #[test]
    fn what_asks_for_attention_has_a_name_and_a_link_that_says_of_what() {
        for r in ROWS.iter().filter(|r| r.level > Level::Normal) {
            let folder = r.id.starts_with("folder-") || r.id == "network-any";
            let words = SHORT_ROWS.iter().find(|s| s.id == r.id);
            assert!(
                folder || r.detail.is_empty() || words.is_some(),
                "{}: no short words",
                r.id
            );
        }
        for s in SHORT_ROWS {
            assert!(
                row_by_id(s.id).is_some_and(|r| !r.detail.is_empty()),
                "{}",
                s.id
            );
            assert!(s.more.starts_with("About "), "{}: {}", s.id, s.more);
            assert!(s.text.ends_with('.') && !s.title.ends_with('.'), "{}", s.id);
        }
    }

    #[test]
    fn a_window_has_few_rows() {
        let it = |id, s: &[&str]| item(None, id, s.iter().map(|s| s.to_string()).collect());
        let mut items = vec![
            it("x11", &[]),
            it("audio", &[]),
            it("folder-write", &["Documents"]),
            it("folder-write", &["Pictures"]),
            it("folder-write", &["Music"]),
            it("files-chosen", &[]),
            it("launch-files", &[]),
            it("files-dropped", &[]),
            it("printing", &[]),
            it("network-any", &[]),
        ];
        items[1].detail = AUDIO_CONTAINED.to_string();
        assert_eq!(crate::leaves::any(&items, SOUND), crate::leaves::Leaves::No);
        let rows = window_says(&items);
        let texts: Vec<_> = rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Read, change and delete the files in Documents, Pictures and Music",
                "Use the internet",
                "Show its windows and use the graphics card",
                "Open the files you choose",
                "Print on the printers set up on this computer",
                "It can use the microphone, hear other apps and stop their sound.",
                "It can see and control other apps of this kind, and read what you copy at any time.",
            ]
        );
        for r in &rows {
            assert_eq!(r.title.is_empty(), r.level == Level::Normal, "{}", r.id);
            assert_eq!(r.more.is_empty(), r.title.is_empty(), "{}", r.id);
        }
        let icons: std::collections::HashSet<_> = rows
            .iter()
            .filter(|r| r.level == Level::Normal)
            .map(|r| r.icon)
            .collect();
        assert_eq!(icons.len(), 5);
        // An app that opens without the protection: said before everything else.
        items.insert(3, it("no-view", &[]));
        assert_eq!(short_rows(None, &items, true, SOUND, true)[0].id, "no-view");
        // Where "Good to know" says why the protection is limited, the rows do not; nothing else changes.
        let short = short_rows(None, &items, true, SOUND, false);
        for (a, b) in short_rows(None, &items, true, SOUND, true)
            .iter()
            .zip(&short)
        {
            assert_eq!((a.id, a.level, &a.title), (b.id, b.level, &b.title));
            assert!(
                a.text.starts_with(b.text.trim_end_matches('.')),
                "{}",
                b.text
            );
            assert!(
                ![LEAVES, MAY_LEAVE].iter().any(|w| b.text.contains(w)),
                "{}",
                b.text
            );
        }
    }

    /// A system with every layer: the summary says what the permissions say.
    const ALL: Enforced = Enforced {
        view: true,
        abi: Some(landlock::ABI::V9),
        seccomp: true,
        sound: crate::soundserver::Sound::Contained,
    };

    #[test]
    fn the_explanation_of_audio_says_what_the_app_gets_on_this_system() {
        use crate::soundserver::Sound;
        let m = man("[permissions]\naudio=true\n");
        let detail = |enf: Enforced| {
            let mut its = items_with(None, &m, false);
            set_audio_detail(None, &mut its, enf, &m);
            its.iter().find(|i| i.id == "audio").unwrap().detail.clone()
        };
        let volume = "change the volume and the output of other apps";
        let modules = "components that run outside";
        let stop = "stop the sound of other apps";
        let contained = detail(ALL);
        assert_eq!(contained, AUDIO_CONTAINED);
        assert!(!contained.contains(volume) && !contained.contains(modules));
        assert!(contained.contains(stop));
        let session = detail(Enforced {
            sound: Sound::Session,
            ..ALL
        });
        assert!(
            session.contains(volume) && session.contains(modules),
            "{session}"
        );
        // Without the isolated view the app has the socket of the session, whatever the server of the session.
        assert_eq!(detail(Enforced { view: false, ..ALL }), session);
        // So does the PulseAudio socket named in sockets_allow without audio = true.
        let listed = man("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/pulse/native\"]\n");
        let mut its = items_with(None, &listed, false);
        set_audio_detail(None, &mut its, ALL, &listed);
        assert_eq!(
            its.iter().find(|i| i.id == "audio").unwrap().detail,
            session
        );
        // In Italian too, from the catalog.
        let it = i18n::catalogs().iter().find(|c| c.name == "it").unwrap();
        let mut its = items_with(Some(it), &m, false);
        set_audio_detail(Some(it), &mut its, ALL, &m);
        let got = &its.iter().find(|i| i.id == "audio").unwrap().detail;
        assert_eq!(got, &tr_in(Some(it), AUDIO_CONTAINED));
        assert_ne!(got, AUDIO_CONTAINED, "the catalog translates it");
    }

    fn man(extra: &str) -> Manifest {
        toml::from_str(&format!(
            "[app]\nid=\"org.example.app\"\nname=\"App\"\nversion=\"1.0\"\nentry=\"bin/app\"\n{extra}[update]\nkey=\"ed25519:{}\"\n",
            "0".repeat(64)
        ))
        .unwrap()
    }

    #[test]
    fn levels_follow_the_values() {
        let m = man("[permissions]\nx11=true\nnotifications=true\n[[permissions.home_paths]]\npath=\"Notes\"\naccess=\"ro\"\n[[permissions.xdg_dirs]]\nname=\"music\"\naccess=\"rw\"\n");
        let its = items_in(None, &m);
        let ids: Vec<_> = its.iter().map(|i| (i.id, i.level)).collect();
        assert_eq!(
            ids,
            [
                ("x11", Level::High),
                ("folder-write", Level::Attention),
                ("home-path-read", Level::Attention),
                ("notifications", Level::Normal)
            ]
        );
    }

    #[test]
    fn outside_is_a_row_of_its_own_level() {
        let m = man("[permissions]\nhost=\"always\"\nx11=true\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level)).collect::<Vec<_>>(),
            [("outside", Level::NotIsolated), ("x11", Level::High)]
        );
        // The sentence approved by the maintainer on 2026-12-27.
        assert_eq!(
            its[0].text,
            "Asks to run with full access to the computer, like a normally installed program."
        );
        assert_eq!(
            (
                Level::NotIsolated.key(),
                Level::NotIsolated.mark(),
                &*Level::NotIsolated.word(None)
            ),
            ("very-high", "[!!!]", "Very high risk")
        );
        // The person can give it the whole computer: no sentence about what it cannot do holds.
        assert!(cannot(None, &m, ALL).is_empty());
        // "never" is the same as no key.
        assert!(items_in(None, &man("[permissions]\nhost=\"never\"\n")).is_empty());
        // On request: the app opens protected and asks nobody, so it has a row of its own and what it cannot do still holds.
        let editor = man("[permissions]\nhost=\"on-request\"\n");
        assert_eq!(
            items_in(None, &editor)
                .iter()
                .map(|i| (i.id, i.level))
                .collect::<Vec<_>>(),
            [("outside-on-request", Level::Attention)]
        );
        assert!(!cannot(None, &editor, ALL).is_empty());
        let always = man("[permissions]\nhost=\"always\"\n");
        assert!(
            added_in(None, &always, &editor).is_empty(),
            "it asks for less"
        );
        assert_eq!(added_in(None, &editor, &always)[0].id, "outside");
        let ids = |old: &str| {
            added_in(None, &man(old), &m)
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids("[permissions]\nx11=true\n"),
            ["outside"],
            "an update that adds it"
        );
        assert_eq!(
            ids("[permissions]\nhost=\"never\"\nx11=true\n"),
            ["outside"],
            "from never to always"
        );
        assert!(ids("[permissions]\nhost=\"always\"\nx11=true\n").is_empty());
        // The line and the level are translated (the approved Italian text is in po/it.po).
        let it = i18n::catalogs()
            .iter()
            .find(|c| c.name == "it")
            .expect("it.po");
        let its_it = items_in(Some(it), &m);
        assert!(its_it[0].text != its[0].text && !its_it[0].text.is_empty());
        assert_ne!(
            Level::NotIsolated.word(Some(it)),
            Level::NotIsolated.word(None)
        );
    }

    #[test]
    fn the_bus_of_the_whole_desktop_is_at_the_level_not_isolated() {
        let m = man("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/bus\"]\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level)).collect::<Vec<_>>(),
            [("desktop-bus", Level::NotIsolated)]
        );
        // Through it the app can start programs outside its view: no sentence about what it cannot do holds.
        assert!(cannot(None, &m, ALL).is_empty());
    }

    #[test]
    fn home_processes_host_files_and_ssh_agent_are_rows_with_the_agreed_sentences() {
        let m =
            man("[permissions]\nhome=\"rw\"\nprocesses=true\nhost_files=\"ro\"\nssh_agent=true\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level, i.text.as_str())).collect::<Vec<_>>(),
            [
                ("home-wide-write", Level::High, "Read, change and delete the files of your home folder, except keys and startup files"),
                ("processes", Level::High, "See the programs you run, with their commands, and end them"),
                ("ssh-agent", Level::High, "Use your SSH keys to connect to servers, without reading them"),
                ("host-files", Level::Attention, "Read the disks you connect and the shared folders of the system"),
            ]
        );
        assert_eq!(
            items_in(None, &man("[permissions]\nhome=\"ro\"\n"))[0].text,
            "Read the files of your home folder, except keys"
        );
        // A read of the whole home after a write of it goes down; a write after a read goes up.
        let ids = |old: &str, new: &str| {
            added_in(None, &man(old), &man(new))
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        assert!(ids(
            "[permissions]\nhome=\"rw\"\n",
            "[permissions]\nhome=\"ro\"\n"
        )
        .is_empty());
        assert_eq!(
            ids(
                "[permissions]\nhome=\"ro\"\n",
                "[permissions]\nhome=\"rw\"\n"
            ),
            ["home-wide-write"]
        );
        assert_eq!(ids("", "[permissions]\nprocesses=true\n"), ["processes"]);
        // Each one takes away the sentence that it makes false.
        let no = |body: &str| cannot(None, &man(body), ALL);
        let base = no("");
        assert!(base
            .iter()
            .any(|s| s == "It cannot see your documents, photos or other personal files."));
        assert!(!no("[permissions]\nhome=\"ro\"\n")
            .iter()
            .any(|s| s.contains("personal files")));
        assert!(!no("[permissions]\nhost_files=\"ro\"\n")
            .iter()
            .any(|s| s.contains("personal files")));
        let procs = no("[permissions]\nprocesses=true\n");
        assert!(!procs
            .iter()
            .any(|s| s.contains("control your other apps") || s.contains("watch other apps")));
        assert!(!no("[permissions]\nssh_agent=true\n")
            .iter()
            .any(|s| s.contains("passwords, keys")));
    }

    #[test]
    fn printing_is_a_normal_row_with_the_agreed_sentence_and_an_update_that_adds_it_says_so() {
        let m = man("[permissions]\nprinting=true\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level)).collect::<Vec<_>>(),
            [("printing", Level::Normal)]
        );
        assert_eq!(its[0].text, "Print on the printers set up on this computer");
        assert!(items_in(None, &man("[permissions]\nprinting=false\n")).is_empty());
        assert_eq!(
            added(&man(""), &m).iter().map(|i| i.id).collect::<Vec<_>>(),
            ["printing"]
        );
    }

    #[test]
    fn inner_sandbox_is_an_attention_row_and_a_new_or_changed_value_counts_as_new() {
        let m = man("[permissions]\ninner_sandbox=\"chromium\"\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level)).collect::<Vec<_>>(),
            [("inner-sandbox", Level::Attention)]
        );
        assert_eq!(its[0].text, "Can protect the web pages it opens, isolating them from the rest of the app and of the computer.");
        assert!(its[0].detail.starts_with("To do this, the app needs to create separate spaces for users, processes and network connections"));
        let ids = |old: &str| {
            added_in(None, &man(old), &m)
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(""), ["inner-sandbox"], "an update that adds it");
        assert_eq!(
            ids("[permissions]\ninner_sandbox=\"webkit\"\n"),
            ["inner-sandbox"],
            "an update that changes its value"
        );
        assert!(
            ids("[permissions]\ninner_sandbox=\"chromium\"\n").is_empty(),
            "the same value is not new"
        );
        // A converted browser that would stay open without its sandbox is new; the other way is not.
        let conv = |v: &str| {
            man(&format!("[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n[permissions]\ninner_sandbox=\"chromium\"\n{v}"))
        };
        let (ask, open, off) = (
            conv("inner_sandbox_else=\"ask\"\n"),
            conv("inner_sandbox_else=\"as-it-is\"\n"),
            conv("inner_sandbox_else=\"no-sandbox\"\n"),
        );
        for (old, new, n) in [
            (&ask, &open, 1),
            (&conv(""), &off, 1),
            (&open, &ask, 0),
            (&open, &off, 0),
            (&conv(""), &ask, 0),
        ] {
            assert_eq!(added_in(None, old, new).len(), n);
        }
        // The value is compared, never shown: the sentence stays the approved one.
        let changed = added_in(None, &man("[permissions]\ninner_sandbox=\"webkit\"\n"), &m);
        assert_eq!(changed[0].text, its[0].text);
    }

    #[test]
    fn gvfs_is_a_high_row_with_the_agreed_sentence_and_the_app_is_not_told_that_it_cannot_see_files(
    ) {
        let m = man("[permissions]\ngvfs=true\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level)).collect::<Vec<_>>(),
            [("gvfs", Level::High)],
            "the same weight as the home folder"
        );
        assert_eq!(its[0].text, "Can access network locations, shared folders and connected drives through your system's file services. This lets it read and modify any of your files.");
        assert!(items_in(None, &man("[permissions]\ngvfs=false\n")).is_empty());
        let none = man("");
        let new = added(&none, &m);
        assert_eq!(
            new.iter().map(|i| i.id).collect::<Vec<_>>(),
            ["gvfs"],
            "an update that adds it asks again"
        );
        let no = cannot(
            None,
            &m,
            Enforced {
                view: true,
                abi: None,
                seccomp: true,
                sound: crate::soundserver::Sound::Contained,
            },
        );
        assert!(
            no.iter()
                .all(|s| !s.contains("personal files") && !s.contains("passwords")),
            "{no:?}"
        );
    }

    fn pad_man() -> Manifest {
        man("[permissions]\ndevices=[\"gamepad\"]\n")
    }

    #[test]
    fn devices_is_a_row_with_its_own_sentence() {
        let m = man("[permissions]\ndevices=[\"gamepad\", \"camera\"]\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level)).collect::<Vec<_>>(),
            [("devices", Level::Attention), ("camera", Level::Attention)]
        );
        assert_eq!(
            its[1].text,
            "Can access the camera without requiring additional confirmation each time it is used."
        );
        assert_eq!(
            its[1].detail,
            "If a virtual camera (such as OBS's) stops while this app is open, this app can take its place for the other apps."
        );
        let pad = items_in(None, &man("[permissions]\ndevices=[\"gamepad\"]\n"));
        assert_eq!(
            pad.iter().map(|i| i.id).collect::<Vec<_>>(),
            ["devices"],
            "a game pad alone gives no camera"
        );
        assert!(
            its[0].text.contains("plugged in") && its[0].text.contains("game pads, cameras"),
            "{}",
            its[0].text
        );
        // An update that adds the camera to a game pad counts it as new: the category in the row and the row of the camera.
        let new = added_in(None, &pad_man(), &m);
        assert_eq!(
            new.iter().map(|i| i.id).collect::<Vec<_>>(),
            ["devices", "camera"],
            "{new:?}"
        );
        assert!(added_in(None, &m, &m).is_empty());
        // In another language too: the categories are translated words, and the comparison is made in English.
        let it = i18n::catalogs().iter().find(|c| c.name == "it");
        assert!(it.is_some());
        assert!(
            added_in(it, &m, &m).is_empty(),
            "{:?}",
            added_in(it, &m, &m)
        );
        let more = added_in(it, &pad_man(), &m);
        assert_eq!(
            more.iter().map(|i| i.id).collect::<Vec<_>>(),
            ["devices", "camera"],
            "{more:?}"
        );
        assert_eq!(more[0].subjects.len(), 1, "only the new category: {more:?}");
        assert!(
            items_in(None, &man("[permissions]\ndevices=[]\n")).is_empty(),
            "an empty list asks for nothing"
        );
        assert!(items_in(None, &man("[permissions]\nnetwork=false\n")).is_empty());
    }

    #[test]
    fn home_levels_follow_the_place() {
        let level_of = |path: &str, access: &str| {
            let m = man(&format!(
                "[permissions]\n[[permissions.home_paths]]\npath=\"{path}\"\naccess=\"{access}\"\n"
            ));
            let it = items_in(None, &m).remove(0);
            (it.id, it.level)
        };
        // A plain sub-folder: Attention, and only the sentence changes between read and write.
        assert_eq!(
            level_of("Notes", "ro"),
            ("home-path-read", Level::Attention)
        );
        assert_eq!(
            level_of("Notes", "rw"),
            ("home-path-write", Level::Attention)
        );
        assert_eq!(
            level_of("Documents/work", "ro"),
            ("home-path-read", Level::Attention)
        );
        // The whole home, also read-only: High risk.
        assert_eq!(level_of(".", "ro"), ("home-all-read", Level::High));
        assert_eq!(level_of(".", "rw"), ("home-all-write", Level::High));
        // Places with passwords, keys, startup files, browser and keyring data: High risk.
        for secret in [
            ".ssh",
            ".gnupg",
            ".bashrc",
            ".zshrc",
            ".profile",
            ".mozilla",
            ".config/google-chrome",
            ".local/share/keyrings",
            ".password-store",
            ".config/autostart/x",
        ] {
            assert_eq!(
                level_of(secret, "ro"),
                ("home-secret-read", Level::High),
                "{secret}"
            );
            assert_eq!(
                level_of(secret, "rw"),
                ("home-secret-write", Level::High),
                "{secret}"
            );
        }
    }

    #[test]
    fn the_file_permissions_are_listed_where_the_system_serves_them() {
        let m = man("[permissions]\nnotifications=true\n");
        let with = items_with(None, &m, true);
        let ids: Vec<_> = with.iter().map(|i| (i.id, i.level)).collect();
        assert_eq!(
            ids,
            [
                ("files-chosen", Level::Normal),
                ("launch-files", Level::Normal),
                ("files-dropped", Level::Normal),
                ("notifications", Level::Normal)
            ]
        );
        assert_eq!(
            items_with(None, &m, false)
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>(),
            ["notifications"]
        );
        // An update never "adds" them.
        assert!(added(&man(""), &m).iter().all(|i| !i.id.ends_with("-files")
            && i.id != "files-chosen"
            && i.id != "launch-files"
            && i.id != "files-dropped"));
    }

    #[test]
    fn the_first_lines_say_the_protection_that_there_is_here() {
        let v = |view: bool, abi: Option<ABI>, seccomp: bool| Enforced {
            view,
            abi,
            seccomp,
            sound: crate::soundserver::Sound::Contained,
        };
        let block = |m: &Manifest, enf: Enforced, under_t: usize, allowed: Option<&str>| {
            let starts = crate::outside::starts_without_view(m, under_t);
            render_block(
                None,
                Style::PLAIN,
                m,
                enf,
                Shown {
                    starts,
                    allowed,
                    ..Shown::default()
                },
            )
        };
        let made = man("");
        let conv = man("[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n");
        // A converted package that does not start without the view, as the stub refuses it there: one with a sandbox of its own, or one whose programs look for their loader
        // under /t. It is shown as any package that does not start, with no row that says it will be asked.
        let own = man("[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n[permissions]\ninner_sandbox=\"chromium\"\n");
        let not = [
            "Protection: Not available on this computer",
            "  The app does not open",
            "  To learn why: panpak doctor",
        ];
        let no_view = v(false, Some(ABI::V9), true);
        for abi in [ABI::V1, ABI::V5, ABI::V6, ABI::V8, ABI::V9] {
            let nv = v(false, Some(abi), true);
            assert_eq!(nv.limit(), SystemLimit::NoView);
            for (m, under_t) in [(&made, 0), (&own, 0), (&conv, 3)] {
                let b = block(m, nv, under_t, Some("22/12"));
                assert_eq!(b[..3], not, "{b:?}");
                assert!(
                    !b.iter()
                        .any(|l| l.contains("Panpak will ask you at") || l == NO_VIEW_LINE),
                    "{b:?}"
                );
            }
        }
        // Without Landlock, or without the seccomp filter, no app starts, whatever the view and the consent.
        for e in [
            v(true, None, true),
            v(false, None, true),
            v(true, Some(ABI::V9), false),
        ] {
            assert_eq!(e.limit(), SystemLimit::AppsDoNotStart, "{e:?}");
            for m in [&made, &conv] {
                assert_eq!(block(m, e, 0, Some("22/12"))[..3], not, "{e:?}");
            }
        }
        // A converted package without the view: what Panpak still does, and the row that says that it will ask; once the person allowed it, no longer.
        assert_eq!(
            block(&conv, no_view, 0, None),
            [
                "Protection: Not available on this computer",
                "  Panpak will ask you before opening it without protection.",
                NO_VIEW_LINE,
                "What it can do:",
                "  [!!!] Very high risk  On this system it will run without isolation, like the AppImage it comes from. Panpak will ask you at its first start.",
            ]
        );
        let allowed = block(&conv, no_view, 0, Some("22/12"));
        assert_eq!(
            allowed[..3],
            [
                "Protection: Off, by your choice",
                "  Since 22/12",
                NO_VIEW_LINE
            ]
        );
        assert_eq!(
            allowed[4],
            format!("  [!!!] Very high risk  {NO_VIEW_ALLOWED_TEXT}"),
            "{allowed:?}"
        );
        // With the view: the state, and the consent of an app that can open without it. V6 scopes abstract sockets and signals.
        for abi in [ABI::V6, ABI::V9] {
            let enf = v(true, Some(abi), true);
            assert_eq!(block(&made, enf, 0, Some("22/12"))[0], "Protection: On");
            assert!(block(&made, enf, 0, Some("22/12"))[1].starts_with("It asks for nothing"));
            assert_eq!(
                block(&conv, enf, 0, Some("22/12"))[..2],
                [
                    "Protection: On",
                    "  It can also open without it: you allowed it on 22/12"
                ]
            );
            assert!(!block(&conv, enf, 0, None)
                .iter()
                .any(|l| l.contains("AppImage it comes from") || l == NO_VIEW_LINE));
        }
        let old = block(&made, v(true, Some(ABI::V5), true), 0, None);
        assert_eq!(old[0], "Protection: Partial on this computer");
        assert!(old[1].contains("older than Linux 6.12"), "{old:?}");
        assert!(cannot(None, &conv, no_view).is_empty());
        // In Italian the words of the catalog, those that the maintainer approved.
        let it = i18n::catalogs().iter().find(|c| c.name == "it");
        let line = |m: &Manifest| render_block(it, Style::PLAIN, m, ALL, Shown::default());
        assert_eq!(line(&conv)[0], "Protezione: Attiva");
        assert_eq!(
            line(&man("[permissions]\nhome=\"rw\"\n"))[0],
            "Protezione: Limitata"
        );
    }

    #[test]
    fn the_command_line_explains_each_permission_under_its_own_line() {
        let m = man("[permissions]\nx11=true\nsockets_allow=[\"/run/docker.sock\"]\n");
        let b = render_block(
            None,
            Style::PLAIN,
            &m,
            ALL,
            Shown {
                explain: true,
                ..Shown::default()
            },
        );
        assert_eq!(b[..2], ["Protection: Limited", "What it can do:"]);
        assert!(
            b[2].contains("Local service. Through /run/docker.sock"),
            "{b:?}"
        );
        assert!(
            b[3].trim_start()
                .starts_with("It can connect to this Unix socket"),
            "{b:?}"
        );
        assert!(b[4].contains("Old-style windows (X11)."), "{b:?}");
        assert!(b[5].trim_start().starts_with("X11 has no walls"), "{b:?}");
        // Where X11 opens the abstract sockets, its own warning says it, and nothing else does.
        assert!(!b.iter().any(|l| l.contains(X11_SOCKETS_OPEN)), "{b:?}");
        let shown = Shown {
            explain: true,
            x11_sockets_open: true,
            ..Shown::default()
        };
        let open = render_block(None, Style::PLAIN, &m, ALL, shown);
        assert!(open[5].ends_with(X11_SOCKETS_OPEN), "{open:?}");
        let none = man("[permissions]\nnetwork=true\n");
        assert!(!render_block(None, Style::PLAIN, &none, ALL, shown)
            .iter()
            .any(|l| l.contains(X11_SOCKETS_OPEN)));
    }

    #[test]
    fn dbus_own_is_not_a_permission_and_bus_sockets_are_one_line() {
        assert!(items_in(
            None,
            &man("[permissions]\ndbus_own=[\"com.example.app.Second\"]\n")
        )
        .is_empty());
        let m = man("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/bus\", \"/run/dbus/system_bus_socket\", \"/run/x/y.sock\"]\n");
        let ids: Vec<_> = items_in(None, &m).iter().map(|i| i.id).collect();
        assert_eq!(ids, ["desktop-bus", "socket"]);
    }

    #[test]
    fn the_pipewire_socket_is_one_high_line_of_its_own() {
        let m = man("[permissions]\naudio = true\nsockets_allow=[\"$XDG_RUNTIME_DIR/pipewire-0\", \"$XDG_RUNTIME_DIR/pipewire-0-manager\", \"/run/x/y.sock\"]\n");
        let its = items_in(None, &m);
        let ids: Vec<_> = its.iter().map(|i| i.id).collect();
        assert_eq!(ids, ["pipewire", "audio", "socket"]);
        let pw = its.iter().find(|i| i.id == "pipewire").unwrap();
        assert_eq!(pw.level, Level::High);
        assert_eq!(
            pw.text,
            "Use the sound and video system of your session directly"
        );
        assert_eq!(
            pw.detail,
            "It can see and record every sound and video stream of your session, including the cameras and the screens that other apps share, without asking."
        );
        assert!(
            !its.iter().any(|i| i.text.contains("pipewire-0")),
            "the path is not shown as a plain socket"
        );
        // The PulseAudio socket named in sockets_allow is the row of audio, once.
        let both =
            man("[permissions]\naudio = true\nsockets_allow=[\"$XDG_RUNTIME_DIR/pulse/native\"]\n");
        assert_eq!(
            items_in(None, &both)
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>(),
            ["audio"]
        );
        let alone = man("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/pulse/native\"]\n");
        assert_eq!(
            items_in(None, &alone)
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>(),
            ["audio"]
        );
        // An update that adds the native socket of PipeWire counts it as new.
        let old = man("[permissions]\naudio = true\n");
        let new =
            man("[permissions]\naudio = true\nsockets_allow=[\"$XDG_RUNTIME_DIR/pipewire-0\"]\n");
        assert_eq!(
            added(&old, &new).iter().map(|i| i.id).collect::<Vec<_>>(),
            ["pipewire"]
        );
        assert!(added(&new, &new).is_empty());
    }

    use landlock::ABI;

    const NET: &str = "It cannot use the internet or the network.";
    const FILES: &str = "It cannot see your documents, photos or other personal files.";
    const FILES_OUTSIDE: &str = "It cannot see your files outside the folders above.";
    const APPS: &str = "It cannot watch other apps or read what you type in them.";
    const DESKTOP: &str = "It cannot control your other apps or the services of your desktop.";
    const MIC: &str = "It cannot record sound.";
    const SECRETS: &str =
        "It cannot read your passwords, keys or the saved logins of other programs.";

    fn said(extra: &str, view: bool, abi: Option<ABI>) -> Vec<String> {
        cannot(
            None,
            &man(extra),
            Enforced {
                view,
                abi,
                seccomp: true,
                sound: crate::soundserver::Sound::Contained,
            },
        )
    }

    /// An app with no permission, on every system: the table is written out by hand from THREAT-MODEL.md, not computed.
    #[test]
    fn what_an_app_without_permissions_cannot_do_on_each_system() {
        let all = [NET, FILES, APPS, DESKTOP, MIC, SECRETS];
        // With the isolated view: no network namespace traffic, and the path sockets are not there. Abstract sockets need Landlock V6.
        for abi in [
            None,
            Some(ABI::V1),
            Some(ABI::V3),
            Some(ABI::V4),
            Some(ABI::V5),
        ] {
            assert_eq!(said("", true, abi), [NET, FILES, MIC], "view, {abi:?}");
        }
        for abi in [ABI::V6, ABI::V7, ABI::V8, ABI::V9] {
            assert_eq!(said("", true, Some(abi)), all, "view, {abi:?}");
        }
        // Landlock alone: below V9 the app reaches the session bus by its path, and through it the user's systemd, which starts programs outside
        // the sandbox; on V9 the shared /tmp and /run stay open (THREAT-MODEL.md KL-4). Nothing is said, not even the files or TCP that Landlock
        // filters for the app itself.
        for abi in [
            None,
            Some(ABI::V1),
            Some(ABI::V2),
            Some(ABI::V3),
            Some(ABI::V4),
            Some(ABI::V5),
            Some(ABI::V6),
            Some(ABI::V7),
            Some(ABI::V8),
            Some(ABI::V9),
        ] {
            assert!(said("", false, abi).is_empty(), "no view, {abi:?}");
        }
    }

    /// Each permission takes away exactly the sentences it contradicts, on a system that enforces everything (view and Landlock V9), and on one that does not.
    #[test]
    fn each_permission_removes_its_own_sentences() {
        let full = |extra: &str| said(extra, true, Some(ABI::V9));
        let without = |sentences: &[&str]| -> Vec<String> {
            [NET, FILES, APPS, DESKTOP, MIC, SECRETS]
                .iter()
                .filter(|s| !sentences.contains(s))
                .map(|s| s.to_string())
                .collect()
        };
        assert_eq!(
            full("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n"),
            without(&[NET])
        );
        assert_eq!(
            full("[permissions]\nnetwork_bind_tcp=[8080]\n"),
            without(&[NET])
        );
        // The sound server of Panpak: no network, but the app can stop the sound of other apps.
        assert_eq!(
            full("[permissions]\naudio=true\n"),
            without(&[MIC, DESKTOP])
        );
        // An app that is "Limited", for certain or not: no claim at all, also where only the sound server of this computer makes it so.
        let enf = Enforced {
            sound: crate::soundserver::Sound::Session,
            ..ALL
        };
        assert!(cannot(None, &man("[permissions]\naudio=true\n"), enf).is_empty());
        assert_eq!(cannot(None, &man(""), enf), without(&[]), "no audio");
        for asks in [
            "sockets_allow=[\"$XDG_RUNTIME_DIR/bus\"]",
            "sockets_allow=[\"$XDG_RUNTIME_DIR/pipewire-0\"]",
            "sockets_allow=[\"$XDG_RUNTIME_DIR/pulse/native\"]",
            "sockets_allow=[\"/run/docker.sock\"]",
            "sockets_allow=[\"/run/x/y.sock\"]",
            "home=\"rw\"",
            "gvfs=true",
            "host=\"always\"",
        ] {
            assert!(
                full(&format!("[permissions]\n{asks}\n")).is_empty(),
                "{asks}"
            );
        }
        // X11 turns the abstract-socket scope off: no claim about other apps, the desktop or the secrets any more.
        assert_eq!(
            full("[permissions]\nx11=true\n"),
            without(&[APPS, DESKTOP, SECRETS])
        );
        // A service that gives no way around: the sentence on the secrets goes, because its keys can be used.
        assert_eq!(
            full("[permissions]\nsockets_allow=[\"/run/mpd/socket\"]\n"),
            without(&[SECRETS])
        );
        assert_eq!(
            full("[permissions]\n[[permissions.home_paths]]\npath=\"Notes\"\naccess=\"ro\"\n"),
            without(&[FILES, SECRETS])
        );
        let dirs = full("[permissions]\n[[permissions.xdg_dirs]]\nname=\"music\"\naccess=\"ro\"\n");
        assert_eq!(dirs, [NET, FILES_OUTSIDE, APPS, DESKTOP, MIC, SECRETS]);
        // Everything asked for: nothing left to say.
        let rich = "[permissions]\nx11=true\naudio=true\nnetwork=true\nsockets_allow=[\"$XDG_RUNTIME_DIR/bus\"]\n[[permissions.home_paths]]\npath=\"a\"\naccess=\"ro\"\n";
        assert!(full(rich).is_empty());
        // Without the view, whatever the permissions and the kernel: nothing (below V9 the session bus is in reach; on V9 the shared /tmp and
        // /run are open).
        for body in [
            "",
            "[permissions]\naudio=true\n",
            "[permissions]\nnetwork=true\n",
        ] {
            for abi in [ABI::V6, ABI::V9] {
                assert!(said(body, false, Some(abi)).is_empty(), "{body} {abi:?}");
            }
        }
        assert_eq!(
            said("[permissions]\nnetwork=true\n", true, Some(ABI::V1)),
            [FILES, MIC]
        );
        assert_eq!(
            said("[permissions]\nx11=true\n", true, Some(ABI::V6)),
            [NET, FILES, MIC]
        );
    }

    #[test]
    fn the_note_on_other_traffic_is_one_row_under_the_ports_and_never_with_the_whole_network() {
        let ids = |extra: &str| {
            items_in(None, &man(extra))
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        let n = |v: &[&str]| v.iter().filter(|i| **i == "network-other").count();
        // Ports to connect and to bind: the note once.
        assert_eq!(n(&ids("[permissions]\nnetwork=true\nnetwork_allow_tcp=[80,443]\nnetwork_bind_tcp=[6881]\n")), 1);
        assert_eq!(
            n(&ids(
                "[permissions]\nnetwork=true\nnetwork_bind_tcp=[6881]\n"
            )),
            1
        );
        // The whole network, or none: no note.
        assert_eq!(n(&ids("[permissions]\nnetwork=true\n")), 0);
        assert_eq!(n(&ids("[permissions]\n")), 0);
        // The note has no detail line, and an Italian sentence.
        let it = i18n::catalogs().iter().find(|c| c.name == "it");
        let note = items_in(
            it,
            &man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n"),
        )
        .into_iter()
        .find(|i| i.id == "network-other")
        .unwrap();
        assert_eq!(note.detail, "");
        // The note is not a permission: the count of `list` does not include it.
        let with_ports = items_in(
            None,
            &man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n"),
        );
        assert_eq!(with_ports.len(), 2);
        assert_eq!(short_summary(None, &with_ports), "Attention, 1 permission");
        assert!(
            !note.text.is_empty()
                && note.text != "Other network traffic, such as UDP, is not limited.",
            "{}",
            note.text
        );
        let any = items_in(None, &man("[permissions]\nnetwork=true\n"))
            .into_iter()
            .find(|i| i.id == "network-any")
            .unwrap();
        assert_eq!(any.detail, "Can use the network without limits.");
    }

    #[test]
    fn added_lists_new_subjects_and_raised_access() {
        let old = man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n[[permissions.home_paths]]\npath=\"a\"\naccess=\"rw\"\n");
        let same = man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n[[permissions.home_paths]]\npath=\"a\"\naccess=\"ro\"\n");
        assert!(added(&old, &same).is_empty());
        let more = man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443, 8080]\n[[permissions.home_paths]]\npath=\"a\"\naccess=\"rw\"\n[[permissions.home_paths]]\npath=\"b\"\naccess=\"ro\"\n");
        let a = added(&old, &more);
        assert_eq!(
            a.iter()
                .map(|i| (i.id, i.subjects.clone()))
                .collect::<Vec<_>>(),
            [
                ("network-connect", vec!["8080".to_string()]),
                ("home-path-read", vec!["b".to_string()])
            ]
        );
        let from_ro = man("[permissions]\n[[permissions.home_paths]]\npath=\"a\"\naccess=\"ro\"\n");
        let to_rw = man("[permissions]\n[[permissions.home_paths]]\npath=\"a\"\naccess=\"rw\"\n");
        assert_eq!(added(&from_ro, &to_rw).len(), 1);
        // An update from listed ports to the whole network is a widening and is asked about; the other way is shown as new rows too, never silently.
        let ports = man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n");
        let whole = man("[permissions]\nnetwork=true\n");
        assert_eq!(
            added(&ports, &whole)
                .iter()
                .map(|i| i.id)
                .collect::<Vec<_>>(),
            ["network-any"]
        );
        assert!(added(&whole, &whole).is_empty());
        // From the whole network to ports nothing is added (it is a narrowing).
        assert!(added(&whole, &ports).is_empty());
        assert_eq!(added(&man(""), &old).len(), 3);
        assert!(added(&old, &man("")).is_empty());
    }

    /// The closed list of what a package signs. A new field does not compile here until someone decides whether a new version can do more by it: then `added_in` asks,
    /// and the case goes into the test below; else the reason why not is written here.
    #[test]
    fn every_signed_field_is_decided_for_an_update() {
        let crate::Manifest {
            // The same id, or it is another app. The name and the version give nothing; the entry is a program of the package, inside the protection.
            app: crate::App { id: _, name: _, version: _, entry: _ },
            format: _,
            // Numbers that only make a version be refused.
            release: _,
            abi: _,
            // Asks: field by field in `one_of_each` and `added_in`.
            permissions: _,
            // Arguments and variables of a program inside the protection.
            launch: _,
            desktop,
            runtime: _,
            origin,
            // Keys, with rules of their own (`trust`).
            trust: _,
            // What the computer must have: it only stops a start.
            host: _,
            sbom: _,
            // The address, said in the page of the app; the key is checked by `trust`.
            update: _,
            env: _,
            provenance: _,
        } = man("[desktop]\n[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n");
        let crate::Desktop {
            // Asks: `url-scheme`.
            schemes: _,
            // "Open with": only the file that the person opens.
            mime_types: _,
            // What the person sees, not what the app reaches.
            wm_class: _,
            icons: _,
        } = desktop.unwrap();
        // Of a conversion: where the protection is missing, the first start asks (`NO_VIEW_ROW`).
        let crate::Origin {
            converted_from: _,
            version: _,
            sha256: _,
            signed_by_upstream: _,
            update_info: _,
        } = origin.unwrap();
    }

    #[test]
    fn an_update_that_can_do_more_without_a_new_row_asks() {
        let m = |p: &str| man(&format!("[permissions]\n{p}\n"));
        let socks = |s: &str| m(&format!("sockets_allow = [{s}]"));
        let ids = |a: &Manifest, b: &Manifest| added(a, b).iter().map(|i| i.id).collect::<Vec<_>>();
        // The protection of the web pages goes away; a new or a kept one is not this row.
        let (own, plain) = (m("inner_sandbox = \"chromium\""), m("x11 = true"));
        assert!(ids(&own, &m("")).contains(&"web-pages-open"));
        assert!(!ids(&plain, &own).contains(&"web-pages-open"));
        assert!(ids(&own, &own).is_empty() && !ids(&m(""), &plain).contains(&"web-pages-open"));
        // From the bus of the system to the one of the session, and from the socket of PipeWire to the one of its manager.
        let (system, session) = (
            "\"/run/dbus/system_bus_socket\"",
            "\"$XDG_RUNTIME_DIR/bus\"",
        );
        let (pw, manager) = (
            "\"$XDG_RUNTIME_DIR/pipewire-0\"",
            "\"$XDG_RUNTIME_DIR/pipewire-0-manager\"",
        );
        for (less, more, id) in [(system, session, "desktop-bus"), (pw, manager, "pipewire")] {
            let both = socks(&format!("{less}, {more}"));
            assert_eq!(ids(&socks(less), &both), [id]);
            assert_eq!(ids(&socks(less), &socks(more)), [id]);
            assert!(ids(&both, &socks(less)).is_empty() && ids(&both, &both).is_empty());
        }
        assert!(ids(&socks(manager), &socks(pw)).is_empty(), "it goes down");
        // Two sockets have the row of sound, for their name: the second may be of another service, and asks.
        let (sound, other) = (
            "\"$XDG_RUNTIME_DIR/pulse/native\"",
            "\"$XDG_RUNTIME_DIR/other/native\"",
        );
        let both = socks(&format!("{sound}, {other}"));
        assert_eq!(ids(&socks(sound), &both), ["audio"]);
        assert_eq!(ids(&socks(sound), &socks(other)), ["audio"]);
        assert!(ids(&both, &socks(sound)).is_empty() && ids(&both, &both).is_empty());
        // Also beside `audio = true`: without a sound server of Panpak the app gets each socket that it lists.
        let audio = |s: &str| m(&format!("audio = true\nsockets_allow = [{s}]"));
        assert_eq!(ids(&m("audio = true"), &audio(other)), ["audio"]);
        assert_eq!(ids(&socks(sound), &audio(other)), ["audio"]);
        assert_eq!(
            ids(&audio(sound), &audio(&format!("{sound}, {other}"))),
            ["audio"]
        );
        let braces = audio("\"${XDG_RUNTIME_DIR}/pulse/native\"");
        assert!(
            ids(&m("audio = true"), &braces).is_empty(),
            "the socket of sound itself"
        );
        // X11 only without Wayland, X11 always, and the socket alone, which has no key of the display. Another server of X11 has other windows.
        let (fallback, none) = (m("x11 = \"fallback\""), m("x11 = false"));
        let (x0, x1) = ("\"/tmp/.X11-unix/X0\"", "\"/tmp/.X11-unix/X1\"");
        assert_eq!(ids(&none, &fallback), ["x11-fallback"]);
        assert_eq!(ids(&socks(x0), &fallback), ["x11-fallback"]);
        assert_eq!(ids(&fallback, &plain), ["x11"]);
        assert!(ids(&plain, &fallback).is_empty() && ids(&fallback, &fallback).is_empty());
        assert_eq!(ids(&socks(x0), &socks(&format!("{x0}, {x1}"))), ["x11"]);
        assert!(ids(&socks(x0), &socks(x0)).is_empty());
        // Beside `x11 = true` a socket may be of a second server.
        let beside = m(&format!("x11 = true\nsockets_allow = [{x1}]"));
        assert_eq!(ids(&plain, &beside), ["x11"]);
        assert!(ids(&beside, &beside).is_empty() && ids(&plain, &socks(x0)).is_empty());
        // One alone in the place of `true` is the same server only when nothing says that it is another.
        let other = m(&format!("x11 = \"fallback\"\nsockets_allow = [{x1}]"));
        assert_eq!(ids(&plain, &other), ["x11"]);
        let listed = m(&format!("x11 = true\nsockets_allow = [{x0}]"));
        assert_eq!(ids(&listed, &socks(x1)), ["x11"]);
        let again = socks("\"/var/run/dbus/system_bus_socket\"");
        assert!(ids(&socks(system), &again).is_empty(), "the same socket");
        // What only the files tell, with nothing else new.
        let (_, rows) = render_added(None, Style::PLAIN, &plain, &plain, true, ALL);
        assert!(rows.len() == 1 && rows[0].contains("Reach some services of your session too."));
    }

    #[test]
    fn an_update_from_the_sound_of_panpak_to_the_one_of_the_session_asks() {
        let ours = man("[permissions]\naudio = true\n");
        let session = man("[permissions]\nsockets_allow = [\"$XDG_RUNTIME_DIR/pulse/native\"]\n");
        let both = man(
            "[permissions]\naudio = true\nsockets_allow = [\"$XDG_RUNTIME_DIR/pulse/native\"]\n",
        );
        let ids = |a: &Manifest, b: &Manifest| added(a, b).iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids(&ours, &session), ["audio"]);
        // `audio = true` gets the server of Panpak also when the socket is listed.
        assert_eq!(ids(&both, &session), ["audio"]);
        assert_eq!(ids(&man(""), &session), ["audio"]);
        for (a, b) in [
            (&session, &ours),
            (&session, &session),
            (&ours, &both),
            (&ours, &ours),
        ] {
            assert!(ids(a, b).is_empty());
        }
    }

    #[test]
    fn lines_always_carry_the_word_and_the_mark() {
        let it = items_in(None, &man("[permissions]\nx11=true\n")).remove(0);
        let plain = render_item(None, Style::PLAIN, &it);
        assert!(
            plain.starts_with("[!!] High risk")
                && plain.contains("(X11)")
                && !plain.contains('\x1b'),
            "{plain}"
        );
        // The sentences start in one column, whatever the length of the mark.
        let col = |body: &str| {
            let line = render_item(None, Style::PLAIN, &items_in(None, &man(body)).remove(0));
            line.find("Use the network")
                .or_else(|| line.find("See and control"))
                .or_else(|| line.find("Asks to run"))
                .or_else(|| line.find("Show notifications"))
                .unwrap()
        };
        let cols = [
            col("[permissions]\nx11=true\n"),
            col("[permissions]\nnetwork=true\n"),
            col("[permissions]\nhost=\"always\"\n"),
            col("[permissions]\nnotifications=true\n"),
        ];
        assert!(cols.iter().all(|c| *c == cols[0]), "{cols:?}");
        let rich = render_item(
            None,
            Style {
                unicode: true,
                color: true,
            },
            &it,
        );
        assert!(
            rich.contains("[!!] High risk") && rich.contains('\x1b') && rich.contains('\u{26a0}'),
            "{rich}"
        );
    }

    #[test]
    fn list_summary_counts() {
        let its = items_in(None, &man("[permissions]\nnotifications=true\ntray=true\n"));
        assert_eq!(short_summary(None, &its), "Normal, 2 permissions");
        assert_eq!(short_summary(None, &its[..1]), "Normal, 1 permission");
        assert_eq!(short_summary(None, &[]), "none");
    }

    fn po_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("po")
    }

    /// The template, as `xgettext` would write it for these messages.
    fn pot_text() -> String {
        let q = |s: &str| {
            format!(
                "\"{}\"",
                s.replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
            )
        };
        let mut out = String::from(
            "# Template of the translations of Panpak. Written by the test `template_matches_the_messages` (PANPAK_UPDATE_POT=1).\n\
             msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n",
        );
        for id in msgids() {
            out.push_str(&format!("\nmsgid {}\n", q(id)));
            match PLURALS.iter().find(|p| p.0 == id) {
                Some(p) => out.push_str(&format!(
                    "msgid_plural {}\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n",
                    q(p.1)
                )),
                None => out.push_str("msgstr \"\"\n"),
            }
        }
        out
    }

    #[test]
    fn an_unknown_portal_counts_as_there() {
        use std::ffi::OsStr;
        let dir = std::env::temp_dir().join(format!("panpak-docportal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rt = dir.as_os_str();
        assert!(
            !documents_may_serve_in(Some(rt)),
            "no folder of the portal: none"
        );
        assert!(documents_may_serve_in(None), "no runtime folder: unknown");
        assert!(
            documents_may_serve_in(Some(OsStr::new(""))),
            "empty: unknown"
        );
        assert!(
            documents_may_serve_in(Some(OsStr::new("run/user/1"))),
            "relative: unknown"
        );
        std::fs::write(dir.join("doc"), "").unwrap();
        assert!(
            documents_may_serve_in(Some(rt)),
            "a folder that cannot be looked at: unknown"
        );
        std::fs::remove_file(dir.join("doc")).unwrap();
        std::fs::create_dir_all(dir.join("doc/by-app")).unwrap();
        assert!(documents_may_serve_in(Some(rt)), "the portal is there");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn template_matches_the_messages() {
        let want = pot_text();
        let path = po_dir().join("panpak.pot");
        if std::env::var_os("PANPAK_UPDATE_POT").is_some() {
            std::fs::write(&path, &want).unwrap();
        }
        let have = std::fs::read_to_string(&path).expect("po/panpak.pot");
        assert_eq!(
            have, want,
            "po/panpak.pot is out of date: run the tests with PANPAK_UPDATE_POT=1"
        );
    }

    /// A sentence is written once: in the messages of the program, in each catalog and in the texts of the window. Twice, one of them would be changed alone.
    #[test]
    fn no_sentence_is_written_twice() {
        let once = |of: &str, all: Vec<String>| {
            assert!(
                all.len() > 50,
                "{of}: only {} sentences were found",
                all.len()
            );
            let mut seen = std::collections::HashSet::new();
            let twice: Vec<_> = all.iter().filter(|s| !seen.insert(*s)).collect();
            assert!(twice.is_empty(), "{of}: written twice: {twice:?}");
        };
        // A string goes on in the next line after a backslash.
        let source = include_str!("messages.rs");
        let texts = source.split("pub const ").skip(1).filter_map(|c| {
            let (_, text) = c.split_once(": &str =")?;
            let (text, _) = text.trim_start().strip_prefix('"')?.split_once("\";")?;
            let lines = text.split("\\\n").map(str::trim_start);
            Some(lines.collect::<String>())
        });
        once("messages.rs", texts.collect());
        for dir in [po_dir(), po_dir().join("../gui/po")] {
            for file in std::fs::read_dir(dir).unwrap() {
                let path = file.unwrap().path();
                let kind = path.extension().and_then(|e| e.to_str());
                if !matches!(kind, Some("po" | "pot")) {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let ids = text.split("\nmsgid ").skip(1);
                let ids =
                    ids.filter_map(|m| Some(m.split_once("\nmsgstr")?.0.replace("\"\n\"", "")));
                once(&path.display().to_string(), ids.collect());
            }
        }
    }

    #[test]
    fn every_catalog_keeps_the_placeholders_and_italian_is_complete() {
        let ids = msgids();
        let cats = i18n::catalogs();
        assert!(cats.iter().any(|c| c.name == "it"), "po/it.po is missing");
        for c in cats {
            for (id, one, two) in c.entries {
                assert!(
                    ids.contains(id),
                    "{}: the message {id:?} is not in the program",
                    c.name
                );
                assert_eq!(
                    i18n::placeholders(id),
                    i18n::placeholders(one),
                    "{}: placeholders of {id:?}",
                    c.name
                );
                if !two.is_empty() {
                    assert_eq!(
                        i18n::placeholders(id),
                        i18n::placeholders(two),
                        "{}: plural placeholders of {id:?}",
                        c.name
                    );
                }
            }
        }
        let it = cats.iter().find(|c| c.name == "it").unwrap();
        for id in &ids {
            assert!(
                it.entries.iter().any(|e| e.0 == *id),
                "po/it.po has no translation of {id:?}"
            );
        }
        for (one, _) in PLURALS {
            assert!(
                it.simple_plural && it.entries.iter().any(|e| e.0 == *one && !e.2.is_empty()),
                "plural of {one:?}"
            );
        }
    }

    #[test]
    fn the_table_is_translated_into_italian_and_levels_stay_in_words() {
        let it = i18n::catalogs().iter().find(|c| c.name == "it");
        let m = man("[permissions]\nx11=true\nnotifications=true\n");
        let lines = render_block(it, Style::PLAIN, &m, ALL, Shown::default());
        let (high, normal) = (tr_in(it, "High risk"), tr_in(it, "Normal"));
        assert_eq!(lines[0], "Protezione: Attiva");
        assert!(
            lines.iter().any(|l| l.contains(&format!("[!!] {high}"))),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains(&format!("[ ] {normal}"))),
            "{lines:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("High risk")), "{lines:?}");
    }

    #[test]
    fn rows_have_unique_ids_and_valid_levels() {
        let mut ids: Vec<_> = ROWS.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn markdown_lists_every_row() {
        let md = markdown();
        for r in ROWS {
            let words = SHORT_ROWS.iter().find(|s| s.id == r.id);
            let says = words.map_or(r.text.to_string(), |s| format!("**{}.**", s.title));
            assert!(md.contains(&says.replace("{subject}", "*x*")), "{}", r.id);
        }
    }

    #[test]
    fn readme_has_the_table() {
        let readme = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("README.md"),
        )
        .unwrap();
        let a = readme
            .find("<!-- permissions:start -->\n")
            .expect("start marker")
            + "<!-- permissions:start -->\n".len();
        let b = readme.find("<!-- permissions:end -->").expect("end marker");
        assert_eq!(
            &readme[a..b],
            markdown(),
            "README.md is out of date: paste the output of `panpak permissions --markdown`"
        );
    }
}
