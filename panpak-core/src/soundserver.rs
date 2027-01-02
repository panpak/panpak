// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sound server of the apps with `audio` (PANPAK-FORMAT.md §9.2, THREAT-MODEL.md KL-30), and what `panpak doctor` says about it.
//!
//! A client of the PulseAudio socket of the session can change the volume and the output of every program and load modules into the
//! server, which runs outside the sandbox. Where the session's server is pipewire-pulse, the apps get a server of Panpak instead: a second
//! pipewire-pulse, one for the session, started by the first app with `audio` as a transient unit of the user's systemd. Its configuration
//! is the one of the user's pipewire-pulse, as `pw-config` (a tool of PipeWire) merges it, with only the values of Panpak changed: one
//! socket whose clients have the access `restricted` (the one of a Flatpak app), no name on the bus and no module loading (below PipeWire
//! 1.1.81, which cannot turn it off, by a filter for each copy of an app: `pulsefilter`); it takes the six modules of the shipped file and no command of the configuration. Nothing is written in the configuration of
//! the user or of the system. Doctor does not read that configuration: it names
//! the server of the session (by its processes, or by the socket unit of pipewire-pulse in the user's systemd) and reads the version of
//! PipeWire from the name of the libpipewire that the PipeWire processes of the user load. It reads `/proc`, asks systemd, and starts nothing.

use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The sound server of the session (`find_server`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Server {
    /// pipewire-pulse; `version` is the code of the libpipewire of the user's PipeWire processes (major * 1000 + minor * 100 + micro, as in the
    /// file name `libpipewire-0.3.so.0.<code>.0`, from meson.build of PipeWire), when it could be read.
    PipewirePulse {
        version: Option<u32>,
    },
    PulseAudio,
}

/// The version 1.6.3 of PipeWire as a library code: from it the LADSPA modules open only libraries under their search path.
pub const PIPEWIRE_LADSPA_LIMIT: u32 = 1603;

/// From PipeWire 1.1.81 (NEWS: "An option was added to disable module loading and unloading"), pipewire-pulse reads
/// `pulse.allow-module-loading`: the server of Panpak turns module loading off only from this version; an older one ignores the key.
pub const PIPEWIRE_MODULE_SWITCH: u32 = 1181;

/// `1602` gives "1.6.2".
pub fn version_text(code: u32) -> String {
    format!("{}.{}.{}", code / 1000, (code % 1000) / 100, code % 100)
}

/// The code in a path like `/usr/lib/x86_64-linux-gnu/libpipewire-0.3.so.0.1602.0`, in the text of `/proc/<pid>/maps`.
pub fn libpipewire_code(maps: &str) -> Option<u32> {
    maps.lines().find_map(|line| {
        let path = line.split_whitespace().nth(5)?;
        let name = Path::new(path).file_name()?.to_str()?;
        let rest = name.strip_prefix("libpipewire-0.3.so.0.")?;
        let (code, tail) = rest.split_once('.')?;
        if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        code.parse().ok()
    })
}

/// The processes of this user that tell the sound server of the session and the version of PipeWire: the first of each name, among those
/// in the same mount namespace as this process. An app in the view runs in a namespace of its own, so it cannot pass for one of them.
#[derive(Debug, Default)]
struct Processes {
    pipewire_pulse: Option<u32>,
    pulseaudio: bool,
    pipewire: Option<u32>,
    wireplumber: Option<u32>,
}

fn user_processes() -> Processes {
    let mut out = Processes::default();
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    let Ok(own) = std::fs::read_link("/proc/self/ns/mnt") else {
        return out;
    };
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in dir.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let dir = entry.path();
        let Ok(meta) = std::fs::metadata(&dir) else {
            continue;
        };
        if meta.uid() != uid || !same_mount_ns(pid, &own) {
            continue;
        }
        let Ok(comm) = std::fs::read_to_string(dir.join("comm")) else {
            continue;
        };
        let first = |slot: &mut Option<u32>| *slot = slot.or(Some(pid));
        match comm.trim_end() {
            "pipewire-pulse" => first(&mut out.pipewire_pulse),
            "pulseaudio" => out.pulseaudio = true,
            "pipewire" => first(&mut out.pipewire),
            "wireplumber" => first(&mut out.wireplumber),
            _ => {}
        }
    }
    out
}

/// Is the process `pid` in the mount namespace `own` (the text of the link `/proc/self/ns/mnt`)? No when it cannot be read.
fn same_mount_ns(pid: u32, own: &Path) -> bool {
    std::fs::read_link(format!("/proc/{pid}/ns/mnt")).is_ok_and(|ns| ns == own)
}

/// The private socket that the user's systemd makes in its runtime folder when it starts, before it has a bus.
fn systemd_private(rt: &Path) -> bool {
    rt.join("systemd/private").exists()
}

/// Is there a user systemd for the runtime folder `rt`, as `inspect`, `install` and `doctor` say it: its private socket is there. A file test
/// only: they never connect to the bus. A start asks the bus too (`expected`), and gets the socket of the session only when there is
/// neither that socket nor the name of systemd on the bus; where these differ, the text says the socket of the session, which is wider.
pub fn user_systemd(rt: &Path) -> bool {
    systemd_private(rt)
}

/// Does the user's systemd have `pipewire-pulse.socket` listening? A question only: nothing is started. `Some(false)` when there is no user
/// systemd to ask; `None` when it is there and did not answer, so the answer is not known. `start`: for a start, which asks the bus also
/// without `systemd/private`, and with it waits this long for each answer; else for what is shown, which never asks it then (the text says the socket of the session, which is wider).
fn socket_unit_listening(start: Option<Duration>) -> Option<bool> {
    let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return Some(false);
    };
    socket_unit_listening_in(&rt, start)
}

/// `socket_unit_listening` for the runtime folder `rt`.
fn socket_unit_listening_in(rt: &Path, start: Option<Duration>) -> Option<bool> {
    // For what is shown, without `systemd/private` there is no user systemd (as for `user_systemd`), and the bus is not asked. For a start,
    // no user systemd is neither that socket nor the name of systemd on the bus; a systemd that is there and not on its bus yet cannot say:
    // not known.
    let private = systemd_private(rt);
    if !private && start.is_none() {
        return Some(false);
    }
    let bus = rt.join("bus");
    if !bus.exists() {
        return (!private).then_some(false);
    }
    let wait = start.filter(|_| private).unwrap_or(ASK_WAIT);
    let mut c = crate::dbus::Connection::open(&bus, wait).ok()?;
    if !crate::dbus::manager_on_bus(&mut c).ok()? {
        return (!private).then_some(false);
    }
    crate::dbus::unit_active_state(&mut c, SESSION_SOCKET_UNIT)
        .ok()
        .map(|s| s.as_deref() == Some("active"))
}

/// The limit of each answer of the bus to the question above, and the one for the start of an app, which does not wait for a slow bus: the server is then not known, and
/// expected.
const ASK_WAIT: Duration = Duration::from_secs(2);
const ASK_WAIT_AT_START: Duration = Duration::from_millis(500);

/// The socket unit of the user's systemd that starts pipewire-pulse at the first connection to the PulseAudio socket.
pub const SESSION_SOCKET_UNIT: &str = "pipewire-pulse.socket";

/// The sound server of the session: pipewire-pulse when a process of this user has that name, or when no PulseAudio runs and the user's systemd
/// has `pipewire-pulse.socket` listening (pipewire-pulse often waits for its first client; it is not started here); else PulseAudio when a
/// process of that name runs. The version of PipeWire comes from the libpipewire loaded by any PipeWire process of the user. For what is shown
/// (doctor, the explanation of `audio`): a systemd that does not answer counts as no server, so the text says the socket of the session.
pub fn find_server() -> Option<Server> {
    server_of_session(None).unwrap_or(None)
}

/// `find_server`, with an error when the user's systemd had to be asked and did not answer: the server is not known, which never gives the
/// socket of the session to a start.
pub fn find_server_checked() -> Result<Option<Server>, String> {
    server_of_session(Some(ASK_WAIT_AT_START))
}

/// The same question before the server of Panpak is started, with more time for each answer: a start expects the server also when the answer did not come.
pub fn find_server_to_start() -> Result<Option<Server>, String> {
    server_of_session(Some(ASK_WAIT))
}

/// The two above: `start` as for `socket_unit_listening`.
fn server_of_session(start: Option<Duration>) -> Result<Option<Server>, String> {
    from_processes(
        &user_processes(),
        || socket_unit_listening(start),
        |pid| {
            std::fs::read_to_string(format!("/proc/{pid}/maps"))
                .ok()
                .as_deref()
                .and_then(libpipewire_code)
        },
    )
}

fn from_processes(
    p: &Processes,
    listening: impl FnOnce() -> Option<bool>,
    version_of: impl Fn(u32) -> Option<u32>,
) -> Result<Option<Server>, String> {
    let pipewire = || {
        let version = [p.pipewire_pulse, p.pipewire, p.wireplumber]
            .into_iter()
            .flatten()
            .find_map(&version_of);
        Some(Server::PipewirePulse { version })
    };
    if p.pipewire_pulse.is_some() {
        return Ok(pipewire());
    }
    if p.pulseaudio {
        return Ok(Some(Server::PulseAudio));
    }
    match listening() {
        Some(true) => Ok(pipewire()),
        Some(false) => Ok(None),
        None => Err(format!(
            "the user's systemd did not report whether {SESSION_SOCKET_UNIT} is listening"
        )),
    }
}

/// The program that runs the server of Panpak: `pipewire` of the system (pipewire-pulse is a name of the same program), never one chosen by a
/// running process or by `PATH` (`hostprog`).
fn pipewire_program() -> Option<PathBuf> {
    crate::hostprog::find("pipewire")
}

/// The folder of the server of Panpak in the runtime folder of the user.
pub const SOUND_DIR: &str = "panpak-sound";

/// The transient unit of the user's systemd that runs the server of the runtime folder `rt`: the name keeps it to one for each folder (systemd refuses a second unit of
/// the same name while the first is there). Only a folder that is not the one of the login has a name of its own, made from its path.
pub fn sound_unit(rt: &Path) -> String {
    use sha2::Digest;
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: getuid cannot fail.
    if rt == Path::new(&format!("/run/user/{}", unsafe { libc::getuid() })) {
        return "panpak-sound.service".into();
    }
    let hash = sha2::Sha256::digest(rt.as_os_str().as_bytes());
    format!("panpak-sound-{}.service", crate::hex(&hash[..8]))
}

/// Its places. `socket_dir` holds only the socket and is the only part an app sees, read-only, as `$XDG_RUNTIME_DIR/pulse`; `state_dir` holds
/// its configuration and its pid file and is never shown to an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundPaths {
    pub socket_dir: PathBuf,
    pub socket: PathBuf,
    pub state_dir: PathBuf,
    pub config: PathBuf,
}

pub fn sound_paths(runtime_dir: &Path) -> SoundPaths {
    let base = runtime_dir.join(SOUND_DIR);
    let socket_dir = base.join("socket");
    let state_dir = base.join("state");
    SoundPaths {
        socket: socket_dir.join("native"),
        config: state_dir.join("panpak-sound.conf"),
        socket_dir,
        state_dir,
    }
}

/// Does an app need the filter in front of the server of Panpak (`pulsefilter`)? Unless the process that listens on `socket` now has a PipeWire that turns module loading
/// off (the server may be older than the PipeWire of the session, which an update restarted): also when that is not known, as while the server is still starting.
pub fn needs_filter(socket: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let version = connect_now(socket).and_then(|s| {
        // SAFETY: getsockopt into a ucred, plain data, of the stated size.
        let (r, peer) = unsafe {
            let mut c: libc::ucred = std::mem::zeroed();
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            let to = (&mut c as *mut libc::ucred).cast();
            let (level, name) = (libc::SOL_SOCKET, libc::SO_PEERCRED);
            (
                libc::getsockopt(s.as_raw_fd(), level, name, to, &mut len),
                c,
            )
        };
        let maps = std::fs::read_to_string(format!("/proc/{}/maps", peer.pid)).ok()?;
        // The lowest one counts: a name too many can only bring a filter that was not needed.
        let lowest = maps.lines().filter_map(libpipewire_code).min();
        lowest.filter(|_| r == 0)
    });
    version.is_none_or(|v| v < PIPEWIRE_MODULE_SWITCH)
}

