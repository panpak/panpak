// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sound server of the apps with `audio` (PANPAK-FORMAT.md §9.1, THREAT-MODEL.md KL-30), and what `panpak doctor` says about it.
//!
//! A client of the PulseAudio socket of the session can change the volume and the output of every program and load modules into the
//! server, which runs outside the sandbox. Where the session's server is pipewire-pulse, the apps get a server of Panpak instead: a second
//! pipewire-pulse, one for the session, started by the first app with `audio` as a transient unit of the user's systemd, with one socket
//! whose clients have the access `restricted` (the one of a Flatpak app), no command of its own and, from PipeWire 1.1.81, no module
//! loading. Nothing is written in the configuration of the user or of the system. Doctor does not read that configuration either: it names
//! the server of the session (by its processes, or by the socket unit of pipewire-pulse in the user's systemd) and reads the version of
//! PipeWire from the name of the libpipewire that the PipeWire processes of the user load. It reads `/proc`, asks systemd, and starts nothing.

use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

/// The processes of this user that tell the sound server of the session and the program of PipeWire: the first of each name.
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
        if meta.uid() != uid {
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

/// Does the user's systemd have `pipewire-pulse.socket` listening? A question only: nothing is started.
fn socket_unit_listening() -> bool {
    let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return false;
    };
    let bus = rt.join("bus");
    if !bus.exists() {
        return false;
    }
    crate::dbus::Connection::open(&bus, Duration::from_secs(2))
        .and_then(|mut c| crate::dbus::unit_active_state(&mut c, SESSION_SOCKET_UNIT))
        .is_ok_and(|s| s.as_deref() == Some("active"))
}

/// The socket unit of the user's systemd that starts pipewire-pulse at the first connection to the PulseAudio socket.
pub const SESSION_SOCKET_UNIT: &str = "pipewire-pulse.socket";

/// The sound server of the session: pipewire-pulse when a process of this user has that name, or when no PulseAudio runs and the user's systemd
/// has `pipewire-pulse.socket` listening (pipewire-pulse often waits for its first client; it is not started here); else PulseAudio when a
/// process of that name runs. The version of PipeWire comes from the libpipewire loaded by any PipeWire process of the user.
pub fn find_server() -> Option<Server> {
    from_processes(&user_processes(), socket_unit_listening, |pid| {
        std::fs::read_to_string(format!("/proc/{pid}/maps"))
            .ok()
            .as_deref()
            .and_then(libpipewire_code)
    })
}

fn from_processes(
    p: &Processes,
    listening: impl FnOnce() -> bool,
    version_of: impl Fn(u32) -> Option<u32>,
) -> Option<Server> {
    if p.pipewire_pulse.is_some() || (!p.pulseaudio && listening()) {
        let version = [p.pipewire_pulse, p.pipewire, p.wireplumber]
            .into_iter()
            .flatten()
            .find_map(version_of);
        Some(Server::PipewirePulse { version })
    } else if p.pulseaudio {
        Some(Server::PulseAudio)
    } else {
        None
    }
}

