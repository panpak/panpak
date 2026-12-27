// SPDX-License-Identifier: MIT OR Apache-2.0
//! The JSON contract of `panpak` (docs/JSON.md), read by the window. Fields that the window does not use are not here: a reader ignores what it does not know.
use serde::Deserialize;
use std::{
    io::Read,
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const CONTRACT: u32 = 1;

/// How long `panpak` may take for a document: a list on a slow disk after the computer was started takes a few seconds.
pub const PATIENCE: Duration = Duration::from_secs(15);

/// The most that the details keep of what `panpak` wrote for people.
const DETAILS: usize = 4000;

#[derive(Deserialize, Clone, Debug)]
pub struct Keyed {
    pub key: String,
    pub text: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Protection {
    pub key: String,
    pub title: String,
    pub text: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Waiting {
    pub text: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Updates {
    pub host: Option<String>,
    pub text: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct State {
    pub text: String,
    /// The line below, in smaller words; empty when there is nothing more to say.
    pub note: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct App {
    pub id: String,
    pub name: String,
    pub version_text: String,
    pub status: String,
    pub problems: Vec<String>,
    pub lines: Vec<Keyed>,
    pub updates: Updates,
    pub waiting: Vec<Waiting>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct List {
    pub summary: String,
    pub protection: Protection,
    pub apps: Vec<App>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Row {
    pub level: Keyed,
    pub icon: String,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub more: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Permissions {
    pub protection: State,
    pub can: Vec<Row>,
}

impl Row {
    /// A level that this window does not know asks for attention.
    pub fn attention(&self) -> bool {
        self.level.key != "normal"
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct Inspected {
    pub app: Option<App>,
    pub permissions: Permissions,
}

#[derive(Deserialize)]
pub struct Icon {
    #[serde(rename = "type")]
    pub kind: String,
    pub data: String,
}

#[derive(Deserialize)]
struct Spoken {
    min: u32,
    max: u32,
}

#[derive(Deserialize)]
struct Version {
    json: Spoken,
    #[serde(default)]
    how_to_update: String,
}

#[derive(Deserialize)]
struct Envelope<T> {
    panpak_json: u32,
    data: Option<T>,
    error: Option<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    text: String,
    #[serde(default)]
    technical: String,
}

/// Why there is nothing to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// There is no `panpak` to ask.
    Missing,
    /// It does not speak this version of the contract. With the line that says how it is updated, when it knows.
    Old(String),
    /// It took too long, or it ended before it could answer.
    Silent { details: String },
    /// It answered with an error, in the words for the person.
    Said { text: String, details: String },
}

/// What `panpak` wrote, read as the document of `T`.
fn read<T: for<'a> Deserialize<'a>>(out: &[u8]) -> Result<T, Trouble> {
    let old = || Trouble::Old(String::new());
    let doc: Envelope<T> = serde_json::from_slice(out).map_err(|_| old())?;
    match (doc.data, doc.error) {
        _ if doc.panpak_json != CONTRACT => Err(old()),
        (Some(d), None) => Ok(d),
        (_, Some(e)) => Err(Trouble::Said {
            text: e.text,
            details: e.technical,
        }),
        (None, None) => Err(old()),
    }
}

/// The `panpak` that the window asks.
#[derive(Clone)]
pub struct Panpak {
    pub program: PathBuf,
    pub patience: Duration,
}

impl Panpak {
    /// `PANPAK_BIN`, for the tests and until the window has a package; else the one of the `PATH`.
    pub fn of_this_computer() -> Panpak {
        Panpak {
            program: std::env::var_os("PANPAK_BIN").map_or("panpak".into(), PathBuf::from),
            patience: PATIENCE,
        }
    }

    /// Runs `panpak` with these arguments, each apart, never through a shell, and gives what it wrote on standard output. It waits, so it is never called from the
    /// thread of the window.
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, Trouble> {
        let mut child = Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| Trouble::Missing)?;
        // Each stream in a thread of its own: a full pipe would stop the program, and one that is held open would stop the window.
        let reader = |stream: Option<Box<dyn Read + Send>>| {
            let (send, receive) = mpsc::channel();
            std::thread::spawn(move || {
                let mut all = Vec::new();
                if let Some(mut s) = stream {
                    let _ = s.read_to_end(&mut all);
                }
                let _ = send.send(all);
            });
            receive
        };
        let out = reader(child.stdout.take().map(|s| Box::new(s) as _));
        let err = reader(child.stderr.take().map(|s| Box::new(s) as _));
        let answer = out.recv_timeout(self.patience);
        if answer.is_err() {
            let _ = child.kill();
        }
        let ended = child.wait();
        let how = match (&answer, &ended) {
            (Err(_), _) => format!("no answer in {} s", self.patience.as_secs_f32()),
            (_, Ok(s)) if s.signal().is_some() => s.to_string(),
            (Ok(out), _) => return Ok(out.clone()),
        };
        let said = err.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
        let said = String::from_utf8_lossy(&said);
        let tail: Vec<char> = said.trim_end().chars().rev().take(DETAILS).collect();
        let tail: String = tail.into_iter().rev().collect();
        Err(Trouble::Silent {
            details: format!("panpak {}: {how}\n{tail}", args.join(" "))
                .trim_end()
                .to_string(),
        })
    }

    fn ask<T: for<'a> Deserialize<'a>>(&self, command: &str, args: &[&str]) -> Result<T, Trouble> {
        read(&self.run(&[&[command, "--json=1"], args].concat())?)
    }

    /// Whether this `panpak` speaks the contract of the window. The form of this one document never changes, so the number in front is not looked at.
    fn speaks(&self) -> Result<(), Trouble> {
        let out = self.run(&["version", "--json"])?;
        let v = serde_json::from_slice::<Envelope<Version>>(&out)
            .ok()
            .and_then(|e| e.data);
        match v {
            Some(v) if (v.json.min..=v.json.max).contains(&CONTRACT) => Ok(()),
            v => Err(Trouble::Old(v.map(|v| v.how_to_update).unwrap_or_default())),
        }
    }

    /// Everything the first page shows.
    pub fn list(&self) -> Result<List, Trouble> {
        self.speaks()?;
        self.ask("list", &[])
    }

    pub fn inspect(&self, id: &str) -> Result<Inspected, Trouble> {
        self.ask("inspect", &[id])
    }

    pub fn icon(&self, id: &str) -> Option<Icon> {
        self.ask("icon", &[id]).ok()
    }
}

/// The folder of the examples of the contract, for the tests.
#[cfg(test)]
pub fn examples() -> PathBuf {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../conformance/json").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn example(name: &str) -> Vec<u8> {
        std::fs::read(examples().join(format!("{name}.json"))).unwrap()
    }

    #[test]
    fn the_examples_of_the_contract_are_read() {
        let l: List = read(&example("list-it")).unwrap();
        assert_eq!(l.apps.len(), 1);
        assert_eq!(l.apps[0].version_text, "Versione 1.0");
        let i: Inspected = read(&example("inspect-app")).unwrap();
        assert!(i.app.is_some() && !i.permissions.can.is_empty());
        let i: Inspected = read(&example("inspect-file")).unwrap();
        assert!(i.app.is_none());
        let i: Icon = read(&example("icon")).unwrap();
        assert_eq!(i.kind, "image/svg+xml");
    }

    /// The example is of a package that asks for a lot (panpak/tests/json.rs): what asks for attention has a name, and a long explanation has the words of its link.
    #[test]
    fn a_permission_has_all_its_words() {
        let i: Inspected = read(&example("inspect-permissions")).unwrap();
        assert!(i.permissions.can.len() > 12);
        for r in &i.permissions.can {
            assert!(!r.text.is_empty() && !r.icon.is_empty());
            assert_eq!(r.attention(), !r.title.is_empty(), "{}", r.text);
            assert!(!r.attention() || r.detail.is_empty() == r.more.is_empty());
        }
    }

    #[test]
    fn an_error_is_what_panpak_says_and_another_version_is_an_old_one() {
        assert!(matches!(
            read::<List>(&example("error-not-installed")),
            Err(Trouble::Said { text, details }) if text.contains("not installed") && details.starts_with("PANPAK-E2004")
        ));
        for old in [&example("error-version")[..], b"panpak 0.0", b""] {
            assert_eq!(read::<List>(old).unwrap_err(), Trouble::Old(String::new()));
        }
    }

    fn script(name: &str, text: &str) -> Panpak {
        let p = std::env::temp_dir().join(format!("panpak-gui-{}-{name}", std::process::id()));
        std::fs::write(&p, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        Panpak {
            program: p,
            patience: Duration::from_secs(1),
        }
    }

    #[test]
    fn each_trouble_is_told_apart() {
        let silent = |t: Trouble, what: &str| matches!(&t, Trouble::Silent { details } if details.contains(what));
        let none = Panpak {
            program: "/nowhere/panpak".into(),
            patience: PATIENCE,
        };
        assert_eq!(none.list().unwrap_err(), Trouble::Missing);
        // It holds its output open and writes no more: the window does not wait for it, nor for what it started.
        let p = script("slow", "echo working >&2; sleep 60 & sleep 60");
        let t = p.list().unwrap_err();
        assert!(silent(t.clone(), "no answer in 1 s"), "{t:?}");
        let p = script("killed", "echo 'went wrong' >&2; kill -9 $$");
        assert!(silent(p.list().unwrap_err(), "went wrong"));
        // From before the contract: no document.
        let p = script("before", "echo 'unknown option' >&2; exit 1");
        assert_eq!(p.list().unwrap_err(), Trouble::Old(String::new()));
        // Of a later one: the document of `version` is read whatever the number in front.
        let p = script(
            "later",
            r#"echo '{"panpak_json":9,"panpak":"9","lang":"en","data":{"json":{"min":8,"max":9},"features":[],"how_to_update":"This way."}}'"#,
        );
        assert_eq!(p.list().unwrap_err(), Trouble::Old("This way.".into()));
    }
}