/// What an app with `audio` in the isolated view gets on this system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// The server of Panpak, with module loading off (pipewire-pulse from 1.1.81) or the filter in front of it (`needs_filter`).
    Contained,
    /// The socket of the session: PulseAudio, no user systemd on the bus, no `pw-config` or `pipewire` of the system, or no sound server found.
    Session,
}

/// `Sound` here, for the explanation of `audio` and the list of what an app cannot do: the server of Panpak when pipewire-pulse runs, the
/// runtime folder has the bus of the user's systemd, and `pw-config` and `pipewire` are programs of the system. A start whose server is not
/// ready never gets the socket of the session: what the app asks waits a moment for the server (the filter of the runtime), and is closed when it does not come.
pub fn sound_state(runtime_dir: Option<&Path>) -> Sound {
    if !runtime_dir.is_some_and(user_systemd) {
        return Sound::Session;
    }
    let server = find_server();
    if !matches!(server, Some(Server::PipewirePulse { .. }))
        || pw_config_here().is_none()
        || pipewire_program().is_none()
    {
        return Sound::Session;
    }
    Sound::Contained
}

/// `pw-config` of the system (`hostprog`). It came with PipeWire 0.3.70.
fn pw_config_here() -> Option<PathBuf> {
    crate::hostprog::find("pw-config")
}

/// A JSON value as `pw-config` prints it; objects keep the order of their keys and numbers their text.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

/// Deeper nesting than this is refused (a configuration of PipeWire has a few levels).
const JSON_DEPTH: usize = 32;

/// Reads one JSON value that fills `text` (spaces around it allowed).
pub fn parse_json(text: &str) -> Result<Json, String> {
    struct P<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
        }
        fn err<T>(&self, what: &str) -> Result<T, String> {
            Err(format!("{what} at byte {}", self.i))
        }
        fn lit(&mut self, w: &str, v: Json) -> Result<Json, String> {
            if self.b[self.i..].starts_with(w.as_bytes()) {
                self.i += w.len();
                Ok(v)
            } else {
                self.err("unknown word")
            }
        }
        fn string(&mut self) -> Result<String, String> {
            self.i += 1;
            let mut out: Vec<u8> = Vec::new();
            loop {
                let Some(&c) = self.b.get(self.i) else {
                    return self.err("unterminated string");
                };
                self.i += 1;
                match c {
                    b'"' => return String::from_utf8(out).or_else(|_| self.err("not UTF-8")),
                    b'\\' => {
                        let Some(&e) = self.b.get(self.i) else {
                            return self.err("unterminated string");
                        };
                        self.i += 1;
                        match e {
                            b'"' | b'\\' | b'/' => out.push(e),
                            b'b' => out.push(8),
                            b'f' => out.push(12),
                            b'n' => out.push(b'\n'),
                            b'r' => out.push(b'\r'),
                            b't' => out.push(b'\t'),
                            b'u' => {
                                let hex = |p: &mut Self| -> Result<u32, String> {
                                    let h =
                                        p.b.get(p.i..p.i + 4)
                                            .and_then(|h| std::str::from_utf8(h).ok());
                                    let v = h.and_then(|h| u32::from_str_radix(h, 16).ok());
                                    p.i += 4;
                                    v.ok_or_else(|| format!("bad escape at byte {}", p.i))
                                };
                                let mut u = hex(self)?;
                                if (0xD800..0xDC00).contains(&u)
                                    && self.b[self.i..].starts_with(b"\\u")
                                {
                                    self.i += 2;
                                    let lo = hex(self)?;
                                    u = 0x10000
                                        + ((u - 0xD800) << 10)
                                        + (lo.wrapping_sub(0xDC00) & 0x3FF);
                                }
                                let ch = char::from_u32(u).unwrap_or('\u{FFFD}');
                                out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                            }
                            _ => return self.err("bad escape"),
                        }
                    }
                    c if c < 0x20 => return self.err("control character in a string"),
                    c => out.push(c),
                }
            }
        }
        fn value(&mut self, depth: usize) -> Result<Json, String> {
            if depth > JSON_DEPTH {
                return self.err("too deep");
            }
            self.ws();
            match self.b.get(self.i) {
                None => self.err("missing value"),
                Some(b'{') => {
                    self.i += 1;
                    let mut v = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return Ok(Json::Obj(v));
                    }
                    loop {
                        self.ws();
                        if self.b.get(self.i) != Some(&b'"') {
                            return self.err("expected a key");
                        }
                        let k = self.string()?;
                        self.ws();
                        if self.b.get(self.i) != Some(&b':') {
                            return self.err("expected ':'");
                        }
                        self.i += 1;
                        v.push((k, self.value(depth + 1)?));
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b'}') => {
                                self.i += 1;
                                return Ok(Json::Obj(v));
                            }
                            _ => return self.err("expected ',' or '}'"),
                        }
                    }
                }
                Some(b'[') => {
                    self.i += 1;
                    let mut v = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return Ok(Json::Arr(v));
                    }
                    loop {
                        v.push(self.value(depth + 1)?);
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b']') => {
                                self.i += 1;
                                return Ok(Json::Arr(v));
                            }
                            _ => return self.err("expected ',' or ']'"),
                        }
                    }
                }
                Some(b'"') => self.string().map(Json::Str),
                Some(b't') => self.lit("true", Json::Bool(true)),
                Some(b'f') => self.lit("false", Json::Bool(false)),
                Some(b'n') => self.lit("null", Json::Null),
                Some(c) if *c == b'-' || c.is_ascii_digit() => {
                    let st = self.i;
                    while self.i < self.b.len()
                        && matches!(
                            self.b[self.i],
                            b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'
                        )
                    {
                        self.i += 1;
                    }
                    Ok(Json::Num(
                        String::from_utf8_lossy(&self.b[st..self.i]).into_owned(),
                    ))
                }
                Some(_) => self.err("unexpected character"),
            }
        }
    }
    let mut p = P {
        b: text.as_bytes(),
        i: 0,
    };
    let v = p.value(0)?;
    p.ws();
    if p.i != p.b.len() {
        return p.err("text after the value");
    }
    Ok(v)
}

impl Json {
    /// JSON text, which PipeWire reads too (its format is a superset of JSON).
    pub fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => out.push_str(n),
            Json::Str(s) => {
                out.push('"');
                for c in s.chars() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                        c => out.push(c),
                    }
                }
                out.push('"');
            }
            Json::Arr(v) => {
                out.push('[');
                for (i, x) in v.iter().enumerate() {
                    out.push_str(if i == 0 { " " } else { ", " });
                    x.write(out);
                }
                out.push_str(" ]");
            }
            Json::Obj(v) => {
                out.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    out.push_str(if i == 0 { " " } else { ", " });
                    Json::Str(k.clone()).write(out);
                    out.push_str(": ");
                    x.write(out);
                }
                out.push_str(" }");
            }
        }
    }
    #[cfg(test)]
    fn text(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }
}

/// The sections of the configuration of pipewire-pulse that the server of Panpak takes from `pw-config`: the values (properties of the
/// context, of the streams and of the pulse layer, with their rules, and the quirks of `pulse.rules`), the names of the SPA libraries, and
/// the modules, of which only those of `MODULES` are kept. `pulse.cmd` and `context.exec` are not taken: they would make a second copy of
/// the modules and programs that the server of the session already started.
pub const SECTIONS: [&str; 9] = [
    "context.properties",
    "context.properties.rules",
    "context.spa-libs",
    "context.modules",
    "stream.properties",
    "stream.rules",
    "pulse.properties",
    "pulse.properties.rules",
    "pulse.rules",
];

/// The modules of the `pipewire-pulse.conf` that PipeWire ships; of each the first entry of the merged configuration is kept, with its
/// arguments, and any other module is left out.
pub const MODULES: [&str; 6] = [
    "libpipewire-module-rt",
    "libpipewire-module-protocol-native",
    "libpipewire-module-client-node",
    "libpipewire-module-adapter",
    "libpipewire-module-metadata",
    "libpipewire-module-protocol-pulse",
];

/// Output of `pw-config` larger than this is refused.
const PW_CONFIG_MAX: u64 = 1 << 20;
/// `pw-config` reads a few files; one that does not end in this time is stopped. Only the start that holds `STARTING_LOCK` waits for it.
const PW_CONFIG_WAIT: Duration = Duration::from_secs(10);

/// Why a try to start the server failed. `lasting`: another try a moment later ends the same way, so nobody needs to wait for it; the time is the one from which that is known,
/// for a minute. Only what is sure is lasting: a configuration that cannot be made, a service that is not there any more (and no other is made in the minute, `MADE_EVERY`). What
/// can depend on the moment (the bus, the login, a busy computer) is not.
#[derive(Debug)]
pub struct Failure {
    pub why: String,
    pub lasting: Option<SystemTime>,
}

impl Failure {
    fn lasting(why: String) -> Failure {
        let lasting = Some(SystemTime::now());
        Failure { why, lasting }
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Failure {
        Failure { why, lasting: None }
    }
}

/// A run of `pw-config` for one section of the configuration of pipewire-pulse of this user, started and not yet waited for. `pw-config`
/// merges the section as pipewire-pulse merges it (the same loader of libpipewire: the shipped file, then the folders
/// `pipewire-pulse.conf.d` of the distribution, of `/etc` and of the user).
struct PwConfigRun {
    section: &'static str,
    child: std::process::Child,
    reader: std::thread::JoinHandle<Vec<u8>>,
}

fn start_pw_config(pw_config: &Path, section: &'static str) -> Result<PwConfigRun, String> {
    use std::io::Read;
    let mut child = std::process::Command::new(pw_config)
        .args(["-N", "-r", "-n", "pipewire-pulse.conf", "merge", section])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", pw_config.display()))?;
    let mut out = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = (&mut out).take(PW_CONFIG_MAX + 1).read_to_end(&mut v);
        v
    });
    Ok(PwConfigRun {
        section,
        child,
        reader,
    })
}

impl PwConfigRun {
    /// Waits for the run until `until`, and stops it past that.
    fn finish(mut self, until: Instant, wait: Duration) -> Result<Json, Failure> {
        let section = self.section;
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(2)),
                other => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return Err(match other {
                        Err(e) => format!("pw-config: {e}"),
                        _ => format!("pw-config did not finish within {}", duration_text(wait)),
                    }
                    .into());
                }
            }
        };
        let bytes = self.reader.join().unwrap_or_default();
        if !status.success() {
            let why = format!("pw-config merge {section}: {status}");
            // Ended by a signal: not by itself.
            return Err(match status.code() {
                Some(_) => Failure::lasting(why),
                None => why.into(),
            });
        }
        if bytes.len() as u64 > PW_CONFIG_MAX {
            return Err(
                format!("pw-config merge {section}: more than {PW_CONFIG_MAX} bytes").into(),
            );
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| Failure::lasting(format!("pw-config merge {section}: not UTF-8")))?;
        parse_json(&text).map_err(|e| Failure::lasting(format!("pw-config merge {section}: {e}")))
    }
}

/// The sections of `SECTIONS`, merged by `pw-config`. The runs go at the same time and all must end within `PW_CONFIG_WAIT`; after a
/// failure the runs still going are stopped, and every run is waited for.
pub fn merged_sections(pw_config: &Path) -> Result<Vec<(String, Json)>, Failure> {
    merged_sections_within(pw_config, PW_CONFIG_WAIT)
}

/// `merged_sections` with the wait as a parameter, for the tests.
fn merged_sections_within(
    pw_config: &Path,
    wait: Duration,
) -> Result<Vec<(String, Json)>, Failure> {
    let until = Instant::now() + wait;
    let mut runs = Vec::new();
    let mut failed = None;
    for section in SECTIONS {
        match start_pw_config(pw_config, section) {
            Ok(r) => runs.push(r),
            Err(e) => {
                failed = Some(e.into());
                break;
            }
        }
    }
    let mut out = Vec::new();
    for r in runs {
        let section = r.section;
        let by = if failed.is_some() {
            Instant::now()
        } else {
            until
        };
        match r.finish(by, wait) {
            Ok(j) => out.push((section.to_string(), j)),
            Err(e) => {
                failed.get_or_insert(e);
            }
        }
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

/// A path that can be written in the configuration as it is: absolute, short enough for a Unix socket, and only letters, digits and `/._-`.
fn plain(path: &Path) -> Option<&str> {
    let s = path.to_str()?;
    (s.starts_with('/')
        && s.len() < 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)))
    .then_some(s)
}