/// The program that runs the server of Panpak: the one of the user's PipeWire daemon (`pipewire`), else of pipewire-pulse (a name of the same
/// program), else `pipewire` found in `PATH`.
fn pipewire_program(p: &Processes) -> Option<PathBuf> {
    let file = |e: PathBuf| e.is_absolute() && e.is_file();
    [p.pipewire, p.pipewire_pulse]
        .into_iter()
        .flatten()
        .filter_map(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
        .find(|e| file(e.clone()))
        .or_else(|| {
            std::env::var_os("PATH").and_then(|path| {
                std::env::split_paths(&path)
                    .filter(|d| d.is_absolute())
                    .map(|d| d.join("pipewire"))
                    .find(|e| {
                        std::fs::metadata(e).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
                    })
            })
        })
}

/// The folder of the server of Panpak in the runtime folder of the user.
pub const SOUND_DIR: &str = "panpak-sound";

/// The transient unit of the user's systemd that runs it: the name keeps it to one for the session (systemd refuses a second unit of the
/// same name while the first is there).
pub const SOUND_UNIT: &str = "panpak-sound.service";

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

/// Does the server of Panpak keep its clients from loading modules with this server of the session? Only with pipewire-pulse from 1.1.81.
pub fn modules_closed(server: Option<Server>) -> bool {
    matches!(server, Some(Server::PipewirePulse { version: Some(v), .. }) if v >= PIPEWIRE_MODULE_SWITCH)
}

/// What the apps with `audio` get on this system, for the list of what an app cannot do: true when the server of Panpak can be started here
/// (pipewire-pulse runs and the runtime folder has the bus of the user's systemd) and it turns module loading off. A start whose server does
/// not answer uses the socket of the session and leaves a note for doctor (`FALLBACK_NOTE`).
pub fn sound_contained(runtime_dir: Option<&Path>) -> bool {
    runtime_dir.is_some_and(|rt| rt.join("bus").exists()) && modules_closed(find_server())
}

/// The configuration of the server of Panpak: the client modules of the `pipewire-pulse.conf` that PipeWire ships, no command of its own (so
/// no sink, source or module of its own), one address whose clients have the access `restricted`, no name on the bus, and no module loading
/// (a key that PipeWire before 1.1.81 ignores). None when the path of the socket cannot be written in it as it is.
pub fn config_text(socket: &Path) -> Option<String> {
    let s = socket.to_str()?;
    let plain = s.starts_with('/')
        && s.len() < 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b));
    plain.then(|| {
        format!(
            r#"# Written by Panpak at each start of its sound server (PANPAK-FORMAT.md 9.1). Not read by any other program.
context.properties = {{ }}
context.spa-libs = {{
    audio.convert.* = audioconvert/libspa-audioconvert
    support.*       = support/libspa-support
}}
context.modules = [
    {{ name = libpipewire-module-rt args = {{ nice.level = -11 rtportal.enabled = false }} flags = [ ifexists nofail ] }}
    {{ name = libpipewire-module-protocol-native }}
    {{ name = libpipewire-module-client-node }}
    {{ name = libpipewire-module-adapter }}
    {{ name = libpipewire-module-metadata }}
    {{ name = libpipewire-module-protocol-pulse args = {{ }} }}
]
context.exec = [ ]
pulse.cmd = [ ]
stream.properties = {{ }}
pulse.properties = {{
    server.address = [ {{ address = "unix:{s}" client.access = "restricted" }} ]
    server.dbus-name = ""
    pulse.allow-module-loading = false
}}
"#
        )
    })
}

/// The file the stub leaves in the folder of the app in the runtime folder when the server of Panpak did not answer at its last start, with the
/// reason; removed by the next start that has it. Read by doctor.
pub const FALLBACK_NOTE: &str = "sound-fallback";

/// Why a start uses the socket of the session.
#[derive(Debug, PartialEq, Eq)]
pub enum NotUsed {
    /// The sound server of the session is not pipewire-pulse (or none runs): the socket of the session, as before; doctor says it.
    NotPipewire,
    /// No bus of the user's systemd in the runtime folder.
    NoSystemd,
    /// What went wrong, for the note of doctor.
    Failed(String),
}

