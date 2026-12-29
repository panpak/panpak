// SPDX-License-Identifier: MIT OR Apache-2.0
//! The documents that a front end shows as they are (docs/JSON.md): the list of the apps and one app. Every sentence about an app is made here, in the language of
//! the person: a front end puts no sentence together and gives no meaning to a key.
use crate::json::{own_text, third_party};
use crate::*;
use panpak_core::i18n::{fill, tr, trn};
use panpak_core::messages as m;
use panpak_core::permissions as perms;
use serde::Serialize;

/// A word that never changes, and what it means for the person.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Keyed {
    pub key: &'static str,
    pub text: String,
}

pub fn keyed(key: &'static str, text: impl Into<String>) -> Keyed {
    Keyed {
        key,
        text: text.into(),
    }
}

/// How much of the protection of Panpak this computer gives to the apps.
#[derive(Serialize, Debug, PartialEq)]
pub struct Protection {
    pub key: &'static str,
    pub title: String,
    pub text: String,
}

fn protection(enf: perms::Enforced) -> Protection {
    let (key, title, text) = match enf.limit() {
        perms::SystemLimit::None => ("full", m::FRONT_PROTECTED, m::FRONT_PROTECTED_TEXT),
        perms::SystemLimit::FewerProtections => (
            "partial",
            m::FRONT_LESS_PROTECTED,
            m::FRONT_LESS_PROTECTED_TEXT,
        ),
        perms::SystemLimit::NoView | perms::SystemLimit::AppsDoNotStart => (
            "none",
            m::FRONT_LESS_PROTECTED,
            m::FRONT_LESS_PROTECTED_TEXT,
        ),
    };
    Protection {
        key,
        title: tr(title).into_owned(),
        text: tr(text).into_owned(),
    }
}

/// A command of the contract that the front end runs when the person presses the button: a command of a closed list and one app id, never an option.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Action {
    pub label: String,
    pub run: [String; 2],
}

fn action(label: String, command: &str, id: &str) -> Action {
    Action {
        label,
        run: [command.to_string(), id.to_string()],
    }
}