/// The access that the clients of the server of Panpak get: the one of a Flatpak app for WirePlumber.
const CLIENT_ACCESS: &str = "restricted";

/// The values of Panpak, the only ones that differ from the server of the session.
fn ours(socket: &str) -> Vec<(String, Json)> {
    vec![
        (
            "server.address".into(),
            Json::Arr(vec![Json::Obj(vec![
                ("address".into(), Json::Str(format!("unix:{socket}"))),
                ("client.access".into(), Json::Str(CLIENT_ACCESS.into())),
            ])]),
        ),
        ("server.dbus-name".into(), Json::Str(String::new())),
        ("pulse.allow-module-loading".into(), Json::Bool(false)),
    ]
}

/// A rule whose match holds for any properties: `key` is either missing (`null`) or has a value that the regular expression `.*`
/// matches. Read in `find_match` of `conf.c`, PipeWire 1.0.5 and 1.6.11.
fn rule_for_all(key: &str, update: Vec<(String, Json)>) -> Json {
    Json::Obj(vec![
        (
            "matches".into(),
            Json::Arr(vec![
                Json::Obj(vec![(key.into(), Json::Null)]),
                Json::Obj(vec![(key.into(), Json::Str("~.*".into()))]),
            ]),
        ),
        (
            "actions".into(),
            Json::Obj(vec![("update-props".into(), Json::Obj(update))]),
        ),
    ])
}

/// Sets `key` in an object: in its place when it is there, else at the end.
fn set(obj: &mut Vec<(String, Json)>, key: &str, v: Json) {
    match obj.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = v,
        None => obj.push((key.into(), v)),
    }
}