/// Is a server listening on `socket`? A socket file left by a server that ended refuses the connection.
pub fn answers(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

/// A folder of ours with mode 0700: made when it is not there; refused when the place is a link, a file or a folder of another user.
fn own_dir(dir: &Path) -> Result<(), String> {
    // SAFETY: geteuid cannot fail.
    let me = unsafe { libc::geteuid() };
    let check = |m: &std::fs::Metadata| m.file_type().is_dir() && m.uid() == me;
    match std::fs::symlink_metadata(dir) {
        Ok(m) if check(&m) => {
            if m.mode() & 0o777 != 0o700 {
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                    .map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            Ok(())
        }
        Ok(_) => Err(format!("{} is not a folder of this user", dir.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?;
            match std::fs::symlink_metadata(dir) {
                Ok(m) if check(&m) => Ok(()),
                _ => Err(format!("{} is not a folder of this user", dir.display())),
            }
        }
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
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

/// How long a start waits for the server it started (measured: the socket answers 38 to 52 ms after the start, results of 2026-12-20).
pub const START_WAIT: Duration = Duration::from_secs(1);

/// The server of Panpak for this session, ready: its places when its socket answers, after starting it if it was not running. `server` is called
/// only when it has to be started (a start that finds it running reads nothing in `/proc`).
pub fn ensure_server(
    runtime_dir: &Path,
    server: impl Fn() -> Option<Server>,
) -> Result<SoundPaths, NotUsed> {
    let p = sound_paths(runtime_dir);
    if answers(&p.socket) {
        return Ok(p);
    }
    let bus = runtime_dir.join("bus");
    if !bus.exists() {
        return Err(match server() {
            Some(Server::PipewirePulse { .. }) => NotUsed::NoSystemd,
            _ => NotUsed::NotPipewire,
        });
    }
    let mut conn = crate::dbus::Connection::open(&bus, Duration::from_secs(5)).map_err(|e| {
        NotUsed::Failed(format!(
            "the bus of the user's systemd: {}",
            crate::err_text(&e)
        ))
    })?;
    let Some(Server::PipewirePulse { .. }) = server() else {
        return Err(NotUsed::NotPipewire);
    };
    let conf = config_text(&p.socket).ok_or_else(|| {
        NotUsed::Failed(format!(
            "the runtime folder {} cannot be written in its configuration",
            runtime_dir.display()
        ))
    })?;
    for d in [&runtime_dir.join(SOUND_DIR), &p.socket_dir, &p.state_dir] {
        own_dir(d).map_err(NotUsed::Failed)?;
    }
    write_new(&p.config, &conf).map_err(NotUsed::Failed)?;
    let exe = pipewire_program(&user_processes())
        .ok_or_else(|| NotUsed::Failed("the program pipewire was not found".into()))?;
    let (Some(exe), Some(config), Some(state)) =
        (exe.to_str(), p.config.to_str(), p.state_dir.to_str())
    else {
        return Err(NotUsed::Failed("a path is not text".into()));
    };
    match crate::dbus::start_service(
        &mut conn,
        SOUND_UNIT,
        "Panpak: sound server of the isolated apps",
        exe,
        &["pipewire", "-c", config],
        &[format!("PULSE_RUNTIME_PATH={state}")],
    ) {
        Ok(()) => {}
        // Another start made it a moment ago (or it is restarting): its socket comes.
        Err(e)
            if e.downcast_ref::<crate::dbus::DbusError>()
                .is_some_and(|d| d.name == crate::dbus::UNIT_EXISTS) => {}
        Err(e) => return Err(NotUsed::Failed(crate::err_text(&e))),
    }
    let until = Instant::now() + START_WAIT;
    while Instant::now() < until {
        if answers(&p.socket) {
            return Ok(p);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(NotUsed::Failed(format!(
        "its socket did not answer within {} ms",
        START_WAIT.as_millis()
    )))
}

/// The lines of doctor for the sound server of the session; none when no sound server of this user is running. `systemd`: the bus of the user's
/// systemd is in the runtime folder, so the server of Panpak can be started.
pub fn lines(server: Option<Server>, systemd: bool) -> Vec<String> {
    let kl = "(THREAT-MODEL.md KL-30)";
    match server {
        None => Vec::new(),
        Some(Server::PulseAudio) => vec![format!("NOTE sound: the sound server is PulseAudio, not PipeWire: apps with audio use its socket, as with Flatpak, so they can change the volume and the output of other apps and make it load modules that run outside the sandbox, unless module loading is turned off there (allow-module-loading = no in the daemon.conf that PulseAudio reads, which also stops the programs that need it); doctor does not check this setting {kl}")],
        Some(Server::PipewirePulse { .. }) if !systemd => vec![format!("NOTE sound: Panpak cannot start its sound server here (the user's systemd is not on the bus): apps with audio use the sound socket of the session, so they can change the volume and the output of other apps and make pipewire-pulse load modules that run outside the sandbox {kl}")],
        Some(Server::PipewirePulse { version, .. }) => {
            if modules_closed(server) {
                return vec![format!("OK   sound: apps with audio get a sound server of their own from Panpak, started with the first of them: they cannot change the volume or the output of other apps, or load modules into the sound server {kl}")];
            }
            let first = match version {
                Some(code) => format!("NOTE sound: apps with audio get a sound server of their own from Panpak, so they cannot change the volume or the output of other apps, but PipeWire {} has no setting to stop module loading (it came with 1.2), so they can make it load modules that run outside the sandbox {kl}", version_text(code)),
                None => format!("NOTE sound: apps with audio get a sound server of their own from Panpak, so they cannot change the volume or the output of other apps; Panpak could not read the version of PipeWire, so they may still be able to make it load modules that run outside the sandbox {kl}"),
            };
            let mut out = vec![first];
            if let Some(code) = version.filter(|c| *c < PIPEWIRE_LADSPA_LIMIT) {
                out.push(format!("NOTE sound server: PipeWire {} is below 1.6.3: the LADSPA route of CVE-2026-5674 may be open, unless the package of your distribution carries the fix", version_text(code)));
            }
            out
        }
    }
}

/// The lines of doctor for the sound server of this session.
pub fn doctor_lines() -> Vec<String> {
    let systemd = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .is_some_and(|rt| rt.join("bus").exists());
    lines(find_server(), systemd)
}

/// The line of doctor for an app whose last start used the socket of the session because the server of Panpak did not answer; `reason` is the
/// text of the note, cleaned by the caller.
pub fn fallback_line(name: &str, reason: &str) -> String {
    format!("NOTE {name}: at its last start the sound server of Panpak did not answer ({reason}): the app used the sound socket of the session, where it can change the volume and the output of other apps and load modules. Panpak tries again at the next start (THREAT-MODEL.md KL-30)")
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn doctor_says_ok_only_where_the_server_of_panpak_closes_module_loading() {
        assert!(lines(None, true).is_empty());
        let new = lines(pw(Some(1611)), true);
        assert_eq!(new.len(), 1);
        assert!(
            new[0].starts_with("OK   sound:") && new[0].contains("KL-30"),
            "{}",
            new[0]
        );
        let first = lines(pw(Some(PIPEWIRE_MODULE_SWITCH)), true);
        // The LADSPA route needs module loading, which the server of Panpak closes: no line for it.
        assert_eq!(first.len(), 1);
        assert!(first[0].starts_with("OK "));
        let old = lines(pw(Some(1005)), true);
        assert_eq!(old.len(), 2);
        assert!(
            old[0].starts_with("NOTE sound:") && old[0].contains("PipeWire 1.0.5 has no setting")
        );
        assert!(old[1].contains("PipeWire 1.0.5 is below 1.6.3"));
        let unknown = lines(pw(None), true);
        assert_eq!(unknown.len(), 1);
        assert!(unknown[0].contains("could not read the version"));
        let no_systemd = lines(pw(Some(1611)), false);
        assert_eq!(no_systemd.len(), 1);
        assert!(no_systemd[0].contains("cannot start its sound server"));
        let pa = lines(Some(Server::PulseAudio), true);
        assert_eq!(pa.len(), 1);
        assert!(pa[0].contains("PulseAudio") && pa[0].contains("allow-module-loading = no"));
        for l in [old, unknown, no_systemd, pa].concat() {
            assert!(l.starts_with("NOTE "), "{l}");
        }
    }

    #[test]
    fn modules_are_closed_only_from_pipewire_1_1_81() {
        assert!(modules_closed(pw(Some(1181))));
        assert!(modules_closed(pw(Some(1611))));
        assert!(!modules_closed(pw(Some(1180))));
        assert!(!modules_closed(pw(Some(1005))));
        assert!(!modules_closed(pw(None)));
        assert!(!modules_closed(Some(Server::PulseAudio)));
        assert!(!modules_closed(None));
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
    fn the_configuration_has_one_restricted_address_no_commands_and_no_module_loading() {
        let c = config_text(Path::new("/run/user/1000/panpak-sound/socket/native")).unwrap();
        assert!(c.contains(r#"server.address = [ { address = "unix:/run/user/1000/panpak-sound/socket/native" client.access = "restricted" } ]"#));
        assert!(c.contains("pulse.cmd = [ ]"));
        assert!(c.contains("pulse.allow-module-loading = false"));
        assert!(c.contains(r#"server.dbus-name = """#));
        assert_eq!(c.matches("address").count(), 2, "one address only");
        for bad in [
            "run/user/1000/s",
            "/run/user/1000/a b/s",
            "/run/user/1000/\"/s",
            "/run/user/1000/{x}/s",
        ] {
            assert_eq!(config_text(Path::new(bad)), None, "{bad}");
        }
        assert_eq!(config_text(&Path::new("/run").join("x".repeat(100))), None);
    }

    #[test]
    fn a_running_server_is_used_without_looking_for_the_server_of_the_session() {
        let d = scratch("running");
        let p = sound_paths(d.as_path());
        std::fs::create_dir_all(&p.socket_dir).unwrap();
        let _l = std::os::unix::net::UnixListener::bind(&p.socket).unwrap();
        assert_eq!(ensure_server(d.as_path(), || panic!("not asked")), Ok(p));
    }

    #[test]
    fn without_pipewire_pulse_or_systemd_the_socket_of_the_session_stays() {
        let d = scratch("nopw");
        assert_eq!(
            ensure_server(d.as_path(), || None),
            Err(NotUsed::NotPipewire)
        );
        assert_eq!(
            ensure_server(d.as_path(), || Some(Server::PulseAudio)),
            Err(NotUsed::NotPipewire)
        );
        assert_eq!(
            ensure_server(d.as_path(), || pw(Some(1611))),
            Err(NotUsed::NoSystemd)
        );
        // A bus that does not answer: the start goes on with the socket of the session, and says why.
        std::fs::write(d.join("bus"), "").unwrap();
        assert!(matches!(
            ensure_server(d.as_path(), || pw(Some(1611))),
            Err(NotUsed::Failed(_))
        ));
        std::fs::remove_file(d.join("bus")).unwrap();
        assert!(!d.as_path().join(SOUND_DIR).exists(), "nothing made");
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
        let never = || -> bool { panic!("systemd is not asked when a process tells") };
        // A running pipewire-pulse; the version from the PipeWire daemon when pipewire-pulse gives none.
        assert_eq!(
            from_processes(&procs(true, false, true), never, v),
            pw(Some(1611))
        );
        // pipewire-pulse waits for its first client: its socket unit listens.
        assert_eq!(
            from_processes(&procs(false, false, true), || true, v),
            pw(Some(1611))
        );
        assert_eq!(
            from_processes(&procs(false, false, true), || false, v),
            None
        );
        // PulseAudio holds the socket: systemd is not asked.
        assert_eq!(
            from_processes(&procs(false, true, true), never, v),
            Some(Server::PulseAudio)
        );
        // No PipeWire process to read: the version is unknown.
        assert_eq!(
            from_processes(&procs(false, false, false), || true, v),
            pw(None)
        );
    }

    #[test]
    fn a_dead_socket_does_not_answer() {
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
        std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o755)).unwrap();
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
