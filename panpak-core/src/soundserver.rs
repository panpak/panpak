// SPDX-License-Identifier: MIT OR Apache-2.0
//! What `panpak doctor` says about the sound server behind the PulseAudio socket (THREAT-MODEL.md KL-30).
//!
//! A client of that socket can load modules into the server, which runs outside the sandbox, unless the configuration of the host
//! turns module loading off. Doctor does not read that configuration: it would have to follow every way in which the server reads it,
//! for a reassurance that would not come from a measure of the running server. It names the server it finds among the processes of the
//! user, says that module loading is possible unless it is turned off there, and, for PipeWire, reads the version from the name of the
//! loaded libpipewire. It reads only `/proc` and runs no program of the sound server.

use std::path::Path;

/// The sound server found among the processes of the user, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Server {
    /// pipewire-pulse; `version` is the code of its libpipewire (major * 1000 + minor * 100 + micro, as in the file name
    /// `libpipewire-0.3.so.0.<code>.0`, from meson.build of PipeWire), when it could be read.
    PipewirePulse {
        version: Option<u32>,
    },
    PulseAudio,
}

/// The version 1.6.3 of PipeWire as a library code: from it the LADSPA modules open only libraries under their search path.
pub const PIPEWIRE_LADSPA_LIMIT: u32 = 1603;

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

/// The first process of this user named `pipewire-pulse`, or else `pulseaudio`, found in `/proc`.
pub fn find_server() -> Option<Server> {
    let uid = unsafe { libc::getuid() };
    let (mut pw, mut pulse) = (None, false);
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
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
        if std::os::unix::fs::MetadataExt::uid(&meta) != uid {
            continue;
        }
        let Ok(comm) = std::fs::read_to_string(dir.join("comm")) else {
            continue;
        };
        match comm.trim_end() {
            "pipewire-pulse" if pw.is_none() => pw = Some(pid),
            "pulseaudio" => pulse = true,
            _ => {}
        }
    }
    match pw {
        Some(pid) => Some(Server::PipewirePulse {
            version: std::fs::read_to_string(format!("/proc/{pid}/maps"))
                .ok()
                .as_deref()
                .and_then(libpipewire_code),
        }),
        None if pulse => Some(Server::PulseAudio),
        None => None,
    }
}

/// The lines of doctor for a server; none when no sound server of this user is running.
pub fn lines(server: Option<Server>) -> Vec<String> {
    match server {
        None => Vec::new(),
        Some(Server::PulseAudio) => vec!["NOTE sound server: an app with audio can make PulseAudio load modules that run outside the sandbox, as with Flatpak, unless module loading is turned off there (allow-module-loading = no in the daemon.conf that PulseAudio reads, which also stops the programs that need it); doctor does not check this setting (THREAT-MODEL.md KL-30)".into()],
        Some(Server::PipewirePulse { version }) => {
            let mut out = vec!["NOTE sound server: an app with audio can make pipewire-pulse load modules that run outside the sandbox, as with Flatpak, unless module loading is turned off there (pulse.allow-module-loading = false in a pipewire-pulse.conf.d file, which also stops the programs that need it); doctor does not check this setting (THREAT-MODEL.md KL-30)".into()];
            if let Some(code) = version.filter(|c| *c < PIPEWIRE_LADSPA_LIMIT) {
                out.push(format!("NOTE sound server: PipeWire {} is below 1.6.3: the LADSPA route of CVE-2026-5674 may be open, unless the package of your distribution carries the fix", version_text(code)));
            }
            out
        }
    }
}

/// The lines of doctor for the sound server of this session.
pub fn doctor_lines() -> Vec<String> {
    lines(find_server())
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

    #[test]
    fn the_lines_are_notes_and_never_say_ok() {
        assert!(lines(None).is_empty());
        let old = lines(Some(Server::PipewirePulse {
            version: Some(1602),
        }));
        assert_eq!(old.len(), 2);
        assert!(old[1].contains("PipeWire 1.6.2 is below 1.6.3"));
        assert_eq!(
            lines(Some(Server::PipewirePulse {
                version: Some(1603)
            }))
            .len(),
            1
        );
        assert_eq!(
            lines(Some(Server::PipewirePulse { version: None })).len(),
            1
        );
        let pa = lines(Some(Server::PulseAudio));
        assert_eq!(pa.len(), 1);
        assert!(pa[0].contains("PulseAudio") && pa[0].contains("allow-module-loading = no"));
        for l in [old, pa].concat() {
            assert!(l.starts_with("NOTE "), "{l}");
        }
    }
}