/// Something that waits for an answer of the person ("Serve una tua risposta").
#[derive(Serialize, Debug, PartialEq)]
pub struct Waiting {
    pub kind: &'static str,
    pub text: String,
    pub actions: Vec<Action>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Updates {
    /// `author`: the address is of the package. The front end shows `host` as it is.
    pub source: String,
    pub host: Option<String>,
    pub state: &'static str,
    /// How this app is updated, in a sentence.
    pub text: String,
    /// The version that is ready and waits only for a start of the app.
    pub ready: Option<String>,
}

/// An installed app.
#[derive(Serialize, Debug)]
pub struct App {
    pub id: String,
    pub name: String,
    pub version: String,
    pub version_text: String,
    /// Whether the app has a window (the others are programs of the terminal).
    pub window: bool,
    /// `ok`, `incomplete`, `data-only`.
    pub status: &'static str,
    pub problems: Vec<String>,
    /// What to show under the name, in this order; empty for an app with nothing to say.
    pub lines: Vec<Keyed>,
    pub updates: Updates,
    pub previous: Option<Previous>,
    /// Whether the app may start the programs that it wrote: `off` or `on` (the choice of the person, for a converted app), `package` (it asks for it).
    pub own_programs: Option<&'static str>,
    pub waiting: Vec<Waiting>,
    /// When the daily check last came to the end of the files of the app (seconds since 1970).
    pub verified: Option<u64>,
    pub menu_hidden: bool,
    pub converted: bool,
    /// In protected mode: whether the person turned the internet back on (`panpak protected --json` has the rest).
    pub protected: Option<ProtectedMode>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct ProtectedMode {
    pub internet_back_on: bool,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Previous {
    pub version: String,
    pub text: String,
    pub action: Action,
}

/// What an app does for its updates, from what the store knows. Pure, for the tests.
#[derive(Clone, Copy)]
struct Known<'a> {
    host: Option<&'a str>,
    checks_on: bool,
    checked: bool,
    failing: bool,
    needs_newer: bool,
    /// The app is in protected mode: its author said that this version has a serious problem, so it is never "up to date".
    protected: bool,
    /// The signed record of the installed version, and what the store trusts for the app, were read. Else nothing is known of the version, nor whether it is in protected mode.
    readable: bool,
    /// A newer version than the installed one was seen on this computer (the person went back, for example).
    older: bool,
    /// The staged version, and whether it waits for the person.
    staged: Option<(&'a str, bool)>,
}

fn updates(k: &Known, source: &str) -> Updates {
    let (state, text) = match (k.host, k.staged) {
        (_, Some((v, false))) => (
            "ready",
            fill(
                &tr(m::for_version(m::FRONT_UPDATE_READY, v)),
                &[("version", v.to_string())],
            ),
        ),
        (_, Some((_, true))) => ("waits_for_you", tr(m::FRONT_UPDATE_ASKS).into_owned()),
        (None, None) => ("none", tr(m::FRONT_UPDATES_BY_HAND).into_owned()),
        (Some(_), None) if !k.checks_on => ("off", tr(m::FRONT_UPDATES_OFF).into_owned()),
        (Some(_), None) if !k.checked => ("not_checked", tr(m::FRONT_UPDATES_NOT_YET).into_owned()),
        (Some(_), None) => (
            if k.needs_newer {
                "needs_newer_panpak"
            } else if k.failing || k.protected || !k.readable {
                "unknown"
            } else if k.older {
                "older"
            } else {
                "current"
            },
            tr(m::FRONT_UPDATES_BY_ITSELF).into_owned(),
        ),
    };
    Updates {
        source: source.to_string(),
        host: k.host.map(str::to_string),
        state,
        text,
        ready: k.staged.filter(|s| !s.1).map(|s| s.0.to_string()),
    }
}

/// What the list says of the updates of an app that has nothing more serious to say.
fn update_line(state: &str) -> Option<Keyed> {
    match state {
        "current" => Some(keyed("current", tr(m::FRONT_CURRENT))),
        // Panpak has no way to know whether there is a newer version.
        "none" => Some(keyed("by_hand", tr(m::FRONT_YOURSELF))),
        _ => None,
    }
}

/// The version that `panpak rollback` would bring back, by the rules of the command, when it is an earlier one than `installed` (after a rollback the command goes
/// forward again, which is not what the sentence says). None while the app has two keys (a change of the key that is not complete).
fn previous(store: &Path, appdir: &Path, id: &str, installed: u64) -> Option<Previous> {
    if panpak_core::trust::read(appdir)?.roots.len() > 1 {
        return None;
    }
    let back = rollback_target(store, appdir, id).ok()?;
    if back.revision >= installed {
        return None;
    }
    let version = third_party(&back.version);
    let vals = [("version", version.clone())];
    Some(Previous {
        text: fill(&tr(m::for_version(m::FRONT_PREVIOUS, &version)), &vals),
        action: action(
            fill(&tr(m::for_version(m::FRONT_GO_BACK, &version)), &vals),
            "rollback",
            id,
        ),
        version,
    })
}

fn waiting(
    id: &str,
    name: &str,
    staged_asks: Option<&str>,
    does_not_start: bool,
    protected_ready: bool,
    back: Option<&Previous>,
) -> Vec<Waiting> {
    let named = |t: &'static str, v: &str| {
        fill(
            &tr(t),
            &[("name", name.to_string()), ("version", v.to_string())],
        )
    };
    let mut out = Vec::new();
    if does_not_start {
        let mut actions: Vec<Action> = back.map(|b| b.action.clone()).into_iter().collect();
        actions.push(action(tr(m::NO_START_TRY_AGAIN).into_owned(), "start", id));
        out.push(Waiting {
            kind: "does_not_start",
            text: named(m::NO_START_TITLE, ""),
            actions,
        });
    }
    if let Some(v) = staged_asks {
        out.push(Waiting {
            kind: "new_permissions",
            text: named(m::for_version(m::FRONT_NEW_PERMISSIONS, v), v),
            actions: vec![action(tr(m::FRONT_SEE).into_owned(), "update", id)],
        });
    } else if protected_ready {
        out.push(Waiting {
            kind: "protected",
            text: named(m::FRONT_PROTECTED_UPDATE, ""),
            actions: vec![action(tr(m::UPDATE_NOW).into_owned(), "update", id)],
        });
    }
    out
}

/// The name of an app for the person. One of which nothing is left to see is no name: then it is the id.
fn shown_name(name: Option<&str>, id: &str) -> String {
    let name = third_party(name.unwrap_or_default());
    if name.trim().is_empty() {
        id.to_string()
    } else {
        name
    }
}

/// The document of an installed app; `None` when no version of it is installed (only its data are there, or its folder is damaged).
fn app(f: &remove::Facts, checks_on: bool) -> App {
    let store = store_dir().unwrap_or_default();
    let appdir = store.join("apps").join(&f.id);
    let current = panpak_core::durable::resolve_link(&appdir.join("current")).ok();
    let opened = current
        .as_ref()
        .and_then(|c| panpak_core::record::open_verified(c).ok());
    let man = opened.as_ref().map(|o| &o.manifest);
    let bg = panpak_core::bgstate::read(&appdir);
    let name = shown_name(f.name.as_deref(), &f.id);
    // A version that `convert` made from the time says nothing to the person, and is never shown.
    let unknown = man.is_some_and(panpak_core::version_is_made);
    let version = if unknown {
        String::new()
    } else {
        third_party(f.version.as_deref().unwrap_or_default())
    };
    let gone = f.status() == "data-only";
    // By the rule of protected mode: a staged version that is still below the floor does not end it, and would be refused.
    let ends_mode = f.protected.is_some()
        && protected::status_of(&f.id)
            .ok()
            .flatten()
            .is_some_and(|s| s.update.is_some());
    let staged = f
        .pending
        .as_ref()
        // With a record that cannot be read nothing is applied.
        .filter(|_| man.is_some() && (f.protected.is_none() || ends_mode))
        .map(|(v, waits)| (third_party(v), *waits && !f.pending_accepted));
    let installed = man
        .and_then(|m| m.release.as_ref())
        .map_or(0, |r| r.revision);
    let trust = panpak_core::trust::read_known(&appdir).ok().flatten();
    let seen = trust.as_ref().map_or(0, |t| t.seen_revision);
    let converted = man.is_some_and(|m| m.origin.is_some());
    let host = f.updates_host.as_deref().map(third_party);
    let mut up = updates(
        &Known {
            host: host.as_deref(),
            checks_on,
            checked: bg.last_check > 0,
            failing: bg.failures > 0,
            needs_newer: bg.needs_newer_now(),
            protected: f.protected.is_some(),
            readable: man.is_some() && trust.is_some(),
            older: installed < seen,
            staged: staged.as_ref().map(|(v, w)| (v.as_str(), *w)),
        },
        &f.updates_source,
    );
    let back = previous(&store, &appdir, &f.id, installed);
    let root = current
        .as_ref()
        .and_then(|c| c.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let does_not_start =
        fs::read_to_string(appdir.join(panpak_core::starts::PENDING)).is_ok_and(|t| {
            t.lines()
                .any(|l| l.strip_prefix("root=") == Some(root.as_str()))
        });
    let mut lines = Vec::new();
    if does_not_start {
        lines.push(keyed("does_not_start", tr(m::FRONT_DOES_NOT_START)));
    }
    if let Some(back_on) = f.protected {
        let reach = protected::reach_of(&appdir);
        lines.push(match (reach, back_on) {
            (protected::Reach::Kept, false) => {
                keyed("protected", tr(m::FRONT_PROTECTED_MODE_NO_INTERNET))
            }
            _ => keyed("protected", tr(m::FRONT_PROTECTED_MODE)),
        });
    }
    if gone {
        // Only the data of an app that was removed: there is nothing to update and no version.
        up.text.clear();
    } else if lines.is_empty() {
        lines.extend(update_line(up.state));
    }
    let vals = [("version", version.clone())];
    let version_text = if unknown {
        tr(m::FRONT_VERSION_UNKNOWN).into_owned()
    } else if version.is_empty() {
        String::new()
    } else {
        fill(
            &tr(if up.state == "current" {
                m::FRONT_VERSION_CURRENT
            } else {
                m::FRONT_VERSION
            }),
            &vals,
        )
    };
    let own_programs = man.as_ref().and_then(|x| {
        let asked = (x.permissions.as_ref()).is_some_and(|p| p.exec_written == Some(true));
        let on = panpak_core::release::is_chosen(&appdir, panpak_core::release::OWN_PROGRAMS);
        match (asked, converted, on) {
            (true, _, _) => Some("package"),
            (_, true, true) => Some("on"),
            (_, true, false) => Some("off"),
            _ => None,
        }
    });
    let waiting = waiting(
        &f.id,
        &name,
        staged.as_ref().filter(|s| s.1).map(|s| s.0.as_str()),
        does_not_start,
        // Said yes already: the next start applies it.
        ends_mode && !f.pending_accepted,
        back.as_ref(),
    );
    App {
        waiting,
        id: f.id.clone(),
        name,
        version,
        version_text,
        window: man.is_some_and(panpak_core::release::is_graphical),
        status: f.status(),
        problems: f.problems.iter().map(|p| own_text(p)).collect(),
        lines,
        updates: up,
        previous: back,
        own_programs,
        verified: f.last_round,
        menu_hidden: f.menu_hidden,
        converted,
        protected: f
            .protected
            .map(|internet_back_on| ProtectedMode { internet_back_on }),
    }
}

/// `panpak list --json`.
pub fn list(facts: &[remove::Facts]) -> Result<()> {
    #[derive(Serialize)]
    struct List {
        summary: String,
        waiting: usize,
        protection: Protection,
        apps: Vec<App>,
    }
    let enf = perms::Enforced::detect();
    let checks_on = panpak_core::config::load().updates;
    let mut apps: Vec<App> = facts.iter().map(|f| app(f, checks_on)).collect();
    apps.sort_by_cached_key(|a| (a.name.to_lowercase(), a.id.clone()));
    let n = apps.iter().filter(|a| a.status != "data-only").count() as u64;
    json::print(List {
        summary: fill(
            &trn(m::FRONT_APPS_ONE, m::FRONT_APPS_MANY, n),
            &[("n", n.to_string())],
        ),
        waiting: apps.iter().filter(|a| !a.waiting.is_empty()).count(),
        protection: protection(enf),
        apps,
    })
}

/// A permission, as a row of the window.
#[derive(Serialize)]
pub struct Row {
    id: &'static str,
    level: Keyed,
    icon: &'static str,
    subjects: Vec<String>,
    /// A name in few words, for a row that asks for attention; else empty.
    title: String,
    text: String,
    /// The long explanation, and the words of the link that opens it.
    detail: String,
    more: String,
}

#[derive(Serialize)]
pub struct Permissions {
    /// The protection of the app on this computer: the row "Protection".
    protection: panpak_core::protection::State,
    can: Vec<Row>,
    cannot: Vec<String>,
    /// What the list of what the app cannot do is true for.
    note: String,
}

pub fn permissions(
    man: &Manifest,
    items: &[perms::Item],
    enf: perms::Enforced,
    protection: panpak_core::protection::State,
    full: bool,
) -> Permissions {
    let lang = panpak_core::i18n::current();
    // Nothing is out of the reach of an app that has full access.
    let cannot = if full {
        Vec::new()
    } else {
        perms::cannot(lang, man, enf)
    };
    Permissions {
        protection,
        can: perms::short_rows(
            lang,
            items,
            panpak_core::release::is_graphical(man),
            perms::sound_of(man, enf),
        )
        .iter()
        .map(|i| Row {
            id: i.id,
            level: keyed(i.level.key(), i.level.word(lang)),
            icon: i.icon,
            subjects: i.subjects.iter().map(|s| third_party(s)).collect(),
            title: i.title.clone(),
            text: own_text(&i.text),
            detail: own_text(&i.detail),
            more: i.more.clone(),
        })
        .collect(),
        note: if cannot.is_empty() {
            String::new()
        } else {
            tr(if enf.limit() == perms::SystemLimit::None {
                m::FRONT_CANNOT_HERE
            } else {
                m::FRONT_CANNOT_LESS
            })
            .into_owned()
        },
        cannot,
    }
}

/// The installed app `id`, for `panpak inspect --json <id>`.
pub fn one(id: &str) -> Result<Option<App>> {
    let checks_on = panpak_core::config::load().updates;
    Ok(remove::facts_of(id)?.map(|f| app(&f, checks_on)))
}

/// `panpak icon --json <id>`: the picture that the menu shows for an app. Its PNG, with the check that every icon passes before it reaches a program of the desktop
/// (`panpak_icon::check`); without one that passes, the icon with its initial, made here (`panpak_core::initial`): an SVG is never read from a file or from a package.
/// The bytes and not a path: a front end that is isolated does not see the store.
pub fn icon(id: &str) -> Result<()> {
    use std::io::Read;
    #[derive(Serialize)]
    struct Icon {
        #[serde(rename = "type")]
        kind: &'static str,
        data: String,
    }
    panpak_core::validate_app_id(id)?;
    let store = store_dir()?;
    let appdir = store.join("apps").join(id);
    ensure_code!(appdir.is_dir(), ErrorCode::E2004, "{id} is not installed");
    let mut png = Vec::new();
    let read = File::open(dsk::icon_link(&store, id)).and_then(|f| {
        f.take(panpak_icon::MAX_FILE as u64 + 1)
            .read_to_end(&mut png)
    });
    if read.is_ok() && panpak_icon::check(&png).is_ok() {
        return json::print(Icon {
            kind: "image/png",
            data: base64(&png),
        });
    }
    // An app that is not whole has a picture too: without a record that can be read, the initial of its id.
    let name = panpak_core::durable::resolve_link(&appdir.join("current"))
        .ok()
        .and_then(|c| panpak_core::record::open_verified(&c).ok())
        .map(|o| o.manifest.app.name)
        .unwrap_or_default();
    json::print(Icon {
        kind: "image/svg+xml",
        data: base64(panpak_core::initial::svg(&name, id).as_bytes()),
    })
}

fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `panpak start --json <id>`: what the launcher of the app does, without the launcher (another file may have taken its place in `~/.local/bin`). The app goes on when
/// the front end is closed. The front end never runs a file by itself.
pub fn start(id: &str) -> Result<()> {
    #[derive(Serialize)]
    struct Started {
        started: bool,
    }
    panpak_core::validate_app_id(id)?;
    let store = store_dir()?;
    let current = store.join("apps").join(id).join("current");
    ensure_code!(current.exists(), ErrorCode::E2004, "{id} is not installed");
    let stub = dsk::stable_stub(&store);
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(&stub);
    cmd.arg("run")
        .arg(&current)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .current_dir(dirs::home_dir().context("no home dir")?);
    // SAFETY: both calls are async-signal-safe. No descriptor of the front end goes to the app: only the three standard ones, which lead to /dev/null.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
        .with_context(|| format!("start {id} with {}", stub.display()))?;
    json::print(Started { started: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_always_has_a_name() {
        let shown = |n| shown_name(n, "org.x.app");
        assert_eq!(shown(Some("Krita\u{202e}")), "Krita");
        for none in [
            None,
            Some(""),
            Some("\u{200b}\u{2060}"),
            Some(" \u{200b}\t"),
        ] {
            assert_eq!(shown(none), "org.x.app");
        }
    }

    #[test]
    fn base64_of_the_standard() {
        for (a, b) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(a.as_bytes()), b);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn what_an_app_does_for_its_updates() {
        let k = Known {
            host: Some("example.org"),
            checks_on: true,
            checked: true,
            failing: false,
            needs_newer: false,
            protected: false,
            readable: true,
            older: false,
            staged: None,
        };
        assert_eq!(updates(&k, "author").state, "current");
        for (doubt, state) in [
            (
                Known {
                    readable: false,
                    ..k
                },
                "unknown",
            ),
            (Known { older: true, ..k }, "older"),
        ] {
            assert_eq!(updates(&doubt, "author").state, state);
        }
        assert_eq!(
            updates(
                &Known {
                    checked: false,
                    ..k
                },
                "author"
            )
            .state,
            "not_checked"
        );
        assert_eq!(
            updates(&Known { failing: true, ..k }, "author").state,
            "unknown"
        );
        assert_eq!(
            updates(
                &Known {
                    checks_on: false,
                    ..k
                },
                "author"
            )
            .state,
            "off"
        );
        assert_eq!(
            updates(
                &Known {
                    needs_newer: true,
                    ..k
                },
                "author"
            )
            .state,
            "needs_newer_panpak"
        );
        assert_eq!(updates(&Known { host: None, ..k }, "author").state, "none");
        let line = |state| update_line(state).map(|l| l.key);
        assert_eq!(line("none"), Some("by_hand"));
        assert_eq!(line("current"), Some("current"));
        for quiet in ["not_checked", "off", "unknown", "ready", "waits_for_you"] {
            assert_eq!(line(quiet), None, "{quiet}");
        }
        assert_eq!(
            updates(
                &Known {
                    protected: true,
                    ..k
                },
                "author"
            )
            .state,
            "unknown"
        );
        let ready = updates(
            &Known {
                staged: Some(("2", false)),
                ..k
            },
            "author",
        );
        assert_eq!((ready.state, ready.ready.as_deref()), ("ready", Some("2")));
        let asks = updates(
            &Known {
                staged: Some(("2", true)),
                ..k
            },
            "author",
        );
        assert_eq!((asks.state, asks.ready), ("waits_for_you", None));
    }
}
