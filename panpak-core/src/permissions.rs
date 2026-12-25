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
            Level::NotIsolated => "not-isolated",
        }
    }
    /// The name in the language of the catalog.
    pub fn word(self, lang: Option<&Catalog>) -> Cow<'static, str> {
        match self {
            Level::Normal => tr_in(lang, "Normal"),
            Level::Attention => tr_in(lang, "Attention"),
            Level::High => tr_in(lang, "High risk"),
            Level::NotIsolated => tr_in(lang, "Not isolated"),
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
    /// Why the isolation is only partial (High and NotIsolated rows only), as a phrase that goes after "Partial isolation:" or "No isolation:".
    pub reason: &'static str,
}

const fn row(
    id: &'static str,
    level: Level,
    icon: &'static str,
    glyph: &'static str,
    text: &'static str,
    detail: &'static str,
    reason: &'static str,
) -> Row {
    Row {
        id,
        level,
        icon,
        glyph,
        text,
        detail,
        reason,
    }
}

/// The table. Rows that make a promise the sandbox does not keep yet are not here.
pub static ROWS: &[Row] = &[
    row("outside", Level::NotIsolated, "security-low-symbolic", "\u{26a0}",
        "Asks to run with full access to the computer, like a normally installed program. You will be asked at its first start.",
        "", "it asks to run with full access to the computer, like a normally installed program"),
    row("desktop-bus", Level::NotIsolated, "dialog-warning-symbolic", "\u{26a0}", "Use the message bus of your whole desktop",
        "It can talk to every service of your session, also to start programs and to read what other apps publish. Panpak no longer isolates it.",
        "it can talk to every service of your desktop"),
    row("x11", Level::High, "dialog-warning-symbolic", "\u{26a0}", "See and control other X11 apps, what you type in them, and what you copy (X11)",
        "X11 has no walls between apps: this app can see the windows of other X11 apps, read what you type in them and control them. It can also read what you copy in any app, Wayland apps included, at any time. It cannot see Wayland windows.", "it can see and control other X11 apps and read what you copy"),
    row("pipewire", Level::High, "audio-card-symbolic", "\u{266b}", "Use the sound and video system of your session directly",
        "It can see and record every sound and video stream of your session, including the cameras and the screens that other apps share, without asking.",
        "it can see and record every sound and video stream of your session"),
    row("home-all-write", Level::High, "user-home-symbolic", "\u{2302}", "Read, change and delete everything in your home folder",
        "The whole home folder is open to it, with your documents, settings and everything other programs keep there.", "it reaches your whole home folder"),
    row("home-all-read", Level::High, "user-home-symbolic", "\u{2302}", "Read everything in your home folder",
        "The whole home folder is open to it for reading: your documents, settings and everything other programs keep there.", "it reaches your whole home folder"),
    row("home-wide-write", Level::High, "user-home-symbolic", "\u{2302}", "Read, change and delete the files of your home folder, except keys and start-up files",
        "", "it reaches your whole home folder"),
    row("home-wide-read", Level::High, "user-home-symbolic", "\u{2302}", "Read the files of your home folder, except keys",
        "", "it reaches your whole home folder"),
    row("home-secret-write", Level::High, "dialog-password-symbolic", "\u{2302}", "Read, change and delete {subject} in your home folder, a place of passwords, keys or startup files",
        "This place holds passwords, keys, browser data or files that run at login. Changing it can give the app control of your account.", "it reaches passwords, keys or startup files"),
    row("home-secret-read", Level::High, "dialog-password-symbolic", "\u{2302}", "Read {subject} in your home folder, a place of passwords, keys or startup files",
        "This place holds passwords, keys, browser data or files that run at login. The app can read them.", "it reaches passwords, keys or startup files"),
    row("processes", Level::High, "utilities-system-monitor-symbolic", "\u{2630}", "See the programs you run, with their commands, and end them",
        "", "it sees the programs you run and can end them"),
    row("ssh-agent", Level::High, "dialog-password-symbolic", "\u{2387}", "Use your SSH keys to connect to servers, without reading them",
        "", "it can use your SSH keys"),
    row("network-connect", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Connect to the network on the ports {subject}",
        "It can reach any computer on these TCP ports, also on the internet. The filter is by port, not by address.", ""),
    row("network-listen", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Accept connections from the network on the ports {subject}",
        "Other computers can connect to this app on these TCP ports.", ""),
    row("network-other", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Other network traffic, such as UDP, is not limited.",
        "", ""),
    row("network-any", Level::Attention, "network-wireless-symbolic", "\u{21c4}", "Use the network",
        "Can use the network without limits.", ""),
    row("audio", Level::Attention, "audio-input-microphone-symbolic", "\u{266a}", "Play sound and use the microphone",
        "It can use the sound system of your session: play sounds, record from the microphone, and capture what other apps are playing. It can also change the volume and the output of other apps, and make the sound system add components that run outside the protection of Panpak and can use the network for it.", ""),
    row("folder-write", Level::Attention, "folder-symbolic", "\u{25a3}", "Read, change and delete the files in your {subject} folder",
        "The folder is the one of your user-dirs.dirs, not a copy.", ""),
    row("folder-read", Level::Attention, "folder-symbolic", "\u{25a3}", "Read the files in your {subject} folder",
        "The folder is the one of your user-dirs.dirs. The app cannot change it.", ""),
    row("home-path-write", Level::Attention, "user-home-symbolic", "\u{2302}", "Read, change and delete {subject} in your home folder",
        "A place in your home folder that belongs to you, not to the app, is open to it for reading and writing.", ""),
    row("home-path-read", Level::Attention, "user-home-symbolic", "\u{2302}", "Read {subject} in your home folder",
        "A place in your home folder that belongs to you, not to the app, is open to it for reading. The app cannot change it.", ""),
    row("host-files", Level::Attention, "drive-harddisk-symbolic", "\u{26c1}", "Read the disks you connect and the shared folders of the system",
        "", ""),
    row("socket", Level::Attention, "network-server-symbolic", "\u{2301}", "Talk to the local service {subject}",
        "It can connect to this Unix socket, and so to the program that listens on it.", ""),
    row("gvfs", Level::High, "folder-remote-symbolic", "\u{2601}", "Can access network locations, shared folders and connected drives through your system's file services. This lets it read and modify any of your files.",
        "The file services of your system (GVfs) open network locations, shared folders and drives for the app, outside its isolation: what they reach, the app reaches.", "it reaches your files through the file services of your system"),
    row("devices", Level::Attention, "input-gaming-symbolic", "\u{2328}", "Be told when devices are plugged in or removed ({subject})",
        "It receives the notices that the system sends about devices that come and go, with their names and numbers.", ""),
    row("camera", Level::Attention, "camera-web-symbolic", "\u{25c9}", "Can access the camera without requiring additional confirmation each time it is used.",
        "If a virtual camera (such as OBS's) stops while this app is open, this app can take its place for the other apps.", ""),
    row("inner-sandbox", Level::Attention, "security-high-symbolic", "\u{25c8}", "Can protect the web pages it opens, isolating them from the rest of the app and of the computer.",
        "To do this, the app needs to create separate spaces for users, processes and network connections, and keep its processes confined to a limited part of the system. To allow this, Panpak enables certain system features that it normally keeps disabled.", ""),
    row("exec-written", Level::Attention, "system-run-symbolic", "\u{2699}", "Run programs that it downloads",
        "Programs that the app writes into its own folders (downloaded, unpacked or built) can be run. Without this, nothing it can write can be executed.", ""),
    row("files-chosen", Level::Normal, "document-open-symbolic", "\u{25a4}", "Open and save the files you choose in the file window of your desktop",
        "When the app asks to open or save a file, your desktop shows its own window. The app gets only the files and folders you pick there, and keeps them until it is removed.", ""),
    row("launch-files", Level::Normal, "document-open-symbolic", "\u{25a4}", "Open the files you start it with",
        "A file you open with this app (Open with, a double click, the command line) is given to it, and only that file.", ""),
    row("files-dropped", Level::Normal, "document-open-symbolic", "\u{25a4}", "Get the files you drag onto it",
        "A file or folder you drag onto the app is given to it until you log out, and the app can change it if you can. In some file managers, such as GNOME Files, a file you copy can reach the app the same way while it is in front, even if you do not paste it.", ""),
    row("url-scheme", Level::Normal, "emblem-symbolic-link", "\u{2197}", "Open the links that start with {subject}:",
        "The links of this kind, in your browser or in other apps, are given to this app.", ""),
    row("printing", Level::Normal, "printer-symbolic", "\u{2399}", "Print on the printers set up on this computer",
        "", ""),
    row("notifications", Level::Normal, "preferences-system-notifications-symbolic", "\u{25d4}", "Show notifications",
        "It can show messages in the notification area of your desktop, also while it works in the background.", ""),
    row("tray", Level::Normal, "view-pin-symbolic", "\u{25c6}", "Put an icon in the notification area",
        "It can show an icon and a menu there, and it sees which icons are there.", ""),
    row("media-keys", Level::Normal, "multimedia-player-symbolic", "\u{25b6}", "Be controlled by the media keys",
        "The shell of your desktop and the media keys of your keyboard can play, pause and skip in it.", ""),
];