/// The configuration of the server of Panpak from the merged sections (`SECTIONS`, in any order; a missing one counts as empty). The values
/// of Panpak (`ours`) are set where pipewire-pulse applies them last (read in pulse-server.c, 1.0.5 and 1.6.11): in `pulse.properties`,
/// which comes after the arguments of the module, without `config.ext` (`pw-config` already merged the section it names); in a last rule of
/// `pulse.properties.rules` (1.1 and later), whose match holds whatever the configuration sets; and in `vm.overrides`, which a server on a
/// virtual machine applies after the rules: it is set in both places to the user's (an object, or a string that holds one) without the keys
/// of Panpak, then those keys. `context.exec` and `pulse.cmd` are empty. None when the path of the socket cannot be written in it, or the
/// modules lack the native protocol or the pulse layer.
pub fn compose_config(sections: &[(String, Json)], socket: &Path) -> Result<String, String> {
    let sock = plain(socket).ok_or("the runtime folder cannot be written in the configuration")?;
    let get = |name: &str| {
        sections
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    let obj = |name: &str| match get(name) {
        Some(Json::Obj(o)) => o,
        _ => Vec::new(),
    };
    let arr = |name: &str| match get(name) {
        Some(Json::Arr(a)) => a,
        _ => Vec::new(),
    };
    let mine = ours(sock);
    let mut modules: Vec<Json> = Vec::new();
    let mut have: Vec<String> = Vec::new();
    for m in arr("context.modules") {
        let name = match &m {
            Json::Obj(o) => o
                .iter()
                .find(|(k, _)| k == "name")
                .and_then(|(_, v)| match v {
                    Json::Str(s) => Some(s.clone()),
                    _ => None,
                }),
            _ => None,
        };
        if let Some(n) = name.filter(|n| MODULES.contains(&n.as_str()) && !have.contains(n)) {
            have.push(n);
            modules.push(m);
        }
    }
    for need in [
        "libpipewire-module-protocol-native",
        "libpipewire-module-protocol-pulse",
    ] {
        if !have.iter().any(|h| h == need) {
            return Err(format!("the configuration of pipewire-pulse has no {need}"));
        }
    }
    let mut pulse = obj("pulse.properties");
    pulse.retain(|(k, _)| k != "config.ext");
    let mut vm = match pulse.iter().find(|(k, _)| k == "vm.overrides") {
        Some((_, Json::Obj(o))) => o.clone(),
        Some((_, Json::Str(t))) => match parse_json(t) {
            Ok(Json::Obj(o)) => o,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    vm.retain(|(k, _)| !mine.iter().any(|(m, _)| m == k));
    vm.extend(mine.iter().cloned());
    let mut last = mine.clone();
    last.push(("vm.overrides".into(), Json::Obj(vm)));
    for (k, v) in &last {
        set(&mut pulse, k, v.clone());
    }
    let mut rules = arr("pulse.properties.rules");
    rules.push(rule_for_all("panpak.sound", last));
    let mut out = String::from(
        "# Written by Panpak at each start of its sound server (PANPAK-FORMAT.md 9.2), from the configuration of pipewire-pulse merged by\n\
         # pw-config: only the address, the access of its clients, the name on the bus and module loading differ. Not read by other programs.\n",
    );
    let mut line = |name: &str, v: Json| {
        out.push_str(name);
        out.push_str(" = ");
        v.write(&mut out);
        out.push('\n');
    };
    for name in [
        "context.properties",
        "context.spa-libs",
        "stream.properties",
    ] {
        line(name, Json::Obj(obj(name)));
    }
    for name in ["context.properties.rules", "stream.rules"] {
        line(name, Json::Arr(arr(name)));
    }
    // pipewire-pulse applies `pulse.rules` to the properties of a client after it has taken those the client sends, and before it connects
    // the client to PipeWire, which keeps the first value of `pipewire.client.access` (read in pulse-server.c and impl-client.c, 1.0.5 and
    // 1.6.11). Below 1.6.12 a client can send that property itself and WirePlumber then gives it the access it named, so a last rule sets
    // the access again for every client.
    let mut clients = arr("pulse.rules");
    clients.push(rule_for_all(
        "pipewire.client.access",
        vec![(
            "pipewire.client.access".into(),
            Json::Str(CLIENT_ACCESS.into()),
        )],
    ));
    line("pulse.rules", Json::Arr(clients));
    line("context.modules", Json::Arr(modules));
    line("context.exec", Json::Arr(Vec::new()));
    line("pulse.cmd", Json::Arr(Vec::new()));
    line("pulse.properties", Json::Obj(pulse));
    line("pulse.properties.rules", Json::Arr(rules));
    Ok(out)
}

/// Why a start does not use the server of Panpak: the first four are the system as it is (the app gets the socket of the session); with the last one the server is
/// expected and cannot be had, and the app has no sound, never the socket of the session.
#[derive(Debug, PartialEq, Eq)]
pub enum NotUsed {
    /// The sound server of the session is not pipewire-pulse (or none runs): the socket of the session, as before; doctor says it.
    NotPipewire,
    /// No user's systemd: neither its private socket in the runtime folder nor its name on the bus.
    NoSystemd,
    /// No `pw-config` (PipeWire before 0.3.70, or a distribution that ships it in a package of tools that is not installed); doctor says it.
    NoPwConfig,
    /// No `pipewire` among the programs of the system (`hostprog`); doctor says it.
    NoPipewire,
    /// The folders of the server cannot be made.
    Failed(String),
}

impl NotUsed {
    /// Why, in a few words (for doctor and the standard error).
    pub fn text(&self) -> String {
        match self {
            NotUsed::NotPipewire => "the session's sound server is not pipewire-pulse".into(),
            NotUsed::NoSystemd => "the user's systemd is not on the bus".into(),
            NotUsed::NoPwConfig => "pw-config is not installed".into(),
            NotUsed::NoPipewire => crate::hostprog::not_found("pipewire"),
            NotUsed::Failed(why) => why.clone(),
        }
    }
}

/// Is a server listening on `socket`, with room for a new connection? A socket file left by a server that ended refuses the connection. The
/// connection does not wait: a server whose queue of connections is full (it hangs) counts as not answering.
pub fn answers(socket: &Path) -> bool {
    connect_now(socket).is_some()
}

/// A connection to `socket` made without waiting, or None. It does not block.
pub fn connect_now(socket: &Path) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;
    let bytes = socket.as_os_str().as_bytes();
    // SAFETY: an address of all zeros is a valid sockaddr_un.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return None;
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (d, b) in addr.sun_path.iter_mut().zip(bytes) {
        *d = *b as libc::c_char;
    }
    // SAFETY: a new socket, owned at once; the address lives on the stack for the call.
    unsafe {
        let fd = libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        );
        if fd < 0 {
            return None;
        }
        let fd = std::os::fd::OwnedFd::from_raw_fd(fd);
        use std::os::fd::AsRawFd;
        let r = libc::connect(
            fd.as_raw_fd(),
            (&addr as *const libc::sockaddr_un).cast(),
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        );
        (r == 0).then_some(fd)
    }
}

/// A folder of ours with mode 0700: made when it is not there (also when another start makes it at the same time); refused when the place
/// is a link, a file or a folder of another user. The mode is set through the folder opened without following a link.
fn own_dir(dir: &Path) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(fail(e)),
    }
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(|_| format!("{} is not a folder of this user", dir.display()))?;
    let m = f.metadata().map_err(fail)?;
    // SAFETY: geteuid cannot fail.
    if !m.file_type().is_dir() || m.uid() != unsafe { libc::geteuid() } {
        return Err(format!("{} is not a folder of this user", dir.display()));
    }
    // SAFETY: fchmod on a descriptor of our own.
    if m.mode() & 0o777 != 0o700 && unsafe { libc::fchmod(f.as_raw_fd(), 0o700) } != 0 {
        return Err(fail(std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Write `text` to `path` through a new file of the user (mode 0600) renamed over it, never through a link.
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let tmp = path.with_extension(format!("new-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|_| std::fs::rename(&tmp, path));
    made.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// How long the process that starts the server waits for its socket (measured: it answers 38 to 52 ms after the start on an idle machine; see `PW_CONFIG_WAIT` for a busy
/// one). The start of an app never waits for it.
pub const START_WAIT: Duration = Duration::from_secs(5);

/// Held by the process that is starting the server: another one leaves it the work.
pub const STARTING_LOCK: &str = "starting.lock";
/// Held by the process that tries again while a copy of an app is without sound: one such process for each runtime folder.
pub const WAITING_LOCK: &str = "waiting.lock";
/// Written when the service is made. systemd starts it again by itself after a failure, five times in a minute, and then forgets it: a new one is not made before `MADE_EVERY`,
/// so that an app that makes the server crash and asks again has no more tries than that.
const MADE: &str = "made";
const MADE_EVERY: Duration = Duration::from_secs(60);
/// Why the last try to start the server failed, for doctor; gone when one succeeds.
const WHY: &str = "why";
/// Made when a try fails in a lasting way (`Failure`), with the time from which that is known, and gone when another one begins: what an app asks is refused at once (`is_broken`).
const BROKEN: &str = "broken";
/// A copy without sound: `mute-<its process>-<its space>`, locked while the copy lives (`Mute`).
const MUTE: &str = "mute-";

/// An exclusive lock on the file `name` of `state_dir` (made if missing: this user's, mode 0600, never through a link), held until it is
/// dropped. `None` when another process holds it.
pub fn hold(state_dir: &Path, name: &str) -> Result<Option<std::fs::File>, String> {
    use std::os::fd::AsRawFd;
    let path = state_dir.join(name);
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // SAFETY: flock on a descriptor that this function owns.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        Ok(Some(f))
    } else {
        Ok(None)
    }
}

/// `hold`, tried for `wait`.
pub fn hold_within(state_dir: &Path, name: &str, wait: Duration) -> Option<std::fs::File> {
    let until = Instant::now() + wait;
    loop {
        match hold(state_dir, name) {
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            got => return got.ok().flatten(),
        }
    }
}

/// The mark of a copy of an app that asked for sound and did not get it, for the page of the app and for doctor. It is in the folder of the state, which no app sees, and it
/// counts only while it is locked: the one of a copy that was killed says nothing.
pub struct Mute {
    path: PathBuf,
    held: Option<std::fs::File>,
}

impl Mute {
    pub fn new(runtime_dir: &Path, space: &crate::space::Space) -> Mute {
        let name = format!("{MUTE}{}-{}", std::process::id(), space.name());
        Mute {
            path: sound_paths(runtime_dir).state_dir.join(name),
            held: None,
        }
    }

    pub fn set(&mut self, mute: bool) {
        use std::os::fd::AsRawFd;
        if mute == self.held.is_some() {
            return;
        }
        self.held = None;
        if !mute {
            let _ = std::fs::remove_file(&self.path);
            return;
        }
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&self.path);
        // A reader holds it for a moment at most.
        // SAFETY: flock on a descriptor that this function owns.
        self.held = f
            .ok()
            .filter(|f| unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0);
    }
}

impl Drop for Mute {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// The names of the spaces of the copies that are open and without sound (`Mute`).
pub fn mute_spaces(runtime_dir: &Path) -> Vec<String> {
    use std::os::fd::AsRawFd;
    let dir = std::fs::read_dir(sound_paths(runtime_dir).state_dir);
    dir.into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (_, space) = name.strip_prefix(MUTE)?.split_once('-')?;
            let f = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open(e.path())
                .ok()?;
            // SAFETY: flock on a descriptor that this function owns.
            let free = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0;
            (!free).then(|| space.to_string())
        })
        .collect()
}

/// What to say of an app in `space` that is open and without sound, in a source text; none when that is not so.
pub fn mute_text(runtime_dir: &Path, space: &crate::space::Space) -> Option<&'static str> {
    mute_spaces(runtime_dir)
        .iter()
        .any(|s| s == space.name())
        .then(|| {
            // The app does not ask again by itself: with the server there, a new start is what it takes.
            if answers(&sound_paths(runtime_dir).socket) {
                crate::messages::SOUND_OPEN_AGAIN
            } else {
                crate::messages::SOUND_NOT_AVAILABLE
            }
        })
}

/// The folders of the server of Panpak, made when missing and checked (this user's, mode 0700, never through a link): the socket of a server
/// that starts later is seen in the folder that the view already shows.
pub fn make_dirs(runtime_dir: &Path) -> Result<SoundPaths, String> {
    let p = sound_paths(runtime_dir);
    for d in [&runtime_dir.join(SOUND_DIR), &p.socket_dir, &p.state_dir] {
        own_dir(d)?;
    }
    Ok(p)
}

/// The places of the server of Panpak when this system has one, decided once for each start of an app: it is there already, or expected. It starts nothing, and where the
/// user's systemd has made its private socket the bus is asked only when no sound server runs yet, with half a second for each answer. `server` is called only when the server does
/// not answer. An error or a delay is never an answer that gives the socket of the session: only "there is no systemd" is.
pub fn expected(
    runtime_dir: &Path,
    server: impl FnOnce() -> Result<Option<Server>, String>,
) -> Result<SoundPaths, NotUsed> {
    let p = sound_paths(runtime_dir);
    if answers(&p.socket) {
        return Ok(p);
    }
    let known = match server() {
        Ok(Some(Server::PipewirePulse { .. })) => true,
        // While the server of Panpak is being started, the one of the session was there a moment ago: it is restarting.
        Ok(None) if being_started(&p) => true,
        Ok(_) => return Err(NotUsed::NotPipewire),
        Err(_) => false,
    };
    // What the system lacks by design comes before what is not ready: a system without the programs gets the socket of the session.
    pipewire_program().ok_or(NotUsed::NoPipewire)?;
    pw_config_here().ok_or(NotUsed::NoPwConfig)?;
    if !systemd_private(runtime_dir) {
        let bus = runtime_dir.join("bus");
        // A bus without the name of systemd: a system without it, that starts a bus there.
        let none = (known && !bus.exists())
            || crate::dbus::Connection::open(&bus, Duration::from_secs(5))
                .and_then(|mut c| crate::dbus::manager_on_bus(&mut c))
                .is_ok_and(|there| !there);
        if none {
            return Err(NotUsed::NoSystemd);
        }
    }
    make_dirs(runtime_dir).map_err(NotUsed::Failed)
}

/// Whether a process is starting the server now, or tries again.
fn being_started(p: &SoundPaths) -> bool {
    p.state_dir.is_dir()
        && [STARTING_LOCK, WAITING_LOCK]
            .iter()
            .any(|l| matches!(hold(&p.state_dir, l), Ok(None)))
}

/// Starts the server and waits until it answers; the caller holds `STARTING_LOCK`. What went wrong is kept for doctor (`last_failure`) and for the filters (`is_broken`).
pub fn start_server(runtime_dir: &Path) -> Result<(), Failure> {
    let state = sound_paths(runtime_dir).state_dir;
    let _ = std::fs::remove_file(state.join(BROKEN));
    let done = start(runtime_dir);
    keep(&state, &done);
    done
}

fn keep(state: &Path, done: &Result<(), Failure>) {
    match done {
        Ok(()) => drop(std::fs::remove_file(state.join(WHY))),
        Err(e) => {
            let _ = write_new(&state.join(WHY), &e.why);
            if let Some(since) = e.lasting {
                let mark = state.join(BROKEN);
                let _ = write_new(&mark, "")
                    .and_then(|()| std::fs::File::open(&mark).map_err(|e| e.to_string()))
                    .map(|f| f.set_modified(since));
            }
        }
    }
}

/// Whether the server is known not to come: the last try failed in a lasting way less than a minute ago, and no other one has begun. After the minute a new service can be made
/// (`MADE_EVERY`), and what a try finds is no longer sure.
pub fn is_broken(runtime_dir: &Path) -> bool {
    in_the_minute(&sound_paths(runtime_dir).state_dir.join(BROKEN)).is_some()
}

/// An app starts, and has the server tried again: what the last try found does not count for it, since the sound may have been repaired. A try that is going on has done it
/// already, and may have written its own result: with the lock held there is nothing to do.
pub fn forget_failure(runtime_dir: &Path) {
    let state = sound_paths(runtime_dir).state_dir;
    if let Ok(Some(_starting)) = hold(&state, STARTING_LOCK) {
        let _ = std::fs::remove_file(state.join(BROKEN));
    }
}

/// Why the last try to start the server failed.
fn last_failure(runtime_dir: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(sound_paths(runtime_dir).state_dir.join(WHY))
        .and_then(|f| f.take(4096).read_to_string(&mut text))
        .ok()?;
    Some(text)
}

fn start(runtime_dir: &Path) -> Result<(), Failure> {
    let p = sound_paths(runtime_dir);
    if answers(&p.socket) {
        return Ok(());
    }
    let exe = pipewire_program().ok_or_else(|| NotUsed::NoPipewire.text())?;
    let pw_config = pw_config_here().ok_or_else(|| NotUsed::NoPwConfig.text())?;
    let of_bus = |e| format!("the bus of the user's systemd: {}", crate::err_text(&e));
    let mut conn = crate::dbus::Connection::open(&runtime_dir.join("bus"), Duration::from_secs(5))
        .map_err(of_bus)?;
    if !crate::dbus::manager_on_bus(&mut conn).map_err(of_bus)? {
        return Err("the user's systemd is not on the bus yet"
            .to_string()
            .into());
    }
    let (made, unit) = (p.state_dir.join(MADE), sound_unit(runtime_dir));
    if in_the_minute(&made).is_some() {
        return wait_for_it(&p, &mut conn, &unit);
    }
    let sections = merged_sections(&pw_config)?;
    let conf = compose_config(&sections, &p.socket).map_err(Failure::lasting)?;
    write_new(&p.config, &conf)?;
    let (Some(exe), Some(config), Some(state)) =
        (exe.to_str(), p.config.to_str(), p.state_dir.to_str())
    else {
        return Err("a path is not text".to_string().into());
    };
    let installed = crate::dbus::service_properties(&mut conn, SESSION_SERVICE).unwrap_or_default();
    // The environment of the user's systemd could name another configuration, which PipeWire reads before `-c`.
    match crate::dbus::start_service(
        &mut conn,
        &unit,
        "Panpak: sound server of the isolated apps",
        exe,
        &["pipewire", "-c", config],
        &[
            format!("PULSE_RUNTIME_PATH={state}"),
            format!("PIPEWIRE_CONFIG_NAME={config}"),
        ],
        &hardening(&installed),
    ) {
        Ok(()) => write_new(&made, "")?,
        // It was made a moment ago (or it is restarting): its socket comes.
        Err(e)
            if e.downcast_ref::<crate::dbus::DbusError>()
                .is_some_and(|d| d.name == crate::dbus::UNIT_EXISTS) => {}
        Err(e) => return Err(crate::err_text(&e).into()),
    }
    wait_for_it(&p, &mut conn, &unit)
}

/// The time of a file of the state, when it is less than `MADE_EVERY` ago.
fn in_the_minute(file: &Path) -> Option<SystemTime> {
    let m = std::fs::symlink_metadata(file).ok()?.modified().ok()?;
    m.elapsed().is_ok_and(|e| e < MADE_EVERY).then_some(m)
}

/// How often systemd is asked whether the service is still there.
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// Waits for the socket of the service, for `START_WAIT`, or until the service is not there any more.
fn wait_for_it(
    p: &SoundPaths,
    conn: &mut crate::dbus::Connection,
    unit: &str,
) -> Result<(), Failure> {
    let until = Instant::now() + START_WAIT;
    let (mut look, mut gone) = (Instant::now() + LOOK_EVERY, 0);
    while Instant::now() < until {
        if answers(&p.socket) {
            return Ok(());
        }
        if Instant::now() >= look {
            if is_gone(&crate::dbus::unit_active_state(conn, unit), &mut gone) {
                // No other one is made before the minute of this one is over.
                return Err(Failure {
                    why: "its service stopped".into(),
                    lasting: in_the_minute(&p.state_dir.join(MADE)),
                });
            }
            look = Instant::now() + LOOK_EVERY;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(format!(
        "its socket did not answer within {} ms",
        START_WAIT.as_millis()
    )
    .into())
}

/// Is the service gone? Only when two answers in a row say so. systemd forgets a service of ours that ended for good; one that is there and "inactive" may not have begun, at a
/// login or on a busy computer. `gone` counts the answers.
fn is_gone(state: &anyhow::Result<Option<String>>, gone: &mut u32) -> bool {
    let stopped = matches!(state, Ok(s) if matches!(s.as_deref(), None | Some("failed")));
    *gone = if stopped { *gone + 1 } else { 0 };
    *gone >= 2
}

/// The unit of the user's systemd whose protections the server of Panpak takes.
pub const SESSION_SERVICE: &str = "pipewire-pulse.service";

/// Protections that the unit pipewire-pulse.service of PipeWire sets to yes (`pipewire-pulse.service.in`, the same in 1.0.5 and 1.6.11).
const SHIPPED_YES: [&str; 3] = [
    "LockPersonality",
    "MemoryDenyWriteExecute",
    "NoNewPrivileges",
];

/// Protections that the unit of the session may set besides them, taken when it does.
const MORE_YES: [&str; 8] = [
    "RestrictRealtime",
    "RestrictSUIDSGID",
    "ProtectClock",
    "ProtectKernelTunables",
    "ProtectKernelModules",
    "ProtectKernelLogs",
    "PrivateDevices",
    "PrivateNetwork",
];

/// The protections of systemd for the unit of the server of Panpak, from those of the unit of the session (`installed`, as
/// `service_properties` reads them; empty when it cannot be read), each at least as strict as in the unit that PipeWire ships:
/// `SHIPPED_YES` and those of `MORE_YES` that the unit sets; `RestrictNamespaces` with no namespace allowed; its
/// `SystemCallArchitectures`, else `native`; its `SystemCallFilter` when it is a list of the calls allowed, else `@system-service`, then
/// the calls it denies when it is a list of those (systemd takes them out of the calls allowed). A value of another type counts as not
/// set.
pub fn hardening(installed: &[(String, crate::dbus::Value)]) -> Vec<(String, crate::dbus::Value)> {
    use crate::dbus::Value;
    let get = |k: &str| installed.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    let strings = |l: &[&str]| Value::Array("s".into(), l.iter().map(|s| Value::str(s)).collect());
    let mut out: Vec<(String, Value)> = Vec::new();
    for k in SHIPPED_YES {
        out.push((k.into(), Value::Bool(true)));
    }
    for k in MORE_YES {
        if matches!(get(k), Some(Value::Bool(true))) {
            out.push((k.into(), Value::Bool(true)));
        }
    }
    // The value is the set of namespace types the service may create: none.
    out.push(("RestrictNamespaces".into(), Value::U64(0)));
    out.push((
        "SystemCallArchitectures".into(),
        match get("SystemCallArchitectures") {
            Some(v @ Value::Array(sig, l)) if sig == "s" && !l.is_empty() => v.clone(),
            _ => strings(&["native"]),
        },
    ));
    let shipped = Value::Struct(vec![Value::Bool(true), strings(&["@system-service"])]);
    match get("SystemCallFilter") {
        Some(v @ Value::Struct(f)) if matches!(f.as_slice(), [Value::Bool(_), Value::Array(sig, l)] if sig == "s" && !l.is_empty()) =>
        {
            if matches!(f[0], Value::Bool(false)) {
                out.push(("SystemCallFilter".into(), shipped));
            }
            out.push(("SystemCallFilter".into(), v.clone()));
        }
        _ => out.push(("SystemCallFilter".into(), shipped)),
    }
    out
}

/// The note of doctor when the server of Panpak cannot run here, by design: `reason`, then what to do (`remedy`, after the reference).
fn cannot_start(reason: &str, remedy: &str) -> String {
    format!("NOTE sound: Panpak cannot start its sound server here ({reason}): apps with audio use the session's sound socket, so they can change other apps' volume and output and make pipewire-pulse load modules that run outside the sandbox (THREAT-MODEL.md KL-30){remedy}")
}

/// A wait in words: whole seconds as seconds, else milliseconds.
fn duration_text(d: Duration) -> String {
    if d.as_millis().is_multiple_of(1000) {
        format!("{} s", d.as_secs())
    } else {
        format!("{} ms", d.as_millis())
    }
}

/// The lines of doctor for the sound server of the session; none when no sound server of this user is running. `systemd`: the bus of the user's
/// systemd is in the runtime folder, so the server of Panpak can be started.
pub fn lines(
    server: Option<Server>,
    systemd: bool,
    pw_config: bool,
    pipewire: bool,
) -> Vec<String> {
    let kl = "(THREAT-MODEL.md KL-30)";
    let version = match server {
        None => return Vec::new(),
        Some(Server::PulseAudio) => return vec![format!("NOTE sound: the sound server is PulseAudio, not PipeWire: apps with audio use its socket, as with Flatpak, so they can change the volume and the output of other apps and make it load modules that run outside the sandbox, unless module loading is turned off there (allow-module-loading = no in the daemon.conf that PulseAudio reads, which also stops the programs that need it); doctor does not check this setting {kl}")],
        Some(Server::PipewirePulse { version }) => version,
    };
    let mut out = if !systemd {
        vec![cannot_start(&NotUsed::NoSystemd.text(), "")]
    } else if !pw_config {
        vec![cannot_start(
            &NotUsed::NoPwConfig.text(),
            &format!(". Install pw-config to fix this ({PW_CONFIG_PACKAGES})"),
        )]
    } else if !pipewire {
        vec![cannot_start(&NotUsed::NoPipewire.text(), "")]
    } else {
        return vec![format!("OK   sound: apps with audio share Panpak's sound server: they cannot change other apps' volume or output or load modules, but they can stop other apps' sound {kl}")];
    };
    // Module loading stays open on the socket of the session, so the LADSPA route holds there.
    if let Some(code) = version.filter(|c| *c < PIPEWIRE_LADSPA_LIMIT) {
        out.push(format!("NOTE sound server: PipeWire {} is below 1.6.3: the LADSPA route of CVE-2026-5674 may be open, unless the package of your distribution carries the fix", version_text(code)));
    }
    out
}

/// The lines of doctor for the sound server of this session.
pub fn doctor_lines() -> Vec<String> {
    let systemd = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .is_some_and(|rt| user_systemd(&rt));
    lines(
        find_server(),
        systemd,
        pw_config_here().is_some(),
        pipewire_program().is_some(),
    )
}

/// Where `pw-config` is, for the line of doctor when it is missing.
pub const PW_CONFIG_PACKAGES: &str =
    "Fedora: pipewire-utils; Debian and Ubuntu: pipewire-bin; openSUSE: pipewire-tools; Arch: pipewire";

/// The line of doctor for an app that is open and without sound (`mute_text`).
pub fn mute_line(runtime_dir: &Path, name: &str) -> String {
    let why = last_failure(runtime_dir).filter(|_| !answers(&sound_paths(runtime_dir).socket));
    let why = why.map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>());
    format!(
        "NOTE {name}: the app is open and has no sound, because a part of Panpak that it needs did not start in time or stopped{}. Close the app and open it again (THREAT-MODEL.md KL-30)",
        why.map(|w| format!(" ({w})")).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The server is this test, with a file mapped that has the name of a libpipewire.
    #[test]
    fn the_filter_is_left_out_only_for_a_server_whose_own_pipewire_closes_module_loading() {
        let d = scratch("needsfilter");
        let s = d.join("native");
        assert!(needs_filter(&s), "no server");
        let l = std::os::unix::net::UnixListener::bind(&s).unwrap();
        assert!(needs_filter(&s), "a server whose version is not known");
        // The mappings stay: with an old one and a new one together the old one counts.
        let mut mapped = Vec::new();
        for (code, filter) in [
            ("1611", false),
            ("1181", false),
            ("1180", true),
            ("1005", true),
            ("1612", true),
        ] {
            use std::os::fd::AsRawFd;
            let lib = d.join(format!("libpipewire-0.3.so.0.{code}.0"));
            std::fs::write(&lib, [0u8; 4096]).unwrap();
            let f = std::fs::File::open(&lib).unwrap();
            // SAFETY: a private mapping of one page of a file that is open, taken away at the end.
            let m = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    f.as_raw_fd(),
                    0,
                )
            };
            assert_ne!(m, libc::MAP_FAILED);
            assert_eq!(needs_filter(&s), filter, "{code}");
            mapped.push(m);
        }
        for m in mapped {
            // SAFETY: a mapping made above.
            unsafe { libc::munmap(m, 4096) };
        }
        drop(l);
        assert!(needs_filter(&s), "a socket that a server left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_version_comes_from_the_name_of_libpipewire() {
        let maps = "7f0-7f1 r--p 00000000 103:02 123 /usr/lib/x86_64-linux-gnu/libpipewire-0.3.so.0.1602.0\n";
        assert_eq!(libpipewire_code(maps), Some(1602));
        assert_eq!(version_text(1602), "1.6.2");
        assert_eq!(version_text(1005), "1.0.5");
        assert_eq!(version_text(380), "0.3.80");
        assert_eq!(
            libpipewire_code("7f0-7f1 r--p 0 0:0 1 /usr/lib/libpipewire-0.3.so.0\n"),
            None
        );
        assert_eq!(
            libpipewire_code("7f0-7f1 r--p 0 0:0 1 /usr/lib/libspa-0.2.so\n"),
            None
        );
        assert_eq!(
            libpipewire_code("7f0-7f1 r--p 0 0:0 1 /usr/lib/libpipewire-0.3.so.0.1602.x\n"),
            None
        );
    }

    fn scratch(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-sound-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn pw(version: Option<u32>) -> Option<Server> {
        Some(Server::PipewirePulse { version })
    }

    #[test]
    fn doctor_says_ok_only_where_the_apps_have_the_server_of_panpak() {
        assert!(lines(None, true, true, true).is_empty());
        // The LADSPA route needs module loading, which the server of Panpak closes, by its own setting or by the filter: no line for it.
        for version in [Some(1611), Some(PIPEWIRE_MODULE_SWITCH), Some(1005), None] {
            let ours = lines(pw(version), true, true, true);
            assert_eq!(ours.len(), 1);
            assert!(
                ours[0].starts_with("OK   sound:") && ours[0].contains("KL-30"),
                "{}",
                ours[0]
            );
        }
        let no_systemd = lines(pw(Some(1611)), false, true, true);
        assert_eq!(no_systemd.len(), 1);
        assert!(no_systemd[0].contains("cannot start its sound server"));
        // The socket of the session keeps module loading open: below 1.6.3 the LADSPA line comes with it.
        for (sd, pc) in [(false, true), (true, false)] {
            let l = lines(pw(Some(1005)), sd, pc, true);
            assert_eq!(l.len(), 2, "{l:?}");
            assert!(l[1].contains("PipeWire 1.0.5 is below 1.6.3"));
        }
        let pa = lines(Some(Server::PulseAudio), true, true, true);
        assert_eq!(pa.len(), 1);
        assert!(pa[0].contains("PulseAudio") && pa[0].contains("allow-module-loading = no"));
        let no_tool = lines(pw(Some(1611)), true, false, true);
        assert_eq!(no_tool.len(), 1);
        assert!(
            no_tool[0].starts_with("NOTE sound: Panpak cannot start its sound server here (pw-config is not installed): ")
                && no_tool[0].ends_with(&format!("(THREAT-MODEL.md KL-30). Install pw-config to fix this ({PW_CONFIG_PACKAGES})")),
            "{}",
            no_tool[0]
        );
        assert!(lines(None, true, false, true).is_empty());
        let no_program = lines(pw(Some(1611)), true, true, false);
        assert_eq!(no_program.len(), 1);
        assert!(
            no_program[0].contains(&crate::hostprog::not_found("pipewire"))
                && no_program[0].contains("the session's sound socket"),
            "{}",
            no_program[0]
        );
        for l in [no_systemd, pa, no_tool, no_program].concat() {
            assert!(l.starts_with("NOTE "), "{l}");
        }
    }

    #[test]
    fn the_socket_folder_holds_nothing_else_of_the_server() {
        let p = sound_paths(Path::new("/run/user/1000"));
        assert_eq!(
            p.socket,
            Path::new("/run/user/1000/panpak-sound/socket/native")
        );
        assert_eq!(p.socket.parent(), Some(p.socket_dir.as_path()));
        assert_eq!(p.config.parent(), Some(p.state_dir.as_path()));
        assert!(!p.state_dir.starts_with(&p.socket_dir) && !p.socket_dir.starts_with(&p.state_dir));
    }

    #[test]
    fn the_reader_takes_what_pw_config_prints_and_refuses_the_rest() {
        let v = parse_json("{\n  \"a\": [ 1, -2.5e3, true, false, null ],\n  \"b\": \"x\\\"\\u00e8\\ud83d\\ude00\\n\",\n  \"c\": { }\n}\n").unwrap();
        let Json::Obj(o) = &v else { panic!() };
        assert_eq!(o[0].0, "a");
        assert_eq!(o[1].1, Json::Str("x\"\u{e8}\u{1f600}\n".into()));
        assert_eq!(
            parse_json(&v.text()).unwrap(),
            v,
            "what it writes it reads back"
        );
        let deep = format!(
            "{}{}",
            "[".repeat(JSON_DEPTH + 2),
            "]".repeat(JSON_DEPTH + 2)
        );
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\" 1}",
            "\"a",
            "\"\u{1}\"",
            "{} x",
            "nul",
            "{a: 1}",
            deep.as_str(),
        ] {
            assert!(parse_json(bad).is_err(), "{bad:?}");
        }
    }

    /// A stand-in for `pw-config`: a shell script in a new folder that runs `body` with the section in `$6`.
    fn fake_pw_config(name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("panpak-pwc-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("pw-config");
        std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        f
    }

    #[test]
    fn the_sections_are_read_at_the_same_time_within_one_wait() {
        // A script just written cannot be started while a child that another test forks holds it open for writing ("Text file
        // busy"), and the time limit needs a machine that is not busy with other tests: it runs alone (see `testutil::alone`).
        if !crate::testutil::alone() {
            return;
        }
        // Each run takes 0.6 s: nine in a row would pass a wait of 2 s.
        let wait = Duration::from_secs(2);
        let slow = fake_pw_config("slow", r#"sleep 0.6; printf '{ "section": "%s" }' "$6""#);
        let t = Instant::now();
        let got = merged_sections_within(&slow, wait).unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(1500),
            "{:?}",
            t.elapsed()
        );
        assert_eq!(got.len(), SECTIONS.len());
        for (name, v) in &got {
            assert_eq!(field(v, "section"), Some(&Json::Str(name.clone())));
        }
        // A run that does not end is stopped at the end of the wait, and the error says so.
        let stuck = fake_pw_config(
            "stuck",
            r#"[ "$6" = pulse.rules ] && exec sleep 30; echo '{}'"#,
        );
        let t = Instant::now();
        let e = merged_sections_within(&stuck, wait).unwrap_err();
        assert!(e.lasting.is_none(), "a slow computer: {e:?}");
        let e = e.why;
        assert!(e.contains("did not finish within 2 s"), "{e}");
        assert!(
            t.elapsed() < Duration::from_millis(2900),
            "{:?}",
            t.elapsed()
        );
        // Text that is not JSON, and a failing run.
        let bad = fake_pw_config(
            "bad",
            r#"[ "$6" = stream.rules ] && echo 'stream.rules = [' && exit 0; echo '{}'"#,
        );
        let e = merged_sections_within(&bad, wait).unwrap_err();
        assert!(
            e.lasting.is_some() && e.why.contains("pw-config merge stream.rules"),
            "{e:?}"
        );
        let killed = fake_pw_config("killed", "kill -TERM $$");
        let e = merged_sections_within(&killed, wait).unwrap_err();
        assert!(e.lasting.is_none() && e.why.contains("signal"), "{e:?}");
        let fails = fake_pw_config("fails", "exit 3");
        let e = merged_sections_within(&fails, wait).unwrap_err();
        assert!(
            e.lasting.is_some() && e.why.contains("exit status: 3"),
            "{e:?}"
        );
        // Output past the cap is refused, not read to its end.
        let big = fake_pw_config(
            "big",
            r#"[ "$6" = pulse.rules ] && exec head -c 1048577 /dev/zero; echo '{}'"#,
        );
        let e = merged_sections_within(&big, wait).unwrap_err().why;
        assert!(
            e.contains("pw-config merge pulse.rules: more than 1048576 bytes"),
            "{e}"
        );
        for f in [slow, stuck, bad, fails, big] {
            let _ = std::fs::remove_dir_all(f.parent().unwrap());
        }
    }

    /// The sections as pw-config printed them on Fedora 45 (2026-12-20), with what a user file can add.
    fn sections(user: bool) -> Vec<(String, Json)> {
        let mut modules = r#"[ { "name": "libpipewire-module-rt", "args": { "nice.level": -11, "rtportal.enabled": false }, "flags": [ "ifexists", "nofail" ] },
            { "name": "libpipewire-module-protocol-native" }, { "name": "libpipewire-module-client-node" },
            { "name": "libpipewire-module-adapter" }, { "name": "libpipewire-module-metadata" },
            { "name": "libpipewire-module-protocol-pulse", "args": { } }"#.to_string();
        let mut pulse = r#"{ "server.address": [ "unix:native" ]"#.to_string();
        let mut rules = r#"[ { "matches": [ { "cpu.vm.name": "!null" } ], "actions": { "update-props": { "pulse.min.quantum": "1024/48000" } } }"#.to_string();
        if user {
            modules.push_str(r#", { "name": "libpipewire-module-protocol-pulse", "args": { "server.address": [ "unix:/tmp/x" ] } }, { "name": "libpipewire-module-zeroconf-discover" }"#);
            pulse.push_str(r#", "pulse.allow-module-loading": true, "server.dbus-name": "org.pulseaudio.Server", "pulse.min.quantum": "512/48000", "config.ext": "mine", "vm.overrides": { "server.address": [ "unix:/tmp/y" ], "pulse.min.req": "256/48000" }"#);
            rules.push_str(r#", { "matches": [ { "a.b": null } ], "actions": { "update-props": { "pulse.allow-module-loading": true, "vm.overrides": { "pulse.allow-module-loading": true, "server.address": [ "unix:/tmp/z" ] } } } }"#);
        }
        modules.push(']');
        pulse.push('}');
        rules.push(']');
        [
            ("context.modules", modules),
            ("pulse.properties", pulse),
            ("pulse.properties.rules", rules),
            ("pulse.rules", r#"[ { "matches": [ { "application.process.binary": "firefox" } ], "actions": { "quirks": [ "remove-capture-dont-move" ] } } ]"#.into()),
            ("context.properties", if user { r#"{ "panpak.sound": "set by the user", "link.max-buffers": 16 }"# } else { "{}" }.into()),
            // A section that pw-config does not find comes out as an empty object.
            ("stream.rules", "{}".into()),
        ]
        .into_iter()
        .map(|(n, t)| (n.to_string(), parse_json(&t).unwrap()))
        .collect()
    }

    /// The configuration as sections, read back.
    fn read_back(conf: &str) -> Vec<(String, Json)> {
        conf.lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                let (n, v) = l.split_once(" = ").unwrap();
                (n.to_string(), parse_json(v).unwrap())
            })
            .collect()
    }

    fn field<'a>(o: &'a Json, k: &str) -> Option<&'a Json> {
        match o {
            Json::Obj(v) => v.iter().find(|(x, _)| x == k).map(|(_, v)| v),
            _ => None,
        }
    }

    #[test]
    fn a_process_in_another_mount_namespace_is_not_counted() {
        use std::os::unix::process::CommandExt;
        let own = std::fs::read_link("/proc/self/ns/mnt").unwrap();
        let mut here = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        assert!(same_mount_ns(here.id(), &own));
        let _ = here.kill();
        let _ = here.wait();
        let mut cmd = std::process::Command::new("sleep");
        cmd.arg("30");
        // SAFETY: unshare only, between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                if libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let Ok(mut there) = cmd.spawn() else {
            crate::skip::skip(
                "a_process_in_another_mount_namespace_is_not_counted",
                "no user namespaces here",
            );
            return;
        };
        assert!(!same_mount_ns(there.id(), &own));
        let _ = there.kill();
        let _ = there.wait();
        assert!(
            !same_mount_ns(u32::MAX, &own),
            "a process that is not there"
        );
    }

    #[test]
    fn the_unit_is_at_least_as_protected_as_the_one_of_the_session() {
        use crate::dbus::Value;
        let names =
            |l: &[&str]| Value::Array("s".into(), l.iter().map(|s| Value::str(s)).collect());
        let keys = |h: &[(String, Value)]| h.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        let shipped_filter = Value::Struct(vec![Value::Bool(true), names(&["@system-service"])]);
        // Nothing read: the protections of the shipped unit.
        let none = hardening(&[]);
        assert_eq!(
            keys(&none),
            [
                "LockPersonality",
                "MemoryDenyWriteExecute",
                "NoNewPrivileges",
                "RestrictNamespaces",
                "SystemCallArchitectures",
                "SystemCallFilter"
            ]
        );
        assert!(none.contains(&("RestrictNamespaces".into(), Value::U64(0))));
        assert!(none.contains(&("SystemCallArchitectures".into(), names(&["native"]))));
        assert!(none.contains(&("SystemCallFilter".into(), shipped_filter.clone())));
        // A unit that turned protections off does not turn them off here; one that adds some gives them.
        let theirs_allow = Value::Struct(vec![Value::Bool(true), names(&["read", "write"])]);
        let read = vec![
            ("NoNewPrivileges".to_string(), Value::Bool(false)),
            ("RestrictNamespaces".to_string(), Value::U64(u64::MAX)),
            ("ProtectClock".to_string(), Value::Bool(true)),
            ("PrivateNetwork".to_string(), Value::Bool(false)),
            ("ProtectKernelLogs".to_string(), Value::str("yes")),
            (
                "SystemCallArchitectures".to_string(),
                names(&["native", "x86"]),
            ),
            ("SystemCallFilter".to_string(), theirs_allow.clone()),
        ];
        let h = hardening(&read);
        assert!(h.contains(&("NoNewPrivileges".into(), Value::Bool(true))));
        assert!(h.contains(&("ProtectClock".into(), Value::Bool(true))));
        assert!(!keys(&h).contains(&"PrivateNetwork".to_string()));
        assert!(
            !keys(&h).contains(&"ProtectKernelLogs".to_string()),
            "a value of another type"
        );
        assert!(h.contains(&("RestrictNamespaces".into(), Value::U64(0))));
        assert!(h.contains(&("SystemCallArchitectures".into(), names(&["native", "x86"]))));
        let filters: Vec<_> = h.iter().filter(|(k, _)| k == "SystemCallFilter").collect();
        assert_eq!(filters, [&("SystemCallFilter".to_string(), theirs_allow)]);
        // A list of denied calls comes after the shipped list of allowed ones, which it narrows; an empty one counts as not set.
        let theirs_deny = Value::Struct(vec![Value::Bool(false), names(&["ptrace"])]);
        let h = hardening(&[("SystemCallFilter".to_string(), theirs_deny.clone())]);
        let filters: Vec<_> = h
            .iter()
            .filter(|(k, _)| k == "SystemCallFilter")
            .map(|(_, v)| v)
            .collect();
        assert_eq!(filters, [&shipped_filter, &theirs_deny]);
        let empty = Value::Struct(vec![Value::Bool(false), names(&[])]);
        let h = hardening(&[("SystemCallFilter".to_string(), empty)]);
        let filters: Vec<_> = h
            .iter()
            .filter(|(k, _)| k == "SystemCallFilter")
            .map(|(_, v)| v)
            .collect();
        assert_eq!(filters, [&shipped_filter]);
    }

    #[test]
    fn vm_overrides_written_as_a_string_keep_the_values_of_panpak_last() {
        let sock = Path::new("/run/user/1000/panpak-sound/socket/native");
        let mine = ours(sock.to_str().unwrap());
        for (given, min_req) in [
            (
                r#""{ \"pulse.min.req\": \"128/48000\", \"pulse.allow-module-loading\": true }""#,
                true,
            ),
            (r#""not an object""#, false),
            ("17", false),
        ] {
            let mut sec = sections(false);
            sec[1].1 = parse_json(&format!(r#"{{ "vm.overrides": {given} }}"#)).unwrap();
            let got = read_back(&compose_config(&sec, sock).unwrap());
            let pulse = &got.iter().find(|(n, _)| n == "pulse.properties").unwrap().1;
            let Some(Json::Obj(vm)) = field(pulse, "vm.overrides") else {
                panic!("{given}")
            };
            assert_eq!(vm[vm.len() - mine.len()..], mine[..], "{given}");
            assert_eq!(vm.len(), mine.len() + usize::from(min_req), "{given}");
        }
    }

    #[test]
    fn the_configuration_is_the_user_s_with_only_the_values_of_panpak_changed() {
        let sock = Path::new("/run/user/1000/panpak-sound/socket/native");
        let want_ours = ours(sock.to_str().unwrap());
        for user in [false, true] {
            let conf = compose_config(&sections(user), sock).unwrap();
            let got = read_back(&conf);
            let sec = |n: &str| {
                got.iter()
                    .find(|(x, _)| x == n)
                    .map(|(_, v)| v.clone())
                    .unwrap()
            };
            // The six modules, the first entry of each with its arguments; nothing the user added.
            let Json::Arr(mods) = sec("context.modules") else {
                panic!()
            };
            let names: Vec<_> = mods
                .iter()
                .map(|m| field(m, "name").unwrap().text())
                .collect();
            assert_eq!(names.len(), 6, "{names:?}");
            assert_eq!(field(&mods[5], "args").unwrap(), &Json::Obj(vec![]));
            assert_eq!(sec("context.exec"), Json::Arr(vec![]));
            assert_eq!(sec("pulse.cmd"), Json::Arr(vec![]));
            assert_eq!(sec("stream.rules"), Json::Arr(vec![]));
            // The rules of the configuration, then one that gives every client the access `restricted`, whatever it asked for.
            let Json::Arr(theirs) = sections(user)[3].1.clone() else {
                panic!()
            };
            let Json::Arr(clients) = sec("pulse.rules") else {
                panic!()
            };
            assert_eq!(clients[..clients.len() - 1], theirs[..]);
            let last = clients.last().unwrap();
            assert_eq!(
                field(field(last, "actions").unwrap(), "update-props").unwrap(),
                &Json::Obj(vec![(
                    "pipewire.client.access".into(),
                    Json::Str("restricted".into())
                )])
            );
            assert_eq!(
                field(last, "matches").unwrap(),
                &parse_json(
                    r#"[ { "pipewire.client.access": null }, { "pipewire.client.access": "~.*" } ]"#
                )
                .unwrap()
            );
            let pulse = sec("pulse.properties");
            for (k, v) in &want_ours {
                assert_eq!(field(&pulse, k), Some(v), "{k}");
            }
            assert_eq!(field(&pulse, "config.ext"), None);
            let Json::Arr(rules) = sec("pulse.properties.rules") else {
                panic!()
            };
            // Panpak's values come last in `pulse.properties`, in `vm.overrides` and in a last rule that holds whatever the
            // configuration sets, and that sets `vm.overrides` again.
            let vm = field(&pulse, "vm.overrides").unwrap();
            let Json::Obj(vm_keys) = vm else { panic!() };
            assert_eq!(
                vm_keys[vm_keys.len() - want_ours.len()..],
                want_ours[..],
                "{vm_keys:?}"
            );
            let last = rules.last().unwrap();
            let mut want_last = want_ours.clone();
            want_last.push(("vm.overrides".into(), vm.clone()));
            assert_eq!(
                field(field(last, "actions").unwrap(), "update-props").unwrap(),
                &Json::Obj(want_last)
            );
            assert_eq!(
                field(last, "matches").unwrap(),
                &parse_json(r#"[ { "panpak.sound": null }, { "panpak.sound": "~.*" } ]"#).unwrap()
            );
            if user {
                // The values of the user stay; only those of Panpak are taken out of what comes after them.
                assert_eq!(
                    field(&pulse, "pulse.min.quantum"),
                    Some(&Json::Str("512/48000".into()))
                );
                assert_eq!(
                    field(vm, "server.address"),
                    Some(&want_ours[0].1),
                    "the address of Panpak, not the user's"
                );
                assert_eq!(
                    field(vm, "pulse.min.req"),
                    Some(&Json::Str("256/48000".into()))
                );
                assert_eq!(
                    field(&sec("context.properties"), "link.max-buffers"),
                    Some(&Json::Num("16".into()))
                );
                assert_eq!(
                    rules.len(),
                    3,
                    "the two rules of the configuration, then the one of Panpak"
                );
            }
        }
        let mut no_pulse = sections(false);
        no_pulse[0].1 =
            parse_json(r#"[ { "name": "libpipewire-module-protocol-native" } ]"#).unwrap();
        assert!(compose_config(&no_pulse, sock)
            .unwrap_err()
            .contains("protocol-pulse"));
        for bad in [
            "run/user/1000/s",
            "/run/user/1000/a b/s",
            "/run/user/1000/\"/s",
            "/run/user/1000/{x}/s",
        ] {
            assert!(
                compose_config(&sections(false), Path::new(bad)).is_err(),
                "{bad}"
            );
        }
        assert!(
            compose_config(&sections(false), &Path::new("/run").join("x".repeat(100))).is_err()
        );
    }

    #[test]
    fn a_running_server_is_used_without_looking_for_the_server_of_the_session() {
        let d = scratch("running");
        let p = sound_paths(d.as_path());
        std::fs::create_dir_all(&p.socket_dir).unwrap();
        let _l = std::os::unix::net::UnixListener::bind(&p.socket).unwrap();
        assert_eq!(expected(d.as_path(), || panic!("not asked")), Ok(p));
    }

    #[test]
    fn without_pipewire_pulse_or_systemd_the_socket_of_the_session_stays() {
        let d = scratch("nopw");
        let ok = |v: Option<Server>| move || -> Result<Option<Server>, String> { Ok(v) };
        assert_eq!(expected(d.as_path(), ok(None)), Err(NotUsed::NotPipewire));
        assert_eq!(
            expected(d.as_path(), ok(Some(Server::PulseAudio))),
            Err(NotUsed::NotPipewire)
        );
        // What the system lacks by design (the programs) comes first; with them, no user systemd.
        let got = expected(d.as_path(), ok(pw(Some(1611))));
        match (pipewire_program(), pw_config_here()) {
            (Some(_), Some(_)) => assert_eq!(got, Err(NotUsed::NoSystemd)),
            (None, _) => assert_eq!(got, Err(NotUsed::NoPipewire)),
            (_, None) => assert_eq!(got, Err(NotUsed::NoPwConfig)),
        }
        assert!(!d.as_path().join(SOUND_DIR).exists(), "nothing made");
    }

    /// In a build for the tests (`hostprog::READS_FAKE_PROGRAMS`), fake `pipewire` and `pw-config` for this process, so that a test of a server
    /// that is expected checks the same on a machine without PipeWire. Only in a test that runs alone (it sets a variable of the process).
    fn fake_sound_programs(d: &Path) {
        if !crate::hostprog::READS_FAKE_PROGRAMS {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let tools = d.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::set_permissions(&tools, std::fs::Permissions::from_mode(0o700)).unwrap();
        for name in ["pipewire", "pw-config"] {
            let f = tools.join(name);
            std::fs::write(&f, "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::env::set_var("PANPAK_TEST_TOOLS_DIR", &tools);
    }

    /// What a start gets when every program is there and the server is expected: its places, or, on a machine without them, the reason of the system as it is.
    fn is_expected(rt: &Path, got: Result<SoundPaths, NotUsed>) {
        match (pipewire_program(), pw_config_here()) {
            (Some(_), Some(_)) => assert_eq!(got, Ok(sound_paths(rt))),
            (None, _) => assert_eq!(got, Err(NotUsed::NoPipewire)),
            (_, None) => assert_eq!(got, Err(NotUsed::NoPwConfig)),
        }
    }

    #[test]
    fn a_systemd_or_a_bus_that_does_not_answer_never_gives_the_socket_of_the_session() {
        // It may set the folder of fake programs of this process (`fake_sound_programs`).
        if !crate::testutil::alone() {
            return;
        }
        let d = scratch("noanswer");
        fake_sound_programs(&d);
        // A bus that does not answer (a file that is not a socket), with nothing else of systemd to see: not known, so expected.
        std::fs::write(d.join("bus"), "").unwrap();
        is_expected(&d, expected(&d, || Ok(pw(Some(1611)))));
        // The user's systemd did not report whether pipewire-pulse.socket is listening: the server is not known, so it is expected.
        std::fs::create_dir_all(d.join("systemd")).unwrap();
        std::fs::write(d.join("systemd/private"), "").unwrap();
        is_expected(&d, expected(&d, || Err("did not say".into())));
        // Not known, and the bus is gone meanwhile: no answer either.
        std::fs::remove_file(d.join("systemd/private")).unwrap();
        std::fs::remove_file(d.join("bus")).unwrap();
        is_expected(&d, expected(&d, || Err("did not say".into())));
        std::fs::write(d.join("systemd/private"), "").unwrap();
        // The sound server of the session is away for a moment while the one of Panpak is being started.
        assert_eq!(expected(&d, || Ok(None)), Err(NotUsed::NotPipewire));
        let state = make_dirs(&d).unwrap().state_dir;
        let held = hold(&state, WAITING_LOCK).unwrap();
        is_expected(&d, expected(&d, || Ok(None)));
        assert_eq!(
            expected(&d, || Ok(Some(Server::PulseAudio))),
            Err(NotUsed::NotPipewire)
        );
        drop(held);
        // A bus that takes the connection and says nothing stops no start: with the private socket of systemd there, it is not asked.
        let _bus = std::os::unix::net::UnixListener::bind(d.join("bus")).unwrap();
        let began = Instant::now();
        is_expected(&d, expected(&d, || Ok(pw(Some(1611)))));
        assert_eq!(socket_unit_listening_in(&d, Some(ASK_WAIT_AT_START)), None);
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
        std::env::remove_var("PANPAK_TEST_TOOLS_DIR");
    }

    #[test]
    fn a_session_bus_without_systemd_gives_the_socket_of_the_session() {
        // It may set the folder of fake programs of this process (`fake_sound_programs`).
        if !crate::testutil::alone() {
            return;
        }
        let Some(bin) = ["/usr/bin/dbus-daemon", "/bin/dbus-daemon"]
            .into_iter()
            .find(|p| Path::new(p).exists())
        else {
            crate::skip::skip(
                "a_session_bus_without_systemd_gives_the_socket_of_the_session",
                "no dbus-daemon",
            );
            return;
        };
        let Some(conf) = ["/usr/share/dbus-1/session.conf", "/etc/dbus-1/session.conf"]
            .into_iter()
            .find(|p| Path::new(p).exists())
        else {
            crate::skip::skip(
                "a_session_bus_without_systemd_gives_the_socket_of_the_session",
                "no session.conf",
            );
            return;
        };
        let d = scratch("dbuslaunch");
        fake_sound_programs(&d);
        // A bus with no user systemd (a system without systemd that starts a bus here): the bus daemon answers, and nobody has the name.
        let mut child = std::process::Command::new(bin)
            .args(["--nofork", "--config-file", conf, "--address"])
            .arg(format!("unix:path={}", d.join("bus").display()))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..100 {
            if d.join("bus").exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!user_systemd(d.as_path()));
        assert_eq!(sound_state(Some(d.as_path())), Sound::Session);
        match (pipewire_program(), pw_config_here()) {
            (Some(_), Some(_)) => {
                assert_eq!(expected(&d, || Ok(pw(Some(1611)))), Err(NotUsed::NoSystemd))
            }
            _ => is_expected(&d, expected(&d, || Ok(pw(Some(1611))))),
        }
        // Without `systemd/private` but with somebody that has the name of systemd on the bus: what is shown does not ask the bus (the
        // socket of the session, wider); a start asks it, and a systemd that cannot say is not known, so the server is expected.
        let mut owner =
            crate::dbus::Connection::open(&d.join("bus"), Duration::from_secs(5)).unwrap();
        crate::dbus::own_manager_name(&mut owner).unwrap();
        assert_eq!(socket_unit_listening_in(d.as_path(), None), Some(false));
        is_expected(&d, expected(&d, || Ok(pw(Some(1611)))));
        let (tx, rx) = std::sync::mpsc::channel();
        let rt = d.clone();
        std::thread::spawn(move || {
            let _ = tx.send(socket_unit_listening_in(rt.as_path(), Some(ASK_WAIT)));
        });
        // The owner never answers the question of the unit: the call ends with its time limit, or with an error.
        assert_eq!(rx.recv_timeout(Duration::from_secs(60)).unwrap(), None);
        drop(owner);
        // With `systemd/private`, systemd is there and not on its bus yet (login): not ready, never the socket of the session.
        std::fs::create_dir_all(d.join("systemd")).unwrap();
        std::fs::write(d.join("systemd/private"), "").unwrap();
        assert!(user_systemd(d.as_path()));
        assert_eq!(socket_unit_listening_in(d.as_path(), Some(ASK_WAIT)), None);
        assert_eq!(socket_unit_listening_in(d.as_path(), None), None);
        is_expected(&d, expected(&d, || Ok(pw(Some(1611)))));
        if pipewire_program().is_some() && pw_config_here().is_some() {
            let e = start_server(&d).unwrap_err();
            assert!(e.lasting.is_none() && !is_broken(&d), "{e:?}");
            let why = e.why;
            assert!(why.contains("not on the bus yet"), "{why}");
            assert!(mute_line(&d, "App").contains(&format!("({why})")));
        }
        let _ = child.kill();
        let _ = child.wait();
        // And without the bus at all.
        std::fs::remove_file(d.join("bus")).unwrap();
        assert!(user_systemd(d.as_path()));
        assert_eq!(socket_unit_listening_in(d.as_path(), Some(ASK_WAIT)), None);
        assert_eq!(socket_unit_listening_in(d.as_path(), None), None);
        is_expected(&d, expected(&d, || Ok(pw(Some(1611)))));
        let _ = child.kill();
        let _ = child.wait();
        std::env::remove_var("PANPAK_TEST_TOOLS_DIR");
    }

    #[test]
    fn without_systemd_private_the_bus_is_not_asked() {
        // A socket named `bus` that only counts connections, as the canary of the tests: without `systemd/private`, inspect, install and
        // doctor learn that nothing listens without connecting to it.
        let d = scratch("nobusask");
        let l = std::os::unix::net::UnixListener::bind(d.join("bus")).unwrap();
        l.set_nonblocking(true).unwrap();
        assert_eq!(socket_unit_listening_in(d.as_path(), None), Some(false));
        assert!(
            matches!(l.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "the bus was asked"
        );
    }

    #[test]
    fn a_lock_is_held_once_and_is_only_of_its_user() {
        // A child that another test forks meanwhile holds a copy of a lock until its exec (see `testutil::alone`).
        if !crate::testutil::alone() {
            return;
        }
        let d = scratch("locks");
        let p = make_dirs(d.as_path()).unwrap();
        let held = hold(&p.state_dir, STARTING_LOCK).unwrap();
        assert!(held.is_some() && hold(&p.state_dir, STARTING_LOCK).unwrap().is_none());
        drop(held);
        assert!(hold(&p.state_dir, STARTING_LOCK).unwrap().is_some());
        let m = std::fs::metadata(p.state_dir.join(STARTING_LOCK)).unwrap();
        assert_eq!(m.mode() & 0o777, 0o600);
    }

    #[test]
    fn the_service_is_not_made_twice_in_a_minute() {
        let d = scratch("made");
        let made = make_dirs(&d).unwrap().state_dir.join(MADE);
        assert!(in_the_minute(&made).is_none());
        write_new(&made, "").unwrap();
        assert!(in_the_minute(&made).is_some());
        let old = std::time::SystemTime::now() - MADE_EVERY;
        let f = std::fs::File::options().write(true).open(&made).unwrap();
        f.set_modified(old).unwrap();
        assert!(in_the_minute(&made).is_none());
        // A clock that went back does not keep the sound away.
        f.set_modified(old + MADE_EVERY * 10).unwrap();
        assert!(in_the_minute(&made).is_none());
    }

    #[test]
    fn only_a_service_that_looks_stopped_twice_in_a_row_is_gone() {
        let says = |s: &str| Ok(Some(s.to_string()));
        let gone = |states: Vec<anyhow::Result<Option<String>>>| {
            let mut n = 0;
            states.iter().position(|s| is_gone(s, &mut n))
        };
        assert_eq!(gone(vec![Ok(None), Ok(None)]), Some(1));
        assert_eq!(gone(vec![says("failed"), Ok(None)]), Some(1));
        // Not begun yet, or between two tries of systemd.
        for between in [
            says("inactive"),
            says("activating"),
            says("active"),
            says("something new"),
            Err(anyhow::anyhow!("slow bus")),
        ] {
            let states = vec![says("failed"), between, says("failed"), Ok(None)];
            assert_eq!(gone(states), Some(3));
        }
    }

    #[test]
    fn only_a_lasting_failure_is_known_and_until_the_next_try() {
        // A child that another test forks meanwhile holds a copy of a lock until its exec (see `testutil::alone`).
        if !crate::testutil::alone() {
            return;
        }
        let d = scratch("broken");
        let state = make_dirs(&d).unwrap().state_dir;
        let now = SystemTime::now();
        let fails = |lasting| {
            Err(Failure {
                why: "x".into(),
                lasting,
            })
        };
        keep(&state, &fails(None));
        assert!(!is_broken(&d) && last_failure(&d).as_deref() == Some("x"));
        keep(&state, &fails(Some(now)));
        assert!(is_broken(&d));
        // Known for a minute, from the time that it says: the one of the service that stopped, not the one of the try that found it.
        keep(&state, &fails(Some(now - MADE_EVERY)));
        assert!(!is_broken(&d));
        keep(&state, &fails(Some(now)));
        // A try is going on, and may have written it just now: an app that starts leaves it there.
        let trying = hold(&state, STARTING_LOCK).unwrap();
        forget_failure(&d);
        assert!(is_broken(&d));
        drop(trying);
        forget_failure(&d);
        assert!(!is_broken(&d));
        // A new try takes it away first: here it fails for the moment only (no bus).
        keep(&state, &fails(Some(now)));
        assert!(start_server(&d).unwrap_err().lasting.is_none());
        assert!(!is_broken(&d) && last_failure(&d).as_deref() != Some("x"));
        // The server is there.
        let p = sound_paths(&d);
        let _l = std::os::unix::net::UnixListener::bind(&p.socket).unwrap();
        keep(&state, &fails(Some(now)));
        start_server(&d).unwrap();
        assert!(!is_broken(&d) && last_failure(&d).is_none());
    }

    #[test]
    fn a_copy_without_sound_is_said_while_it_lives() {
        // As above: a mark counts while it is locked.
        if !crate::testutil::alone() {
            return;
        }
        let d = scratch("mute");
        let space = |n| crate::space::Space::first(n).unwrap();
        let (a, b) = (space("org.example.My-App"), space("org.example.B"));
        let mut mark = Mute::new(&d, &a);
        mark.set(true);
        assert_eq!(mute_text(&d, &a), None, "no folder: nothing is written");
        let p = make_dirs(&d).unwrap();
        mark.set(true);
        mark.set(true);
        assert_eq!(mute_spaces(&d), [a.name()]);
        assert_eq!(
            mute_text(&d, &a),
            Some(crate::messages::SOUND_NOT_AVAILABLE)
        );
        assert_eq!(mute_text(&d, &b), None);
        // The server is there now: the app does not ask again by itself.
        let _l = std::os::unix::net::UnixListener::bind(&p.socket).unwrap();
        assert_eq!(mute_text(&d, &a), Some(crate::messages::SOUND_OPEN_AGAIN));
        // It asked again and got it.
        mark.set(false);
        assert_eq!(mute_text(&d, &a), None);
        mark.set(true);
        assert!(mute_text(&d, &a).is_some());
        drop(mark);
        assert!(!p
            .state_dir
            .join(format!("{MUTE}{}-{}", std::process::id(), a.name()))
            .exists());
        // What a copy that was killed left is not locked, and something else is no mark.
        std::fs::write(p.state_dir.join("mute-1-org.example.B"), "").unwrap();
        std::fs::write(p.state_dir.join("mute-org.example.B"), "").unwrap();
        std::os::unix::fs::symlink("/dev/zero", p.state_dir.join("mute-2-org.example.B")).unwrap();
        assert_eq!(mute_spaces(&d), [""; 0]);
    }

    #[test]
    fn only_a_runtime_folder_that_is_not_the_one_of_the_login_has_a_unit_of_its_own() {
        // SAFETY: getuid cannot fail.
        let login = format!("/run/user/{}", unsafe { libc::getuid() });
        assert_eq!(sound_unit(Path::new(&login)), "panpak-sound.service");
        let (a, b) = (
            sound_unit(Path::new("/tmp/a")),
            sound_unit(Path::new("/tmp/b")),
        );
        assert_ne!(a, b);
        let hash = a
            .strip_prefix("panpak-sound-")
            .and_then(|n| n.strip_suffix(".service"));
        assert!(
            hash.is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit())),
            "{a}"
        );
    }

    #[test]
    fn the_server_of_the_session_is_known_without_starting_it() {
        let procs = |pp: bool, pa: bool, pw: bool| Processes {
            pipewire_pulse: pp.then_some(10),
            pulseaudio: pa,
            pipewire: pw.then_some(20),
            wireplumber: None,
        };
        let v = |pid: u32| (pid == 20).then_some(1611);
        let never = || -> Option<bool> { panic!("systemd is not asked when a process tells") };
        // A running pipewire-pulse; the version from the PipeWire daemon when pipewire-pulse gives none.
        assert_eq!(
            from_processes(&procs(true, false, true), never, v),
            Ok(pw(Some(1611)))
        );
        // pipewire-pulse waits for its first client: its socket unit listens.
        assert_eq!(
            from_processes(&procs(false, false, true), || Some(true), v),
            Ok(pw(Some(1611)))
        );
        assert_eq!(
            from_processes(&procs(false, false, true), || Some(false), v),
            Ok(None)
        );
        // systemd did not answer: not known, never taken for "no server".
        assert!(from_processes(&procs(false, false, true), || None, v)
            .is_err_and(|e| e.contains(SESSION_SOCKET_UNIT)));
        // PulseAudio holds the socket: systemd is not asked.
        assert_eq!(
            from_processes(&procs(false, true, true), never, v),
            Ok(Some(Server::PulseAudio))
        );
        // No PipeWire process to read: the version is unknown.
        assert_eq!(
            from_processes(&procs(false, false, false), || Some(true), v),
            Ok(pw(None))
        );
    }

    #[test]
    fn a_dead_socket_does_not_answer() {
        // A child that another test forks meanwhile holds the listener until its exec (see `testutil::alone`).
        if !crate::testutil::alone() {
            return;
        }
        let d = scratch("dead");
        let s = d.as_path().join("s");
        drop(std::os::unix::net::UnixListener::bind(&s).unwrap());
        assert!(s.exists() && !answers(&s));
    }

    #[test]
    fn the_folders_are_ours_or_refused() {
        let d = scratch("dirs");
        let made = d.as_path().join("a");
        own_dir(&made).unwrap();
        assert_eq!(std::fs::metadata(&made).unwrap().mode() & 0o777, 0o700);
        std::fs::set_permissions(
            &made,
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
        )
        .unwrap();
        own_dir(&made).unwrap();
        assert_eq!(
            std::fs::metadata(&made).unwrap().mode() & 0o777,
            0o700,
            "made private again"
        );
        let link = d.as_path().join("l");
        std::os::unix::fs::symlink(&made, &link).unwrap();
        assert!(own_dir(&link).is_err());
        let file = d.as_path().join("f");
        std::fs::write(&file, "").unwrap();
        assert!(own_dir(&file).is_err());
        // The three folders of the server, for a start that does not find it ready; a link in their place is refused.
        let rt = d.as_path().join("rt");
        std::fs::create_dir(&rt).unwrap();
        let p = make_dirs(&rt).unwrap();
        for f in [
            rt.join(SOUND_DIR),
            p.socket_dir.clone(),
            p.state_dir.clone(),
        ] {
            assert_eq!(
                std::fs::metadata(&f).unwrap().mode() & 0o777,
                0o700,
                "{}",
                f.display()
            );
        }
        let rt2 = d.as_path().join("rt2");
        std::fs::create_dir(&rt2).unwrap();
        std::os::unix::fs::symlink(&made, rt2.join(SOUND_DIR)).unwrap();
        assert!(make_dirs(&rt2).is_err());
    }

    #[test]
    fn two_starts_make_the_same_folder_at_once() {
        let d = scratch("race");
        for i in 0..200 {
            let dir = d.as_path().join(i.to_string());
            let go = std::sync::Arc::new(std::sync::Barrier::new(2));
            let other = {
                let (dir, go) = (dir.clone(), go.clone());
                std::thread::spawn(move || {
                    go.wait();
                    own_dir(&dir)
                })
            };
            go.wait();
            let mine = own_dir(&dir);
            assert_eq!(mine, Ok(()), "{i}");
            assert_eq!(other.join().unwrap(), Ok(()), "{i}");
        }
    }

    #[test]
    fn a_server_that_does_not_take_connections_does_not_answer() {
        // As above: the queue and the closed listener are seen at once only when no other test forks meanwhile.
        if !crate::testutil::alone() {
            return;
        }
        let d = scratch("answers");
        let sock = d.as_path().join("s");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        assert!(answers(&sock));
        // The queue of connections fills while nobody accepts them; then a check returns at once.
        let mut held = Vec::new();
        while let Some(fd) = connect_now(&sock) {
            held.push(fd);
            assert!(held.len() < 100_000, "the queue never filled");
        }
        let t = Instant::now();
        assert!(!answers(&sock));
        assert!(t.elapsed() < Duration::from_millis(200));
        drop(listener);
        drop(held);
        assert!(!answers(&sock), "a socket file whose server ended");
        assert!(!answers(&d.as_path().join("none")));
        assert!(!answers(&d.as_path().join("x".repeat(200))));
    }

    #[test]
    fn the_configuration_is_written_through_a_new_file() {
        let d = scratch("write");
        let target = d.as_path().join("elsewhere");
        let conf = d.as_path().join("c.conf");
        std::os::unix::fs::symlink(&target, &conf).unwrap();
        write_new(&conf, "x").unwrap();
        assert!(!target.exists(), "the link was replaced, not followed");
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), "x");
        assert_eq!(
            std::fs::symlink_metadata(&conf).unwrap().mode() & 0o777,
            0o600
        );
    }
}