pub fn row_by_id(id: &str) -> Option<&'static Row> {
    ROWS.iter()
        .find(|r| r.id == id)
        .or_else(|| (id == NO_VIEW_ROW.id).then_some(&NO_VIEW_ROW))
}

/// Not a permission: the row that `install`, `update` and `inspect` add for a package converted from an AppImage on a system without the
/// isolated view, where it starts only without isolation, after the person allowed it (PANPAK-FORMAT.md §7.9). It is not in `ROWS`, so the
/// table of permissions does not list it.
pub static NO_VIEW_ROW: Row = row(
    "no-view",
    Level::NotIsolated,
    "security-low-symbolic",
    "\u{26a0}",
    "On this system it will run without isolation, like the AppImage it comes from. You will be asked at its first start.",
    "",
    NO_VIEW_REASON,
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
    // Stable sort: the Not isolated rows first, then High, Attention and Normal; inside a level, the order of the table.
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
    if p.x11 == Some(true) {
        out.push(item(lang, "x11", vec![]));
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
    // One line for the bus, one for PipeWire and one for sound, however many of their sockets are listed (with `audio` too).
    let (mut seen_bus, mut seen_pipewire, mut seen_audio) = (false, false, false);
    out.retain(|i| match i.id {
        "desktop-bus" => !std::mem::replace(&mut seen_bus, true),
        "pipewire" => !std::mem::replace(&mut seen_pipewire, true),
        "audio" => !std::mem::replace(&mut seen_audio, true),
        _ => true,
    });
    for d in p.xdg_dirs.iter().flatten() {
        let id = if d.access == "rw" {
            "folder-write"
        } else {
            "folder-read"
        };
        out.push(item(lang, id, vec![d.name.clone()]));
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

/// The row that makes `id` unnecessary when the old version had it for the same subject.
fn covered_by(id: &str) -> Option<&'static str> {
    match id {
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

/// `added`, shown in `lang`. The two manifests are compared in English: the subjects of some rows are words that the catalog translates (the
/// categories of `devices`), and an old list in English never matches a new one in another language.
fn added_in(lang: Option<&Catalog>, old: &Manifest, new: &Manifest) -> Vec<Item> {
    let (o, n, shown) = (
        items_in(None, old),
        items_in(None, new),
        items_in(lang, new),
    );
    let mut out = Vec::new();
    // The row of sound has one word for two things, and going from the lesser to the greater is new: the sound server of Panpak (`audio = true`), or the socket of the
    // session, named in `sockets_allow` alone, which reaches more (PANPAK-FORMAT.md §9.2).
    let session_sound = |m: &Manifest, items: &[Item]| {
        items.iter().any(|i| i.id == "audio")
            && m.permissions.as_ref().and_then(|p| p.audio) != Some(true)
    };
    let more_sound = session_sound(new, &n) && !session_sound(old, &o);
    // The whole network covers any list of ports, and the note about the other traffic: going from it to ports takes nothing away.
    let had_whole_network = o.iter().any(|x| x.id == "network-any");
    // A converted app that was closed when its own sandbox did not come on, and is not any more (`inner_sandbox_else`, PANPAK-FORMAT.md §3.1.13).
    let goes_on = crate::inner_sandbox::goes_on;
    let less_strict = !goes_on(old) && goes_on(new);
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
            // A read of the whole home after a write of it goes down, so it is not new.
            if (it.id == "audio" && more_sound)
                || !has(it.id, "") && !covered_by(it.id).is_some_and(|c| has(c, ""))
            {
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
    out
}

/// The highest level of a list of items, if there is one.
pub fn top_level(items: &[Item]) -> Option<Level> {
    items.iter().map(|i| i.level).max()
}

/// The folders that the items give the app, by the ids of the rows: the subjects of every item with one of these ids, each once.
fn folders_of(items: &[Item], ids: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in items
        .iter()
        .filter(|i| ids.contains(&i.id))
        .flat_map(|i| i.subjects.iter())
    {
        if !out.contains(s) {
            out.push(s.clone());
        }
    }
    out
}

/// The first line of the summary, from the table and from what this system enforces (`enf`). Without Landlock or the seccomp filter apps do not start, and it
/// says so. Without the isolated view only a package that starts there (`starts_without_view`: `outside::starts_without_view`, a package converted
/// from an AppImage without a sandbox of its own and without programs under `/t`) starts, and only without isolation: for it the line is "No isolation: <why>", for any other
/// package it says that the package does not start here.
/// With a row of the level NotIsolated it is "No isolation: <why>", with the reasons of the NotIsolated rows, then those of the High level. Where the system keeps less than the permissions describe (a kernel below Landlock V6, with the view) it is "Reduced isolation: <why>",
/// with the reasons of the High level after the one of the system. Otherwise, as the permissions say: it never says "Full isolation" for an app that has a
/// personal folder: the folders that it can change come first ("The app can read and change the files in <folders>."), then the ones it can only read; with
/// a reason of the High level it is "Partial isolation: ..." and the folders follow.
pub fn summary(
    lang: Option<&Catalog>,
    items: &[Item],
    enf: Enforced,
    starts_without_view: bool,
) -> String {
    let limit = enf.limit();
    if limit == SystemLimit::AppsDoNotStart {
        return tr_in(lang, NOT_AVAILABLE).into_owned();
    }
    let no_view = limit == SystemLimit::NoView;
    if no_view && !starts_without_view {
        return tr_in(lang, NO_VIEW_DOES_NOT_START).into_owned();
    }
    let mut why: Vec<Cow<'static, str>> = Vec::new();
    // Without the view the converted package runs without isolation; its reason comes first, whether or not the caller added its row.
    if no_view {
        why.push(tr_in(lang, NO_VIEW_REASON));
    }
    // An app that can leave the isolation: what this system keeps does not matter for it, so the reason of the system is left out.
    let outside = no_view || top_level(items) == Some(Level::NotIsolated);
    let system = match limit {
        SystemLimit::FewerProtections => Some(FEWER_PROTECTIONS_REASON),
        SystemLimit::NoView | SystemLimit::None | SystemLimit::AppsDoNotStart => None,
    };
    if let Some(r) = system.filter(|_| !outside) {
        why.push(tr_in(lang, r));
    }
    // The items come sorted, the most serious first: the reasons of the NotIsolated rows come before those of the High rows.
    for i in items.iter().filter(|i| i.level >= Level::High) {
        let r = tr_in(lang, row_by_id(i.id).map_or("", |r| r.reason));
        if !why.contains(&r) {
            why.push(r);
        }
    }
    let writes = folders_of(items, &["folder-write", "home-path-write"]);
    let reads: Vec<String> = folders_of(items, &["folder-read", "home-path-read"])
        .into_iter()
        .filter(|r| !writes.contains(r))
        .collect();
    let mut folders = Vec::new();
    if !writes.is_empty() {
        folders.push(fill(
            &tr_in(lang, "The app can read and change the files in {folders}."),
            &[("folders", writes.join(", "))],
        ));
    }
    if !reads.is_empty() {
        folders.push(fill(
            &tr_in(lang, "The app can read the files in {folders}."),
            &[("folders", reads.join(", "))],
        ));
    }
    if why.is_empty() {
        if folders.is_empty() {
            return tr_in(lang, "Full isolation").into_owned();
        }
        return folders.join(" ");
    }
    let label = if outside {
        "No isolation:"
    } else if system.is_some() {
        "Reduced isolation:"
    } else {
        "Partial isolation:"
    };
    let mut line = format!("{} {}", tr_in(lang, label), why.join("; "));
    if !folders.is_empty() {
        line.push_str(". ");
        line.push_str(&folders.join(" "));
    }
    line
}

/// Why a package converted from an AppImage has "No isolation" on a system without the isolated view.
const NO_VIEW_REASON: &str =
    "on this system Panpak cannot keep its apps in a space separate from the rest of the computer";
/// Why the summary in the view on a kernel below Landlock V6 is "Reduced isolation": what is missing is the scope of abstract sockets and signals.
const FEWER_PROTECTIONS_REASON: &str =
    "the kernel of this system (older than Linux 6.12) lacks a protection that keeps the app away from some services of your session";
/// The summary of a package that is not converted from an AppImage on a system without the isolated view: it does not start (PANPAK-E2009).
const NO_VIEW_DOES_NOT_START: &str = "Does not start on this system: it needs Panpak's protection, which is missing here. To learn how to get it: panpak doctor";
/// The summary of a system where apps do not start (no Landlock, or no seccomp filter).
const NOT_AVAILABLE: &str = "Not available on this system: a protection that Panpak needs is missing, so apps do not start here. To learn why: panpak doctor";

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
/// view none is said, whatever the kernel: there only a package converted from an AppImage starts, as Not isolated (PANPAK-FORMAT.md §9.2).
pub fn cannot(lang: Option<&Catalog>, man: &Manifest, enf: Enforced) -> Vec<String> {
    let p = man.permissions.clone();
    let has = |f: &dyn Fn(&Permissions) -> bool| p.as_ref().is_some_and(f);
    // An app with a permission of the level NotIsolated can leave the isolation: with `host = "always"` it may get the whole computer at its
    // first start, and through the bus of the whole desktop it can start programs outside its view. No sentence about what it cannot do holds.
    if top_level(&items_in(None, man)) == Some(Level::NotIsolated) {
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
    let bus = has(&|p| {
        p.sockets_allow
            .iter()
            .flatten()
            .any(|s| crate::is_bus_socket(s))
    });
    let x11 = has(&|p| p.x11 == Some(true));
    // The native socket of PipeWire shows every stream of the session, the screens that other apps share among them.
    let pipewire = has(&|p| {
        p.sockets_allow
            .iter()
            .flatten()
            .any(|s| crate::is_pipewire_socket(s))
    });
    // The PulseAudio socket named in `sockets_allow` and the native socket of PipeWire record sound too.
    let pulse = has(&|p| {
        p.audio == Some(true)
            || p.sockets_allow
                .iter()
                .flatten()
                .any(|s| crate::is_pulse_socket(s))
    });
    let audio = pipewire || pulse;
    // The sound socket of the session lets a client change the volume and the output of other programs and make the sound server, outside the
    // sandbox, load modules that can use the network; the sound server of Panpak closes both (`Enforced::sound`, THREAT-MODEL.md KL-30), but its clients can still end the streams of other programs. The native socket of PipeWire lets a client change
    // the streams of other programs too.
    // Only `audio = true` gets the server of Panpak; a PulseAudio socket named in `sockets_allow` alone is the socket of the session.
    let server =
        has(&|p| p.audio == Some(true)) && enf.sound == crate::soundserver::Sound::Contained;
    let sound_network = pulse && !server;
    let sound_control = audio;
    // In the view the path sockets that the app does not list are not there; with the abstract sockets closed by the Landlock scope too, the
    // session bus, the X server and the agents are out of reach.
    let sockets_closed = enf.abstract_blocked(x11);
    let mut out = Vec::new();
    if !net && !sound_network {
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
    if !x11 && !pipewire && !processes && sockets_closed {
        out.push("It cannot watch other apps or read what you type in them.");
    }
    if !bus && !processes && sockets_closed && !sound_control {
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

/// The whole block for a manifest: the summary, what the app can do, and what it cannot. Lines are not indented. `under_t` is the number of
/// programs of the tree that look for their loader under `/t` (0 when the tree was not counted): without the view such an app does not start.
/// `allowed`: the installed app of that id has the consent of the person to start without the view (`outside::is_allowed`).
pub fn render_block(
    lang: Option<&Catalog>,
    style: Style,
    man: &Manifest,
    enf: Enforced,
    documents: bool,
    under_t: usize,
    allowed: bool,
) -> Vec<String> {
    let starts = crate::outside::starts_without_view(man, under_t);
    let no_view = enf.limit() == SystemLimit::NoView;
    let mut its = items_with(lang, man, documents);
    add_no_view_row(lang, &mut its, enf, starts, allowed);
    let mut out = vec![summary(lang, &its, enf, starts)];
    if no_view && starts {
        out.push(tr_in(lang, NO_VIEW_LINE).into_owned());
    }
    if its.is_empty() {
        out.push(tr_in(lang, "It asks for nothing beyond its own private folders.").into_owned());
    } else {
        out.push(tr_in(lang, "What it can do:").into_owned());
        out.extend(
            its.iter()
                .map(|i| format!("  {}", render_item(lang, style, i))),
        );
    }
    let no = cannot(lang, man, enf);
    if !no.is_empty() {
        out.push(tr_in(lang, "What it cannot do:").into_owned());
        out.extend(no.iter().map(|s| format!("  - {s}")));
    }
    out
}

/// The isolation in one word, for `inspect --json`: `unavailable` (apps do not start here; without the isolated view, every package that does
/// not start there, `outside::starts_without_view`), `none` (a permission of the level NotIsolated, or a package that starts without the view), `reduced` (the view on a
/// kernel below Landlock V6), `partial` (a permission of the High level), `full` (none of these). The cases of the system are those of the first line of the summary; the folders of
/// the person are not counted (the first line names them, the `permissions` field of the JSON lists them): an app with a folder and nothing else is `full`.
pub fn isolation_word(items: &[Item], enf: Enforced, starts_without_view: bool) -> &'static str {
    match enf.limit() {
        SystemLimit::AppsDoNotStart => "unavailable",
        SystemLimit::NoView if !starts_without_view => "unavailable",
        SystemLimit::NoView => "none",
        _ if top_level(items) == Some(Level::NotIsolated) => "none",
        SystemLimit::FewerProtections => "reduced",
        SystemLimit::None if top_level(items) == Some(Level::High) => "partial",
        SystemLimit::None => "full",
    }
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

/// The table as Markdown, in English, for the README. `panpak permissions --markdown` prints it.
pub fn markdown() -> String {
    let mut s = String::from("| Level | What the app may do | What it means |\n|---|---|---|\n");
    for r in ROWS {
        s.push_str(&format!(
            "| {} {} | {} | {} |\n",
            r.level.mark().replace('[', "\\[").replace(']', "\\]"),
            r.level.word(None),
            r.text.replace("{subject}", "*x*"),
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
        "Not isolated",
        "Full isolation",
        "Partial isolation:",
        "No isolation:",
        "Reduced isolation:",
        NO_VIEW_REASON,
        FEWER_PROTECTIONS_REASON,
        NOT_AVAILABLE,
        NO_VIEW_DOES_NOT_START,
        NO_VIEW_LINE,
        NO_VIEW_ROW.text,
        NO_VIEW_ALLOWED_TEXT,
        AUDIO_CONTAINED,
        "The app can read and change the files in {folders}.",
        "The app can read the files in {folders}.",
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
    for r in ROWS {
        v.push(r.text);
        if !r.detail.is_empty() {
            v.push(r.detail);
        }
        if !r.reason.is_empty() {
            v.push(r.reason);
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
    fn outside_is_a_row_of_its_own_level_and_the_summary_says_no_isolation() {
        let m = man("[permissions]\nhost=\"always\"\nx11=true\n");
        let its = items_in(None, &m);
        assert_eq!(
            its.iter().map(|i| (i.id, i.level)).collect::<Vec<_>>(),
            [("outside", Level::NotIsolated), ("x11", Level::High)]
        );
        // The sentence approved by the maintainer on 2026-12-15 (T-1).
        assert_eq!(its[0].text, "Asks to run with full access to the computer, like a normally installed program. You will be asked at its first start.");
        assert_eq!(
            (
                Level::NotIsolated.key(),
                Level::NotIsolated.mark(),
                &*Level::NotIsolated.word(None)
            ),
            ("not-isolated", "[!!!]", "Not isolated")
        );
        assert_eq!(summary(None, &its, ALL, false), "No isolation: it asks to run with full access to the computer, like a normally installed program; it can see and control other X11 apps and read what you copy");
        // What this system keeps does not count for an app that can leave the isolation.
        let no_view = Enforced {
            view: false,
            abi: Some(landlock::ABI::V9),
            seccomp: true,
            sound: crate::soundserver::Sound::Contained,
        };
        // Without the view a package that is not converted does not start, whatever it asks for; a converted one starts without isolation.
        assert!(summary(None, &its, no_view, false).starts_with("Does not start on this system"));
        assert_eq!(summary(None, &its, no_view, true), "No isolation: on this system Panpak cannot keep its apps in a space separate from the rest of the computer; it asks to run with full access to the computer, like a normally installed program; it can see and control other X11 apps and read what you copy");
        assert_eq!(
            (
                isolation_word(&its, ALL, false),
                isolation_word(&its, no_view, false),
                isolation_word(&its, no_view, true)
            ),
            ("none", "unavailable", "none")
        );
        // At the first start the person may give it the whole computer: no sentence about what it cannot do holds.
        assert!(cannot(None, &m, ALL).is_empty());
        // "never" is the same as no key.
        assert!(items_in(None, &man("[permissions]\nhost=\"never\"\n")).is_empty());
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
        assert_eq!(
            summary(None, &its, ALL, false),
            "No isolation: it can talk to every service of your desktop"
        );
        assert_eq!(isolation_word(&its, ALL, false), "none");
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
                ("home-wide-write", Level::High, "Read, change and delete the files of your home folder, except keys and start-up files"),
                ("processes", Level::High, "See the programs you run, with their commands, and end them"),
                ("ssh-agent", Level::High, "Use your SSH keys to connect to servers, without reading them"),
                ("host-files", Level::Attention, "Read the disks you connect and the shared folders of the system"),
            ]
        );
        assert_eq!(
            items_in(None, &man("[permissions]\nhome=\"ro\"\n"))[0].text,
            "Read the files of your home folder, except keys"
        );
        assert_eq!(summary(None, &its, ALL, false), "Partial isolation: it reaches your whole home folder; it sees the programs you run and can end them; it can use your SSH keys");
        assert_eq!(isolation_word(&its, ALL, false), "partial");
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
        let s = summary(None, &its, ALL, false);
        assert!(s.contains("file services"), "{s}");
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
        // A secret place is a reason for partial isolation; a plain folder is not.
        let plain = items_in(
            None,
            &man("[permissions]\n[[permissions.home_paths]]\npath=\"Notes\"\naccess=\"rw\"\n"),
        );
        // A folder of the person that the app can change is never "Full isolation": the folder is named in the first line.
        assert_eq!(
            summary(None, &plain, ALL, false),
            "The app can read and change the files in Notes."
        );
        let secret = items_in(
            None,
            &man("[permissions]\n[[permissions.home_paths]]\npath=\".ssh\"\naccess=\"ro\"\n"),
        );
        assert_eq!(
            summary(None, &secret, ALL, false),
            "Partial isolation: it reaches passwords, keys or startup files"
        );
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
        // They never make the isolation partial, and an update never "adds" them.
        assert_eq!(summary(None, &with, ALL, false), "Full isolation");
        assert!(added(&man(""), &m).iter().all(|i| !i.id.ends_with("-files")
            && i.id != "files-chosen"
            && i.id != "launch-files"
            && i.id != "files-dropped"));
    }

    #[test]
    fn summary_is_full_or_partial_with_the_reason() {
        let ok = items_in(
            None,
            &man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n"),
        );
        assert_eq!(summary(None, &ok, ALL, false), "Full isolation");
        let bad = items_in(None, &man("[permissions]\nx11=true\n[[permissions.home_paths]]\npath=\".\"\naccess=\"rw\"\n[[permissions.home_paths]]\npath=\".ssh\"\naccess=\"ro\"\n"));
        assert_eq!(summary(None, &bad, ALL, false), "Partial isolation: it can see and control other X11 apps and read what you copy; it reaches your whole home folder; it reaches passwords, keys or startup files");
    }

    #[test]
    fn the_first_line_says_what_the_system_keeps_with_the_view_without_it_and_without_landlock() {
        let v = |view: bool, abi: Option<landlock::ABI>, seccomp: bool| Enforced {
            view,
            abi,
            seccomp,
            sound: crate::soundserver::Sound::Contained,
        };
        let plain = items_in(
            None,
            &man("[permissions]\nnetwork=true\nnetwork_allow_tcp=[443]\n"),
        );
        let notes = items_in(None, &man("[permissions]\nx11=true\n[[permissions.home_paths]]\npath=\"Notes\"\naccess=\"ro\"\n"));
        // With the view and every layer: what the permissions say, as before.
        assert_eq!(summary(None, &plain, ALL, false), "Full isolation");
        assert_eq!(summary(None, &notes, ALL, false), "Partial isolation: it can see and control other X11 apps and read what you copy. The app can read the files in Notes.");
        assert_eq!(
            (
                isolation_word(&plain, ALL, false),
                isolation_word(&notes, ALL, false)
            ),
            ("full", "partial")
        );
        // Without the view, for every Landlock version: a package that is not converted from an AppImage does not start; a converted one has
        // no isolation, with the reason of the system first, then the ones of the app and the folders.
        let nostart = "Does not start on this system: it needs Panpak's protection, which is missing here. To learn how to get it: panpak doctor";
        let free = "No isolation: on this system Panpak cannot keep its apps in a space separate from the rest of the computer";
        for abi in [
            landlock::ABI::V1,
            landlock::ABI::V5,
            landlock::ABI::V6,
            landlock::ABI::V8,
            landlock::ABI::V9,
        ] {
            let nv = v(false, Some(abi), true);
            assert_eq!(nv.limit(), SystemLimit::NoView);
            assert_eq!(summary(None, &plain, nv, false), nostart);
            assert_eq!(summary(None, &notes, nv, false), nostart);
            assert_eq!(summary(None, &plain, nv, true), free);
            assert_eq!(
                summary(None, &notes, nv, true),
                format!(
                    "{free}; it can see and control other X11 apps and read what you copy. The app can read the files in Notes."
                )
            );
            assert_eq!(
                (
                    isolation_word(&plain, nv, false),
                    isolation_word(&plain, nv, true)
                ),
                ("unavailable", "none")
            );
        }
        let no_view = v(false, Some(landlock::ABI::V9), true);
        // The view with a kernel below Landlock V6.
        let old = v(true, Some(landlock::ABI::V5), true);
        assert_eq!(summary(None, &plain, old, false), "Reduced isolation: the kernel of this system (older than Linux 6.12) lacks a protection that keeps the app away from some services of your session");
        assert_eq!(isolation_word(&plain, old, false), "reduced");
        assert_eq!(
            summary(None, &plain, v(true, Some(landlock::ABI::V6), true), false),
            "Full isolation",
            "V6 scopes abstract sockets and signals"
        );
        // Without Landlock, or without the seccomp filter, apps do not start: the first line says it, whatever the view and the permissions.
        let not = "Not available on this system: a protection that Panpak needs is missing, so apps do not start here. To learn why: panpak doctor";
        for e in [
            v(true, None, true),
            v(false, None, true),
            v(true, Some(landlock::ABI::V9), false),
        ] {
            assert_eq!(e.limit(), SystemLimit::AppsDoNotStart, "{e:?}");
            assert_eq!(summary(None, &plain, e, false), not, "{e:?}");
            assert_eq!(summary(None, &notes, e, false), not, "{e:?}");
            assert_eq!(isolation_word(&notes, e, false), "unavailable");
        }
        // The block shows the same first line. A converted package gets, without the view, the line of what Panpak still does and the row that
        // says it will be asked; in Italian the words of the catalog.
        let m = man("");
        assert_eq!(
            render_block(None, Style::PLAIN, &m, no_view, false, 0, false)[0],
            summary(None, &[], no_view, false)
        );
        let conv = man("[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n");
        assert_eq!(
            render_block(None, Style::PLAIN, &conv, no_view, false, 0, false),
            [
                free.to_string(),
                NO_VIEW_LINE.to_string(),
                "What it can do:".to_string(),
                "  [!!!] Not isolated  On this system it will run without isolation, like the AppImage it comes from. You will be asked at its first start.".to_string(),
            ]
        );
        // Once the person allowed the app, the row no longer says that the question will come.
        let allowed = render_block(None, Style::PLAIN, &conv, no_view, false, 0, true);
        assert_eq!(
            allowed[3],
            format!("  [!!!] Not isolated  {NO_VIEW_ALLOWED_TEXT}"),
            "{allowed:?}"
        );
        assert!(
            !allowed.iter().any(|l| l.contains("You will be asked")),
            "{allowed:?}"
        );
        let it_cat = i18n::catalogs().iter().find(|c| c.name == "it");
        assert_ne!(tr_in(it_cat, NO_VIEW_ALLOWED_TEXT), NO_VIEW_ALLOWED_TEXT);
        assert!(
            !render_block(None, Style::PLAIN, &conv, ALL, false, 0, false)
                .iter()
                .any(|l| l.contains("AppImage it comes from") || l == NO_VIEW_LINE)
        );
        assert!(cannot(None, &conv, no_view).is_empty());
        let it = i18n::catalogs().iter().find(|c| c.name == "it");
        let line = &render_block(it, Style::PLAIN, &conv, no_view, false, 0, false)[0];
        let (label, why) = (tr_in(it, "No isolation:"), tr_in(it, NO_VIEW_REASON));
        assert!(
            label != "No isolation:" && why != NO_VIEW_REASON && *line == format!("{label} {why}"),
            "{line}"
        );
        assert_ne!(tr_in(it, NOT_AVAILABLE), NOT_AVAILABLE);
        // A converted package that does not start without the view, as the stub refuses it there: one with a sandbox of its own, or one whose
        // programs look for their loader under /t. It is shown as any package that does not start, with no row that says it will be asked.
        let own = man("[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n[permissions]\ninner_sandbox=\"chromium\"\n");
        for (m, under_t) in [(&own, 0), (&conv, 3)] {
            let block = render_block(None, Style::PLAIN, m, no_view, false, under_t, false);
            assert_eq!(block[0], summary(None, &[], no_view, false), "{block:?}");
            assert!(
                !block
                    .iter()
                    .any(|l| l.contains("You will be asked") || l == NO_VIEW_LINE),
                "{block:?}"
            );
            assert!(!crate::outside::starts_without_view(m, under_t));
        }
        assert!(crate::outside::starts_without_view(&conv, 0));
        assert!(!crate::outside::starts_without_view(&m, 0));
    }

    #[test]
    fn a_personal_folder_is_never_full_isolation_and_every_one_that_can_be_changed_is_in_the_first_line(
    ) {
        let folder = |access: &str, name: &str| {
            format!("[[permissions.home_paths]]\npath=\"{name}\"\naccess=\"{access}\"\n")
        };
        let xdg = |access: &str, name: &str| {
            format!("[[permissions.xdg_dirs]]\nname=\"{name}\"\naccess=\"{access}\"\n")
        };
        let line = |extra: String| {
            summary(
                None,
                &items_in(None, &man(&format!("[permissions]\n{extra}"))),
                ALL,
                false,
            )
        };
        // A folder of the home that it can change, a folder of the user-dirs that it can change, and both.
        assert_eq!(
            line(folder("rw", "Notes")),
            "The app can read and change the files in Notes."
        );
        assert_eq!(
            line(xdg("rw", "documents")),
            "The app can read and change the files in documents."
        );
        assert_eq!(
            line(folder("rw", "Notes") + &xdg("rw", "music")),
            "The app can read and change the files in music, Notes."
        );
        // One it can only read is not "Full isolation" either, and says so; a folder that is both is named once.
        assert_eq!(
            line(folder("ro", "Notes")),
            "The app can read the files in Notes."
        );
        assert_eq!(
            line(folder("rw", "Notes") + &folder("ro", "Papers")),
            "The app can read and change the files in Notes. The app can read the files in Papers."
        );
        // With a reason of the High level the folders follow it.
        assert_eq!(
            line(folder("rw", "Notes") + &folder("ro", ".ssh")),
            "Partial isolation: it reaches passwords, keys or startup files. The app can read and change the files in Notes."
        );
        // Nothing of the person: still full isolation (the dialog and the files given at the start are not a folder).
        assert_eq!(
            line("network=true\nnetwork_allow_tcp=[443]\n".into()),
            "Full isolation"
        );
        // Every change of a personal folder is in the block that comes before the question, in the first line and in the list.
        let block = render_block(
            None,
            Style {
                color: false,
                unicode: false,
            },
            &man(&format!("[permissions]\n{}", folder("rw", "Notes"))),
            Enforced {
                view: true,
                abi: Some(ABI::V9),
                seccomp: true,
                sound: crate::soundserver::Sound::Contained,
            },
            true,
            0,
            false,
        );
        assert_eq!(block[0], "The app can read and change the files in Notes.");
        assert!(
            block
                .iter()
                .any(|l| l.contains("Read, change and delete Notes in your home folder")),
            "{block:?}"
        );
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
        // Where the sound server of Panpak cannot be started (PulseAudio, no user systemd), the sound server of the
        // session can reach the network and the streams of other programs for the app.
        let open = |extra: &str| {
            cannot(
                None,
                &man(extra),
                Enforced {
                    sound: crate::soundserver::Sound::Session,
                    ..ALL
                },
            )
        };
        assert_eq!(
            open("[permissions]\naudio=true\n"),
            without(&[MIC, NET, DESKTOP])
        );
        assert_eq!(
            open("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/pulse/native\"]\n"),
            // Any listed socket takes away the sentence on secrets too.
            without(&[MIC, NET, DESKTOP, SECRETS])
        );
        assert_eq!(open(""), without(&[]), "no audio: nothing changes");
        // The native socket of PipeWire records sound and shows the screens that other apps share; the PulseAudio socket named in
        // sockets_allow records sound.
        let pw = full("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/pipewire-0\"]\n");
        assert!(
            !pw.iter().any(|l| l == MIC || l == APPS || l == DESKTOP),
            "{pw:?}"
        );
        assert!(pw.iter().any(|l| l == NET), "{pw:?}");
        let pulse = full("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/pulse/native\"]\n");
        assert!(!pulse.iter().any(|l| l == MIC), "{pulse:?}");
        assert!(pulse.iter().any(|l| l == APPS), "{pulse:?}");
        // That socket is the one of the session even where the server of Panpak closes module loading: no sentence on the network.
        assert!(!pulse.iter().any(|l| l == NET || l == DESKTOP), "{pulse:?}");
        // X11 turns the abstract-socket scope off: no claim about other apps, the desktop or the secrets any more.
        assert_eq!(
            full("[permissions]\nx11=true\n"),
            without(&[APPS, DESKTOP, SECRETS])
        );
        // The bus of the whole desktop can start programs outside the view (the level NotIsolated): no claim at all.
        assert!(full("[permissions]\nsockets_allow=[\"$XDG_RUNTIME_DIR/bus\"]\n").is_empty());
        assert_eq!(
            full("[permissions]\nsockets_allow=[\"/run/x/y.sock\"]\n"),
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
        let lines = render_block(it, Style::PLAIN, &m, ALL, false, 0, false);
        let (partial, high, normal) = (
            tr_in(it, "Partial isolation:"),
            tr_in(it, "High risk"),
            tr_in(it, "Normal"),
        );
        assert!(
            partial != "Partial isolation:" && lines[0].starts_with(&*partial),
            "{lines:?}"
        );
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
        for r in ROWS {
            assert_eq!(
                r.level >= Level::High,
                !r.reason.is_empty(),
                "{}: a High or NotIsolated row has a reason and only such a row",
                r.id
            );
        }
    }

    #[test]
    fn markdown_lists_every_row() {
        let md = markdown();
        for r in ROWS {
            assert!(md.contains(&r.text.replace("{subject}", "*x*")), "{}", r.id);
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
