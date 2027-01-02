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
    let (key, title) = match enf.limit() {
        perms::SystemLimit::None => ("full", m::FRONT_PROTECTED),
        perms::SystemLimit::FewerProtections => ("partial", m::FRONT_LESS_PROTECTED),
        perms::SystemLimit::NoView | perms::SystemLimit::AppsDoNotStart => {
            ("none", m::FRONT_NOT_PROTECTED)
        }
    };
    Protection {
        key,
        title: tr(title).into_owned(),
        text: String::new(),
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
    /// What `update` takes so that only that version enters.
    pub offer: Option<String>,
    /// There is something to press: no copy of the app is open, or the version would not start by itself the next time.
    pub now: bool,
    /// Why this version has to be updated (protected mode), when nothing but the update is needed; else empty.
    pub why: String,
    /// The last check found a package that is not of the author, or does not continue this version.
    pub refused: Option<Refused>,
    /// The address or the key changed since the app was installed here, in sentences.
    pub changes: Vec<Keyed>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Refused {
    pub code: String,
    /// Seconds since 1970.
    pub date: u64,
    #[serde(flatten)]
    pub said: Explained,
    /// The reason alone, and the sentence of `detail` that says that there is nothing to do.
    pub why: String,
    pub calm: String,
}

/// Why an update did not enter, in the words of the person.
#[derive(Serialize, Debug, PartialEq)]
pub struct Explained {
    pub title: String,
    pub text: String,
    pub detail: String,
}

/// What something takes on the disk.
#[derive(Serialize, Debug, PartialEq)]
pub struct Size {
    pub bytes: u64,
    pub text: String,
}

fn size(bytes: u64) -> Size {
    const MB: u64 = 1_000_000;
    let text = if bytes < 1000 * MB {
        let n = bytes.div_ceil(MB).to_string();
        fill(&tr(m::SIZE_MB), &[("n", n)])
    } else {
        let tenths = bytes / (100 * MB);
        let parts = [
            ("n", (tenths / 10).to_string()),
            ("tenth", (tenths % 10).to_string()),
        ];
        fill(&tr(m::SIZE_GB), &parts)
    };
    Size { bytes, text }
}

/// What an app takes: its own files (some may be shared with other apps), its settings and data, and what it can make again.
#[derive(Serialize, Debug, PartialEq)]
pub struct Sizes {
    pub app: Size,
    pub data: Size,
    pub cache: Size,
}

/// Who made an app, as far as Panpak knows, and where its new versions come from (empty for none).
#[derive(Serialize, Debug, PartialEq)]
pub struct Made {
    pub text: String,
    pub from: String,
}

/// The full access that the person gave to an app: its page says it first.
#[derive(Serialize, Debug, PartialEq)]
pub struct FullAccess {
    pub title: String,
    pub text: String,
    /// What changes when the person takes it back.
    pub without: String,
}

/// The first desktop files of a folder, a few.
fn desktop_files(names: &[std::ffi::OsString]) -> Vec<&Path> {
    (names.iter().map(Path::new))
        .filter(|n| n.extension().is_some_and(|e| e == "desktop"))
        .take(8)
        .collect()
}

/// Whether the tree `root` is of a terminal, by the desktop file that an AppImage has at its root. `false` when it cannot be read. The files are of the package:
/// a few are read, and the start of each.
fn is_terminal(trees: &Path, root: &str) -> bool {
    use std::io::Read;
    let Ok(tree) = panpak_core::treefs::Tree::open(&trees.join(root)) else {
        return false;
    };
    let names = tree.read_dir_at_most(Path::new("."), 10_000);
    let names = names.ok().flatten().unwrap_or_default();
    desktop_files(&names).into_iter().any(|n| {
        let mut text = Vec::new();
        tree.open_regular(n)
            .and_then(|f| f.take(64 << 10).read_to_end(&mut text))
            .is_ok()
            && String::from_utf8_lossy(&text)
                .lines()
                .filter_map(|l| l.strip_prefix("Categories="))
                .any(|c| crate::webengine::says(c, "").terminal)
    })
}

/// `tree`: the name of the tree of the installed version.
fn full_access(man: Option<&Manifest>, id: &str, name: &str, tree: &str) -> Option<FullAccess> {
    use panpak_core::fullaccess;
    let man = man.filter(|m| fullaccess::asks(m))?;
    crate::full_access_since(id)?;
    // `convert` gives this value to terminals; the author of a package, and who converts with a file of permissions, may give it to any app.
    let terminal = man.origin.is_some()
        && !fullaccess::on_request(man)
        && store_dir().is_ok_and(|s| is_terminal(&s.join("trees"), tree));
    let (title, text) = if terminal {
        (m::FULL_ACCESS_TERMINAL, m::FULL_ACCESS_TERMINAL_WHY)
    } else {
        (m::FULL_ACCESS_APP, m::FULL_ACCESS_APP_WHY)
    };
    Some(FullAccess {
        title: tr(title).into_owned(),
        text: tr(text).into_owned(),
        without: fill(&tr(m::FULL_ACCESS_WITHOUT), &[("name", name.to_string())]),
    })
}

/// An installed app.
#[derive(Serialize, Debug)]
pub struct App {
    pub id: String,
    pub name: String,
    /// What tells the app from another installed one with the same name, in words; none when no other has it.
    pub apart: Option<String>,
    pub version: String,
    pub version_text: String,
    /// Whether the app has a window (the others are programs of the terminal).
    pub window: bool,
    /// `ok`, `incomplete`, `data-only`.
    pub status: &'static str,
    pub problems: Vec<String>,
    /// What to show under the name, in this order; empty for an app with nothing to say.
    pub lines: Vec<Keyed>,
    /// For an app that is open and asked for sound without getting it, what to say in its page.
    pub sound: Option<String>,
    pub updates: Updates,
    pub made: Made,
    pub full_access: Option<FullAccess>,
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
        offer: None,
        now: false,
        why: String::new(),
        refused: None,
        changes: Vec::new(),
    }
}

/// The sentences about an update that did not enter; `None` for a trouble that is not of the update itself. `new` and `now` are versions, empty when they are not known.
fn why_not(class: &str, name: &str, new: &str, now: &str) -> Option<Explained> {
    let vals = [
        ("name", name.to_string()),
        ("version", new.to_string()),
        ("now", now.to_string()),
    ];
    let text = match class {
        "trust" => m::REFUSED_TRUST,
        "version" => m::REFUSED_VERSION,
        _ => return None,
    };
    Some(Explained {
        title: fill(&tr(m::for_version(m::REFUSED_TITLE, new)), &vals),
        text: fill(&tr(m::for_version(text, now)), &vals),
        detail: format!(
            "{}\n\n{} {}",
            tr(m::REFUSED_CAUSE),
            tr(m::REFUSED_CALM),
            tr(m::REFUSED_GO_ON)
        ),
    })
}

/// What the store remembers of the last refusal and of the changes of the author.
fn history(
    appdir: &Path,
    name: &str,
    now: &str,
    host: Option<&str>,
    bg: &panpak_core::bgstate::BgState,
) -> (Option<Refused>, Vec<Keyed>) {
    let class = panpak_core::refusal_of(&bg.refused_code).unwrap_or_default();
    let refused = why_not(class, name, "", now).map(|said| Refused {
        code: bg.refused_code.clone(),
        date: bg.refused_at,
        said,
        why: fill(
            &tr(if class == "trust" {
                m::REFUSED_NOT_SIGNED
            } else {
                m::REFUSED_NOT_NEXT
            }),
            &[("name", name.to_string())],
        ),
        calm: tr(m::REFUSED_CALM).into_owned(),
    });
    let mut changes = Vec::new();
    let date = |t| ("date", panpak_core::outside::local_date(t));
    if let Some(t) = panpak_core::trust::read_known(appdir).ok().flatten() {
        if let Some((when, before, _)) = t
            .host_changed
            // The note is in small letters, and the address is as the author wrote it.
            .filter(|(_, _, new)| host.is_some_and(|h| h.eq_ignore_ascii_case(new)))
        {
            let vals = [
                date(when),
                ("host", host.unwrap_or_default().to_string()),
                ("before", third_party(&before)),
            ];
            changes.push(keyed("host", fill(&tr(m::FRONT_HOST_CHANGED), &vals)));
        }
        if t.key_changed > 0 {
            let vals = [date(t.key_changed)];
            changes.push(keyed("key", fill(&tr(m::FRONT_KEY_CHANGED), &vals)));
        }
    }
    (refused, changes)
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

/// What a click enters: the staged version, when it is the one that is shown (`version`) and waits for no answer.
fn offer(appdir: &Path, version: &str) -> Option<String> {
    let offer = panpak_core::pending::versions(appdir)?;
    if panpak_core::pending::read_state(appdir)?.waits() {
        return None;
    }
    let staged = panpak_core::record::open_verified(&panpak_core::pending::staged_record(appdir)?);
    let same = panpak_core::version_said(&staged.ok()?.manifest) == version;
    // The daily job may have staged another one meanwhile.
    (same && panpak_core::pending::versions(appdir).as_ref() == Some(&offer)).then_some(offer)
}

/// Whether a copy of the app is open, asked without taking its lock.
fn copy_open(id: &str) -> bool {
    let space = store_dir().and_then(|s| panpak_core::owners::space_of_app(&s, id));
    match (std::env::var_os("XDG_RUNTIME_DIR"), space) {
        (Some(r), Ok(s)) => panpak_core::stalelocks::copies_open(Path::new(&r), &s),
        _ => true,
    }
}

/// What to say of an app that is open and asked for sound without getting it.
fn sound(id: &str) -> Option<String> {
    let space = store_dir().and_then(|s| panpak_core::owners::space_of_app(&s, id));
    let rt = std::env::var_os("XDG_RUNTIME_DIR")?;
    let text = panpak_core::soundserver::mute_text(Path::new(&rt), &space.ok()?)?;
    Some(tr(text).into_owned())
}

/// Whether an app in protected mode is really without the internet: Panpak can take it away, and the person did not turn it back on.
fn without_internet(reach: protected::Reach, back_on: bool) -> bool {
    !back_on && reach == protected::Reach::Kept
}

/// The version that is ready, for an app that is closed: `update` puts it in place.
fn ready_now(version: &str) -> String {
    fill(
        &tr(m::for_version(m::FRONT_UPDATE_NOW, version)),
        &[("version", version.to_string())],
    )
}

/// In protected mode, with the version that ends it ready and nothing to answer: the update is all that it takes, by a click (`now`) or by the next start. The sentence, and why.
/// A copy that was open before the mode keeps its internet, so nothing is said of it then.
fn must_update(name: &str, now: bool, open: bool, no_internet: bool) -> (String, String) {
    let text = if now {
        m::MUST_UPDATE
    } else {
        m::MUST_UPDATE_OPEN
    };
    let mut why = tr(m::MUST_UPDATE_WHY).into_owned();
    if !open && no_internet {
        why = format!(
            "{why} {}",
            fill(
                &tr(m::MUST_UPDATE_NO_INTERNET),
                &[("name", name.to_string())]
            )
        );
    }
    (tr(text).into_owned(), why)
}

fn waiting(
    id: &str,
    name: &str,
    staged_asks: Option<&str>,
    does_not_start: bool,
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
        .map(|(v, waits)| {
            // Against the version that is installed now: the person may have gone back to one that has less since it was staged.
            let more = panpak_core::pending::staged_record(&appdir)
                .and_then(|r| panpak_core::record::open_verified(&r).ok())
                .zip(man)
                .is_some_and(|(new, old)| {
                    !panpak_core::permissions::added(old, &new.manifest).is_empty()
                })
                || super::staged_opens_more_sockets(&appdir);
            (third_party(v), (*waits || more) && !f.pending_accepted)
        });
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
            failing: bg.failures > 0 || !bg.refused_code.is_empty(),
            needs_newer: bg.needs_newer_now(),
            protected: f.protected.is_some(),
            readable: man.is_some() && trust.is_some(),
            older: installed < seen,
            staged: staged.as_ref().map(|(v, w)| (v.as_str(), *w)),
        },
        &f.updates_source,
    );
    let mut open = false;
    if !gone {
        (up.refused, up.changes) = history(&appdir, &name, &version, host.as_deref(), &bg);
        // One that asks for more than this version waits for an answer, also when `pending-state` was written over another version.
        let enters = staged.as_ref().filter(|(_, asks)| !asks);
        up.offer = enters.and_then(|(v, _)| offer(&appdir, v));
        // With a copy open a version enters by itself at the next start, so there is nothing to click. One that was looked for by hand with the automatic updates off does not: the click
        // makes it one like any other, and the copy that is open is not touched.
        let by_hand = panpak_core::pending::read_state(&appdir)
            .is_some_and(|s| !s.waits() && !s.enters_by_itself(checks_on));
        open = copy_open(&f.id);
        up.now = up.offer.is_some() && (!open || by_hand);
        if let (true, Some(v)) = (up.now, &up.ready) {
            up.text = ready_now(v);
        }
    }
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
        let no_internet = without_internet(protected::reach_of(&appdir), back_on);
        if up.offer.is_some() {
            let (text, why) = must_update(&name, up.now, open, no_internet);
            lines.push(keyed("must_update", text));
            up.why = why;
        } else if no_internet {
            lines.push(keyed("protected", tr(m::FRONT_PROTECTED_MODE_NO_INTERNET)));
        } else {
            lines.push(keyed("protected", tr(m::FRONT_PROTECTED_MODE)));
        }
    }
    if gone {
        // Only the data of an app that was removed: there is nothing to update and no version.
        up.text.clear();
    } else if let (true, Some(r)) = (lines.is_empty(), &up.refused) {
        let trust = r.code.starts_with("PANPAK-E1");
        lines.push(keyed(
            "refused",
            tr(if trust {
                m::FRONT_REFUSED
            } else {
                m::FRONT_REFUSED_VERSION
            }),
        ));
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
            &tr(match up.state {
                "current" => m::FRONT_VERSION_CURRENT,
                "none" => m::FRONT_VERSION_BY_HAND,
                _ => m::FRONT_VERSION,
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
        back.as_ref(),
    );
    let domain = trust.as_ref().and_then(|t| t.confirmed.as_deref());
    let made = Made {
        text: match domain {
            _ if gone => String::new(),
            _ if converted => tr(m::MADE_APPIMAGE).into_owned(),
            Some(d) => fill(&tr(m::MADE_CONFIRMED), &[("domain", third_party(d))]),
            None => tr(m::MADE_NOT_CONFIRMED).into_owned(),
        },
        from: match up.host.as_deref().filter(|h| !h.is_empty() && !gone) {
            Some(h) => fill(&tr(m::MADE_FROM), &[("host", h.to_string())]),
            None => String::new(),
        },
    };
    let tree = opened.as_ref().map(|o| panpak_core::hex(&o.footer.root));
    let tree = tree.unwrap_or_default();
    // One sentence, when all that is wrong is that parts of it are not there; `panpak list` names them.
    let problems = if f.parts_missing > 0 && f.parts_missing == f.problems.len() {
        vec![fill(&tr(m::FRONT_PARTS_MISSING), &[("name", name.clone())])]
    } else {
        f.problems.iter().map(|p| own_text(p)).collect()
    };
    App {
        waiting,
        made,
        full_access: full_access(man, &f.id, &name, &tree),
        id: f.id.clone(),
        name,
        apart: None,
        version,
        version_text,
        window: man.is_some_and(panpak_core::release::is_graphical),
        status: f.status(),
        problems,
        lines,
        sound: sound(&f.id),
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
    let mut names = HashMap::new();
    for a in apps.iter().filter(|a| a.status != "data-only") {
        *names.entry(plain(&a.name)).or_insert(0) += 1;
    }
    for a in apps.iter_mut().filter(|a| a.status != "data-only") {
        // The rule of `inspect` and of the question, asked only where there may be another one: it reads the other apps.
        if names[&plain(&a.name)] > 1 {
            a.apart = apart(&a.id, &a.name);
        }
    }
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
    /// "Good to know": why the protection is limited, and X11. Empty for an app that opens without the protection.
    know: Vec<perms::Know>,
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
    installed: bool,
) -> Permissions {
    let lang = panpak_core::i18n::current();
    // Nothing is out of the reach of an app that has full access.
    let cannot = if full {
        Vec::new()
    } else {
        perms::cannot(lang, man, enf)
    };
    let opens_protected = !matches!(protection.key, "off" | "asks" | "does_not_open");
    let limited = protection.key == "limited";
    let mut know = if opens_protected {
        perms::know(lang, items, limited, perms::sound_of(man, enf))
    } else {
        Vec::new()
    };
    for k in &mut know {
        // The name of a file or a folder of the package can be in it. Each paragraph by itself.
        let lines: Vec<String> = k.detail.split("\n\n").map(own_text).collect();
        k.detail = lines.join("\n\n");
    }
    // On the page of an app its row does not say again that programs start outside the protection, when "Good to know" does. Before an install each row says all of it.
    let why = !installed || !know.iter().any(|k| k.says_outside);
    Permissions {
        know,
        protection,
        can: perms::short_rows(
            lang,
            items,
            panpak_core::release::is_graphical(man),
            perms::sound_of(man, enf),
            why,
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
    Ok(remove::facts_of(id, false)?.map(|f| {
        let mut a = app(&f, checks_on);
        if a.status != "data-only" {
            a.apart = apart(id, &a.name);
        }
        a
    }))
}

/// `panpak sizes --json <id>`: apart from `inspect`, since counting reads every folder of the app and the page of an app does not wait for it.
pub fn sizes(id: &str) -> Result<()> {
    panpak_core::validate_app_id(id)?;
    let f = remove::facts_of(id, true)?
        .ok_or_else(|| coded(ErrorCode::E2004, format!("{id} is not installed")))?;
    json::print(Sizes {
        app: size(f.package_bytes + f.tree_bytes),
        data: size(f.data_bytes.unwrap_or(0)),
        cache: size(f.cache_bytes.unwrap_or(0)),
    })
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
    json::last_chance_to_stop()?;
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
    // The lock of a start that the window of Panpak asked for goes on to the stub, which keeps it from the app.
    let given = panpak_core::window::start_lock_given();
    if !given {
        cmd.env_remove(panpak_core::window::START_LOCK);
    }
    let first = 3 + u32::from(given);
    // SAFETY: both calls are async-signal-safe. No other descriptor of the front end goes to the app: only the three standard ones, which lead to /dev/null.
    unsafe {
        cmd.pre_exec(move || {
            libc::setsid();
            if libc::syscall(
                libc::SYS_close_range,
                first,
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
    json::end("started", String::new());
    Ok(())
}

/// The app that an operation is about: its store folder, and its name as the person knows it.
struct About {
    appdir: PathBuf,
    /// The installed version when the operation began: what its link names.
    before: Option<PathBuf>,
    name: String,
}
static ABOUT: std::sync::OnceLock<About> = std::sync::OnceLock::new();

/// What an operation that failed did to the installed version.
#[derive(Clone, Copy, Debug, PartialEq)]
enum After {
    Same,
    /// Another version was already in its place.
    Changed,
    /// It was taken away.
    Gone,
}

fn link_of(appdir: &Path) -> Option<PathBuf> {
    fs::read_link(appdir.join("current")).ok()
}

fn manifest_of(appdir: &Path) -> Option<panpak_core::Manifest> {
    let current = panpak_core::durable::resolve_link(&appdir.join("current")).ok()?;
    Some(panpak_core::record::open_verified(&current).ok()?.manifest)
}

fn about(id: &str) -> Result<&'static About> {
    panpak_core::validate_app_id(id)?;
    let appdir = store_dir()?.join("apps").join(id);
    ensure_code!(appdir.is_dir(), ErrorCode::E2004, "{id} is not installed");
    let man = manifest_of(&appdir);
    Ok(ABOUT.get_or_init(|| About {
        before: link_of(&appdir),
        appdir,
        name: shown_name(man.as_ref().map(|m| m.app.name.as_str()), id),
    }))
}

/// What an operation does, and to which app: for the title of its error.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Update,
    GoBack,
    Remove,
}
static DOING: std::sync::OnceLock<(Doing, String)> = std::sync::OnceLock::new();

/// A title and a sentence for the error of an operation, in the language of the person; what the error says by itself stays in `technical`; and whether the operation had changed the app already, so that it is not simply tried again. `None` for a mistake of the front end.
pub fn explain(e: &anyhow::Error, class: &str) -> Option<(Explained, bool)> {
    let (doing, id) = DOING.get()?;
    let about = ABOUT.get();
    // The versions as they are now: a trouble may come after the change.
    let man = about.and_then(|a| manifest_of(&a.appdir));
    let now = (man.as_ref()).map_or(String::new(), |m| third_party(panpak_core::version_said(m)));
    let name = about.map_or(id.as_str(), |a| &a.name);
    let after = match about.map(|a| (&a.before, link_of(&a.appdir))) {
        Some((Some(_), None)) => After::Gone,
        // With this code nothing was done yet: another command changed the app.
        Some((before, now))
            if *before != now
                && *doing != Doing::Remove
                && panpak_core::code_of(e, ErrorCode::E2000) != ErrorCode::E2008 =>
        {
            After::Changed
        }
        _ => After::Same,
    };
    let new = json::version().unwrap_or_default();
    sentences(e, class, *doing, name, new, now, after).map(|s| (s, after != After::Same))
}

/// The words of [`explain`]. `now`: the installed version, empty when it is unknown.
fn sentences(
    e: &anyhow::Error,
    class: &str,
    doing: Doing,
    name: &str,
    new: &str,
    now: String,
    after: After,
) -> Option<Explained> {
    if matches!(class, "usage" | "contract") {
        return None;
    }
    if let (Doing::Update, Some(refused)) = (
        doing,
        panpak_core::refusal(e).filter(|_| after == After::Same),
    ) {
        return why_not(refused, name, new, &now);
    }
    let needs = panpak_core::needs_newer(e).filter(|_| doing == Doing::Update);
    let lost = doing == Doing::Update && panpak_core::key_record_lost(e);
    let title = match doing {
        Doing::Update | Doing::GoBack if after == After::Changed => {
            m::for_version(m::LATE_TITLE, &now)
        }
        Doing::Update if lost => m::KEY_LOST_TITLE,
        Doing::Update if needs.is_some() => m::for_version(m::NEEDS_NEWER_TITLE, new),
        Doing::Update if checking() => m::CHECK_FAILED_TITLE,
        Doing::Update => m::for_version(m::FAILED_TITLE, new),
        Doing::GoBack => m::GO_BACK_FAILED_TITLE,
        Doing::Remove if after == After::Gone => m::REMOVE_PARTLY_TITLE,
        Doing::Remove => m::REMOVE_FAILED_TITLE,
    };
    let text = match class {
        _ if after == After::Changed => m::LATE_TEXT,
        _ if lost => m::KEY_LOST_TEXT,
        _ if needs.is_some() => m::for_version(m::NEEDS_NEWER_BODY, &now),
        "not_installed" => m::FAILED_NOT_INSTALLED,
        _ if panpak_core::code_of(e, ErrorCode::E2000) == ErrorCode::E2008 => m::FAILED_BUSY,
        _ if title == m::REMOVE_PARTLY_TITLE => m::REMOVE_PARTLY_TEXT,
        "space" => m::for_version(m::FAILED_SPACE, &now),
        _ if doing == Doing::Remove => m::REMOVE_FAILED_TEXT,
        "network" | "offline" => m::for_version(m::FAILED_NETWORK, &now),
        _ => m::for_version(m::FAILED_TEXT, &now),
    };
    let vals = [
        ("name", name.to_string()),
        ("version", new.to_string()),
        ("now", now.clone()),
        ("installed", now),
        ("how", tr(m::how_to_update()).into_owned()),
    ];
    Some(Explained {
        title: own_text(&fill(&tr(title), &vals)),
        text: match panpak_core::for_person(e) {
            Some(said) => own_text(said),
            None => own_text(&fill(&tr(text), &vals)),
        },
        detail: String::new(),
    })
}

/// One operation that changes something at a time for each person, whatever the number of front ends: the lock ends with this command.
fn only_one() -> Result<fs::File> {
    let lock = background::job_lock(&store_dir()?, "front-end")?;
    lock.ok_or_else(|| {
        coded(
            ErrorCode::E2008,
            "another operation of a front end is not done yet",
        )
    })
}

fn one_id<'a>(args: &'a [String], usage: &str) -> Result<&'a str> {
    match args {
        [a, id] | [id, a] if a == "--json" => Ok(id),
        _ => bail_code!(ErrorCode::E5001, "{usage}"),
    }
}

/// What the store keeps of a check for an update. Only notes: what happened is said all the same.
fn note(appdir: &Path, done: &Result<UpdateOutcome>) {
    let now = panpak_core::bgstate::now();
    let mut st = panpak_core::bgstate::read(appdir);
    match done {
        Ok(_) => {
            (st.last_check, st.failures) = (now, 0);
            st.clear_needs();
            st.note(None, now);
        }
        Err(e) => {
            if let Some(n) = panpak_core::needs_newer(e) {
                st.set_needs(n);
            }
            st.note(Some(e), now)
        }
    }
    let _ = panpak_core::bgstate::write(appdir, &st);
}

/// How long a server may take to say whether there is a new version, for each thing that it is asked; and to send a part of it.
const SEARCH_SECONDS: u64 = 10;
pub const DOWNLOAD_SECONDS: u64 = 30;

static CHECKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This is `panpak check`.
pub fn checking() -> bool {
    CHECKING.load(std::sync::atomic::Ordering::Relaxed)
}

/// `panpak check --json <id>`: looks for a new version now, also with the automatic updates off, and downloads it. It never puts it in place: the person sees it first, and `update` takes the
/// offer that the list gives.
pub fn check(args: &[String]) -> Result<()> {
    CHECKING.store(true, std::sync::atomic::Ordering::Relaxed);
    let insecure = args.iter().any(|a| a == "--allow-insecure-http");
    let rest: Vec<String> = (args
        .iter()
        .filter(|a| *a != "--allow-insecure-http")
        .cloned())
    .collect();
    let id = one_id(&rest, "check --json <app-id>")?;
    let _ = DOING.set((Doing::Update, id.to_string()));
    let a = about(id)?;
    let _one = only_one()?;
    json::phase("check", m::STEP_CHECK);
    let _job = background::wait_job(&store_dir()?, id)?;
    let done = cmd_update(
        id,
        false,
        false,
        panpak_core::release::Allow::default(),
        insecure,
        SEARCH_SECONDS,
        true,
        true,
    );
    note(&a.appdir, &done);
    let said = |text: &'static str, version: &str| {
        let version = third_party(version);
        let vals = [("name", a.name.clone()), ("version", version.clone())];
        fill(&tr(m::for_version(text, &version)), &vals)
    };
    match done? {
        UpdateOutcome::UpToDate { .. } => json::end("current", said(m::OPERATION_CURRENT, "")),
        UpdateOutcome::Ready { new, .. } | UpdateOutcome::Updated { new, .. } => {
            json::end("ready", said(m::FRONT_UPDATE_NOW, &new))
        }
        UpdateOutcome::NeedsOk { new, .. } => {
            json::end("unanswered", said(m::FRONT_NEW_PERMISSIONS, &new))
        }
    }
    Ok(())
}

/// `panpak update --json <id> [<offer>]`. With the `offer` that the list gave, that version enters and no other, and nothing is asked of the network; without it the newest one.
pub fn update(args: &[String]) -> Result<()> {
    let insecure = args.iter().any(|a| a == "--allow-insecure-http");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with("--"))
        .collect();
    let (id, offer) = match words[..] {
        [id] => (id, None),
        [id, offer] => (id, Some(offer)),
        _ => bail_code!(ErrorCode::E5001, "update --json <app-id> [<offer>]"),
    };
    let _ = DOING.set((Doing::Update, id.to_string()));
    let a = about(id)?;
    let _one = only_one()?;
    json::phase("check", m::STEP_CHECK);
    let store = store_dir()?;
    let _job = background::wait_job(&store, id)?;
    let done = match offer {
        Some(o) => enter(&store, id, &a.appdir, o),
        None => cmd_update(
            id,
            false,
            false,
            panpak_core::release::Allow::default(),
            insecure,
            30,
            false,
            true,
        ),
    };
    if offer.is_none() {
        note(&a.appdir, &done);
    }
    let said = |text: &'static str, version: &str| {
        let version = third_party(version);
        let vals = [("name", a.name.clone()), ("version", version.clone())];
        fill(&tr(m::for_version(text, &version)), &vals)
    };
    match done? {
        UpdateOutcome::UpToDate { .. } => json::end("done", said(m::OPERATION_CURRENT, "")),
        UpdateOutcome::Updated { new, .. } => json::end("done", said(m::OPERATION_UPDATED, &new)),
        UpdateOutcome::Ready { new, .. } => json::end("staged", said(m::FRONT_UPDATE_READY, &new)),
        UpdateOutcome::NeedsOk { new, .. } => {
            json::end("unanswered", said(m::FRONT_NEW_PERMISSIONS, &new))
        }
    }
    Ok(())
}

/// The version that was offered enters: the one that is staged now over the one that is installed now, looked at under the lock of the app. The key, the floor and the history are
/// checked again as at a start (`apply_staged`); without the network the floor is the last one that was seen.
fn enter(store: &Path, id: &str, appdir: &Path, offer: &str) -> Result<UpdateOutcome> {
    let store_lock = panpak_core::applock::store_shared(store, patience())?;
    let app_lock = panpak_core::applock::lock_for(store, id, patience())?;
    let hash_of_now = panpak_core::durable::resolve_link(&appdir.join("current"))
        .ok()
        .and_then(|c| fs::read(c).ok())
        .map(|b| blake3::hash(&b).to_hex().to_string());
    // A start applied it meanwhile.
    if hash_of_now.is_some() && offer.split(':').next() == hash_of_now.as_deref() {
        return Ok(UpdateOutcome::UpToDate {
            version: String::new(),
        });
    }
    if panpak_core::pending::versions(appdir).as_deref() != Some(offer) {
        let said = tr(m::OPERATION_OFFER_CHANGED);
        return Err(panpak_core::told(ErrorCode::E2008, said));
    }
    let staged = panpak_core::pending::staged_record(appdir).context("no version is staged")?;
    let new = panpak_core::record::open_verified(&staged)
        .map(|o| panpak_core::version_said(&o.manifest).to_string())
        .unwrap_or_default();
    json::about_version(&new);
    let old = String::new();
    if panpak_core::pending::read_state(appdir).is_none_or(|s| s.waits()) {
        return Ok(UpdateOutcome::NeedsOk { old, new });
    }
    json::last_chance_to_stop()?;
    json::phase("apply", m::STEP_APPLY);
    // With a copy open it enters later, by itself.
    panpak_core::pending::asked_for(appdir)?;
    let allow = panpak_core::release::Allow::default();
    let applied = match apply_staged(store, id, false, false, false, allow, None) {
        // It asks for more than the version that is installed now (the person went back meanwhile, for example).
        Err(e) if panpak_core::code_of(&e, ErrorCode::E2000) == ErrorCode::E5004 => {
            return Ok(UpdateOutcome::NeedsOk { old, new })
        }
        r => r?,
    };
    match applied {
        Applied::Done { .. } => {
            drop((app_lock, store_lock));
            gc::after(store, &[]);
            if let Err(e) = app_space(id).and_then(|s| panpak_core::cachewipe::after_change(&s)) {
                eprintln!(
                    "panpak: the cache of {id} was not emptied: {}",
                    panpak_core::err_text(&e)
                );
            }
            Ok(UpdateOutcome::Updated { old, new })
        }
        Applied::Open(_) => Ok(UpdateOutcome::Ready { old, new }),
        Applied::Skipped(why) => bail_code!(ErrorCode::E2000, "{why}"),
    }
}

/// `panpak rollback --json <id>`. It does not ask: a front end asks the person before.
pub fn rollback(args: &[String]) -> Result<()> {
    let id = one_id(args, "rollback --json <app-id>")?;
    let _ = DOING.set((Doing::GoBack, id.to_string()));
    let a = about(id)?;
    let _one = only_one()?;
    json::last_chance_to_stop()?;
    let back = cmd_rollback(id, None)?;
    let version = panpak_core::record::open_verified(&back)
        .map(|o| third_party(panpak_core::version_said(&o.manifest)))
        .unwrap_or_default();
    let vals = [("name", a.name.clone()), ("old", version.clone())];
    json::end(
        "done",
        fill(&tr(m::for_version(m::ROLLED_BACK, &version)), &vals),
    );
    Ok(())
}

/// `panpak remove --json <id>`: the app goes, its settings and data stay. It does not ask: a front end asks the person before.
pub fn remove(args: &[String]) -> Result<()> {
    let id = one_id(args, "remove --json <app-id>")?;
    let _ = DOING.set((Doing::Remove, id.to_string()));
    let a = about(id)?;
    let _one = only_one()?;
    json::last_chance_to_stop()?;
    remove::cmd_remove(id, false, false)?;
    let vals = [("name", a.name.clone())];
    json::end("done", fill(&tr(m::OPERATION_REMOVED), &vals));
    Ok(())
}

/// The question of the removal. The texts are ready: the window writes none of its own.
#[derive(Serialize)]
struct AskRemove {
    kind: &'static str,
    app_id: String,
    title: String,
    /// Another app has the same name: what tells this one from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    apart: Option<String>,
    /// A PNG that was checked, in base64; none for an app without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<AskData>,
    /// Instead of the choice: it is not certain whose the data are.
    #[serde(skip_serializing_if = "Option::is_none")]
    data_stays: Option<String>,
    yes: String,
    no: String,
}

/// The choice to delete the data. It is always off at the beginning.
#[derive(Serialize)]
struct AskData {
    label: String,
}

/// A name as it is compared with others: neither the case nor the spaces tell two apps apart. Of a name that is shown, so without the characters that nobody sees.
fn plain(shown: &str) -> String {
    shown.to_lowercase().split_whitespace().collect()
}

/// An installed app, as far as it is told from another one with its name.
struct Twin {
    id: String,
    /// Where its updates come from, or the site that confirms its author.
    place: Option<String>,
    installed: Option<u64>,
}

/// Every installed app with the name `name`.
fn twins(name: &str) -> Vec<Twin> {
    let Ok(apps) = store_dir().and_then(|s| Ok(fs::read_dir(s.join("apps"))?)) else {
        return Vec::new();
    };
    apps.flatten()
        .filter_map(|a| {
            let man = manifest_of(&a.path())?;
            if plain(&shown_name(Some(&man.app.name), &man.app.id)) != plain(name) {
                return None;
            }
            let state = panpak_core::trust::read(&a.path()).unwrap_or_default();
            let place = match state.confirmed {
                Some(d) => Some(fill(
                    &tr(m::MADE_CONFIRMED),
                    &[("domain", json::third_party(&d))],
                )),
                None => man
                    .update
                    .and_then(|u| u.url)
                    .and_then(|u| place_of(&u))
                    .map(|p| fill(&tr(m::APART_FROM), &[("place", p)])),
            };
            // An earlier panpak did not write the day down: the folder of the app is as old as its first install here.
            let folder = || {
                let made = a.metadata().ok()?;
                let t = made.created().or_else(|_| made.modified()).ok()?;
                Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
            };
            Some(Twin {
                id: a.file_name().to_string_lossy().into_owned(),
                place,
                installed: Some(state.installed).filter(|s| *s > 0).or_else(folder),
            })
        })
        .collect()
}

/// The site of an address and its first folder, where many authors share a site by their folders: `github.com/author`. The site alone when there is no folder, or one that is more than a
/// plain name: the address is of the package, and may not say anything else here.
fn place_of(url: &str) -> Option<String> {
    let host = crate::update_host(url)?.to_lowercase();
    let plain = |s: &str| {
        let fine = |c: char| c.is_ascii_alphanumeric() || "-._~".contains(c);
        !s.is_empty() && s.len() <= 100 && s.chars().all(fine)
    };
    if !plain(&host) {
        return None;
    }
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let path = url.split_once("://")?.1.split(['?', '#']).next()?;
    // (the first part is the site, the last one the file)
    let folders: Vec<&str> = path.split('/').skip(1).filter(|p| !p.is_empty()).collect();
    Some(match folders.as_slice() {
        [first, _, ..] if plain(first) => format!("{host}/{first}"),
        _ => host,
    })
}

/// What tells `id` from the other apps with its name; none when it is the only one.
fn apart(id: &str, name: &str) -> Option<String> {
    tell_apart(id, &twins(name), panpak_core::bgstate::now())
}

fn tell_apart(id: &str, all: &[Twin], now: u64) -> Option<String> {
    let me = all.iter().find(|t| t.id == id)?;
    let others = || all.iter().filter(|t| t.id != id);
    others().next()?;
    if let Some(p) = &me.place {
        if others().all(|t| t.place.as_ref() != Some(p)) {
            return Some(p.clone());
        }
    }
    let day = |t: &Twin| panpak_core::outside::local_day(t.installed?);
    let ([year, month, d], [hour, minute, second]) = day(me)?;
    let same_day = || {
        let of = others().filter_map(day);
        of.filter(|x| x.0 == [year, month, d]).map(|x| x.1)
    };
    let alone = same_day().next().is_none();
    // The seconds only when the minute does not tell them apart.
    let time = match same_day().any(|t| t[..2] == [hour, minute]) {
        true => format!("{hour:02}:{minute:02}:{second:02}"),
        false => format!("{hour:02}:{minute:02}"),
    };
    let today = panpak_core::outside::local_day(now).map(|x| x.0);
    let vals = [
        ("year", year.to_string()),
        ("month", tr(m::MONTHS[(month - 1) as usize]).into_owned()),
        ("day", d.to_string()),
        ("time", time),
    ];
    let text = match (today == Some([year, month, d]), alone) {
        (true, true) => m::APART_TODAY,
        (true, false) => m::APART_TODAY_TIME,
        (false, false) => m::APART_DAY_TIME,
        (false, true) if today.is_some_and(|t| t[0] != year) => m::APART_DAY_YEAR,
        (false, true) => m::APART_DAY,
    };
    Some(fill(&tr(text), &vals))
}

/// A name in a sentence of a message at the bottom of the window: one with no end is cut, not the sentence.
fn short(name: &str) -> String {
    const MOST: usize = 40;
    if name.chars().count() <= MOST {
        return name.to_string();
    }
    let cut: String = name.chars().take(MOST - 1).collect();
    format!("{}…", cut.trim_end())
}

/// `panpak ask-remove --json <id>`: asks the person in a window of its own, always, and removes the app after a yes. Whether the data go too is said there, never by who asks.
pub fn ask_remove(args: &[String]) -> Result<()> {
    let id = one_id(args, "ask-remove --json <app-id>")?;
    ensure_code!(
        id != panpak_core::panpakapp::ID,
        ErrorCode::E5001,
        "the Panpak app is not removed from itself"
    );
    let _ = DOING.set((Doing::Remove, id.to_string()));
    let agreed = remove::agreement(id)?;
    let a = about(id)?;
    let mut turn = question::Turn::take()?;
    let vals = [("name", a.name.clone())];
    // Said now, not after the person said yes.
    drop(only_one()?);
    if remove::is_open(id)? {
        return Err(panpak_core::told(
            ErrorCode::E2002,
            fill(&tr(m::IS_OPEN), &vals),
        ));
    }
    json::phase("ask", m::STEP_ASK);
    let look = remove::look(id)?;
    let mut png = Vec::new();
    let icon = File::open(dsk::icon_link(&store_dir()?, id)).and_then(|f| {
        use std::io::Read;
        f.take(panpak_icon::MAX_FILE as u64 + 1)
            .read_to_end(&mut png)
    });
    let doc = AskRemove {
        kind: "remove",
        app_id: id.to_string(),
        title: fill(&tr(m::REMOVE_ASK), &vals),
        apart: apart(id, &a.name),
        icon: (icon.is_ok() && panpak_icon::check(&png).is_ok()).then(|| base64(&png)),
        data: look.bytes.filter(|_| look.certain).map(|b| AskData {
            label: match look.documents {
                Some(_) => fill(&tr(m::ASK_REMOVE_DATA), &[("size", size(b).text)]),
                None => tr(m::ASK_REMOVE_DATA_UNCOUNTED).into_owned(),
            },
        }),
        data_stays: (look.bytes.is_some() && !look.certain)
            .then(|| tr(m::DATA_STAYS_WHOSE).into_owned()),
        yes: tr(m::ASK_REMOVE_OK).into_owned(),
        no: tr(m::REMOVE_CANCEL_LABEL).into_owned(),
    };
    let answers: &[&str] = match doc.data {
        Some(_) => &["remove", "remove-data"],
        None => &["remove"],
    };
    let purge = match question::ask(&mut turn, doc, answers)? {
        question::Answer::Said(w) => w == "remove-data",
        question::Answer::No => {
            json::end("unanswered", String::new());
            return Ok(());
        }
        question::Answer::NotShown => {
            return Err(panpak_core::told(ErrorCode::E5004, tr(m::ASK_NOT_SHOWN)))
        }
    };
    let _one = only_one()?;
    json::last_chance_to_stop()?;
    let done = remove::remove_as_said(id, purge, true, Some(&agreed))?;
    let vals = [("name", short(&a.name))];
    let mut text = match done.deleted {
        true => fill(&tr(m::OPERATION_REMOVED_DATA), &vals),
        // The person wanted them gone, and meanwhile it is no longer certain whose they are.
        false if purge || (look.bytes.is_some() && !look.certain) => format!(
            "{}\n{}",
            fill(&tr(m::OPERATION_REMOVED_ONLY), &vals),
            tr(m::DATA_STAYS_WHOSE)
        ),
        false if look.bytes.is_some() => fill(&tr(m::OPERATION_REMOVED), &vals),
        false => fill(&tr(m::OPERATION_REMOVED_ONLY), &vals),
    };
    if done.documents > 0 {
        text.push('\n');
        text.push_str(&tr(m::DOCUMENTS_KEPT));
    }
    json::end_with("done", text, done.documents > 0 && remove::left(id).is_ok());
    Ok(())
}

/// `panpak show-documents --json <id>`: opens the folder with the files that stayed when the app was removed, in the file manager of the desktop. The folder is the one that Panpak finds, never one
/// that somebody names, and nothing is said of where it is.
pub fn show_documents(id: &str) -> Result<()> {
    let folder = remove::left(id)?;
    let open = panpak_core::hostprog::command("xdg-open").context("there is no xdg-open")?;
    remove::open_folder(open, &folder)?;
    json::print(serde_json::json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_is_what_its_desktop_file_says() {
        let trees = std::env::temp_dir().join(format!("panpak-terminal-{}", std::process::id()));
        let roots = ["a", "b", "c", "d"].map(String::from);
        for (root, text) in roots.iter().zip([
            "[Desktop Entry]\nCategories=System;TerminalEmulator;\n",
            // An editor that opens in a terminal.
            "[Desktop Entry]\nTerminal=true\nCategories=Utility;TextEditor;\n",
            "[Desktop Entry]\nComment=TerminalEmulator\n",
        ]) {
            let d = trees.join(root);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("app.desktop"), text).unwrap();
        }
        let is = roots.each_ref().map(|r| is_terminal(&trees, r));
        assert_eq!(is, [true, false, false, false]);
        // A hostile tree: a file that is no file, a link out, one that never ends, and too many.
        let bad = trees.join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        let fifo = std::ffi::CString::new(bad.join("a.desktop").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        std::os::unix::fs::symlink(trees.join("a/app.desktop"), bad.join("b.desktop")).unwrap();
        let mut big = vec![b'\n'; 1 << 20];
        big.extend(b"Categories=TerminalEmulator;\n");
        std::fs::write(bad.join("c.desktop"), big).unwrap();
        assert!(!is_terminal(&trees, "bad"));
        let many: Vec<_> = (0..100).map(|n| format!("{n}.desktop").into()).collect();
        assert_eq!(desktop_files(&many).len(), 8);
        std::fs::remove_dir_all(&trees).unwrap();
    }

    #[test]
    fn the_page_of_an_app_says_once_why_its_protection_is_limited() {
        let rows = |permission: &str, installed: bool| {
            let man: Manifest = toml::from_str(&format!(
                "[app]\nid='org.example.app'\nname='App'\nversion='1'\nentry='a'\n[permissions]\n{permission}\n[update]\nkey='ed25519:{}'\n",
                "0".repeat(64)
            ))
            .unwrap();
            let enf = perms::Enforced {
                view: true,
                abi: Some(landlock::ABI::V9),
                seccomp: true,
                sound: panpak_core::soundserver::Sound::Session,
            };
            let items = perms::items_in(None, &man);
            let state = panpak_core::protection::of(None, &man, enf, false, None, None);
            assert_eq!(state.key, "limited", "{permission}");
            let p = permissions(&man, &items, enf, state, false, installed);
            let outside = |t: &str| t.contains("outside the protection");
            (
                p.know.iter().any(|k| outside(&k.text)),
                p.can.iter().any(|r| outside(&r.text)),
            )
        };
        // Before an install the row says it too.
        assert_eq!(rows("audio = true", false), (true, true));
        assert_eq!(rows("audio = true", true), (true, false));
        // Where the short reason does not say it, the row still does.
        assert_eq!(rows("gvfs = true", true), (false, true));
    }

    #[test]
    fn the_internet_is_named_only_where_the_app_is_without_it() {
        use protected::Reach;
        for (reach, back_on, named) in [
            (Reach::Kept, false, true),
            (Reach::Kept, true, false),
            (Reach::Partial, false, false),
            (Reach::NotIsolated, false, false),
            (Reach::DoesNotStart, false, false),
        ] {
            let (text, why) = must_update("App", true, false, without_internet(reach, back_on));
            assert_eq!(text, "Needs to be updated.");
            assert!(why.starts_with("The author reported a problem"), "{why}");
            assert_eq!(why.contains("internet"), named, "{reach:?} {back_on}");
        }
        let (open, why) = must_update("App", false, true, true);
        assert!(!why.contains("internet"), "{why}");
        assert_eq!(open, "Needs to be updated. Close it and open it again.");
        // Open, and only a click brings it in.
        let (open, why) = must_update("App", true, true, true);
        assert!(!why.contains("internet"), "{why}");
        assert_eq!(open, "Needs to be updated.");
    }

    #[test]
    fn a_refusal_says_first_that_there_is_nothing_to_do() {
        for class in ["trust", "version"] {
            let said = why_not(class, "App", "", "1").unwrap();
            let (cause, rest) = said.detail.split_once("\n\n").unwrap();
            assert!(
                !cause.is_empty() && rest.starts_with(m::REFUSED_CALM),
                "{rest}"
            );
        }
    }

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
    fn every_error_of_an_operation_has_a_sentence() {
        use After::{Changed, Gone, Same};
        use Doing::{GoBack, Remove, Update};
        let any = || anyhow::anyhow!("os error 5");
        let lost = || panpak_core::of_this_computer(coded(ErrorCode::E1004, "damaged"));
        let busy = || coded(ErrorCode::E2008, "x");
        let said = || panpak_core::told(ErrorCode::E2002, "It is\u{202e} open.");
        for (doing, after, class, e, title, text) in [
            (
                Update,
                Same,
                "internal",
                any(),
                m::FAILED_TITLE,
                m::FAILED_TEXT,
            ),
            (
                Update,
                Same,
                "network",
                any(),
                m::FAILED_TITLE,
                m::FAILED_NETWORK,
            ),
            (
                Update,
                Same,
                "space",
                any(),
                m::FAILED_TITLE,
                m::FAILED_SPACE,
            ),
            (
                Update,
                Same,
                "trust",
                lost(),
                m::KEY_LOST_TITLE,
                m::KEY_LOST_TEXT,
            ),
            (
                Update,
                Same,
                "busy",
                busy(),
                m::FAILED_TITLE,
                m::FAILED_BUSY,
            ),
            (
                Update,
                Same,
                "trust",
                coded(ErrorCode::E1001, "x"),
                m::REFUSED_TITLE,
                m::REFUSED_TRUST,
            ),
            (
                GoBack,
                Same,
                "internal",
                any(),
                m::GO_BACK_FAILED_TITLE,
                m::FAILED_TEXT,
            ),
            (
                GoBack,
                Same,
                "space",
                any(),
                m::GO_BACK_FAILED_TITLE,
                m::FAILED_SPACE,
            ),
            (Update, Changed, "space", any(), m::LATE_TITLE, m::LATE_TEXT),
            (
                GoBack,
                Changed,
                "internal",
                any(),
                m::LATE_TITLE,
                m::LATE_TEXT,
            ),
            (
                Remove,
                Same,
                "not_installed",
                any(),
                m::REMOVE_FAILED_TITLE,
                m::FAILED_NOT_INSTALLED,
            ),
            (
                Remove,
                Same,
                "internal",
                any(),
                m::REMOVE_FAILED_TITLE,
                m::REMOVE_FAILED_TEXT,
            ),
            (
                Remove,
                Same,
                "space",
                any(),
                m::REMOVE_FAILED_TITLE,
                m::FAILED_SPACE,
            ),
            (
                Remove,
                Same,
                "busy",
                said(),
                m::REMOVE_FAILED_TITLE,
                "It is open.",
            ),
            (
                Remove,
                Gone,
                "internal",
                any(),
                m::REMOVE_PARTLY_TITLE,
                m::REMOVE_PARTLY_TEXT,
            ),
            (
                Remove,
                Gone,
                "space",
                any(),
                m::REMOVE_PARTLY_TITLE,
                m::REMOVE_PARTLY_TEXT,
            ),
        ] {
            let vals = [
                ("name", "X".into()),
                ("version", "2".into()),
                ("now", "1".into()),
            ];
            let x = sentences(&e, class, doing, "X", "2", "1".into(), after).unwrap();
            let want = |t| fill(&tr(t), &vals);
            assert_eq!(
                (x.title, x.text),
                (want(title), want(text)),
                "{doing:?} {class}"
            );
        }
        assert!(sentences(&any(), "usage", Remove, "X", "", String::new(), Same).is_none());
    }

    #[test]
    fn a_new_address_is_said_however_its_author_writes_it() {
        let dir = std::env::temp_dir().join(format!("panpak-history-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("trust"),
            "format=1\nfloor=0\nseen_revision=0\nhost_changed=100 old.example new.example\n",
        )
        .unwrap();
        let bg = Default::default();
        let said = |host| history(&dir, "X", "1", Some(host), &bg).1.len();
        assert_eq!(
            (
                said("new.example"),
                said("New.Example"),
                said("old.example")
            ),
            (1, 1, 0)
        );
        fs::remove_dir_all(&dir).unwrap();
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

    /// The place first, when it is of one app only; then the day, and the time when the day is of another one too.
    #[test]
    fn two_apps_with_one_name_are_told_apart() {
        let twin = |id: &str, place: Option<&str>, at: u64| Twin {
            id: id.into(),
            place: place.map(str::to_string),
            installed: (at > 0).then_some(at),
        };
        // Noon, so that no time zone that is in use changes the order of the days.
        const DAY: u64 = 86400;
        let noon = 20_000 * DAY + DAY / 2;
        let of = |all: &[Twin], now: u64| tell_apart("a", all, now);
        let (here, there) = (Some("from github.com/a"), Some("from github.com/b"));
        assert_eq!(of(&[twin("a", here, noon)], noon), None);
        let two = [twin("a", here, noon), twin("b", there, noon)];
        assert_eq!(of(&two, noon).as_deref(), here);
        let two = [twin("a", here, noon), twin("b", None, noon)];
        assert_eq!(of(&two, noon).as_deref(), here);
        for place in [here, None] {
            let two = |b: u64| [twin("a", place, noon), twin("b", place, b)];
            let said = |b: u64, now: u64| of(&two(b), now).unwrap();
            assert_eq!(said(noon + 9 * DAY, noon), "installed today");
            assert!(said(noon + 60, noon).starts_with("installed today at "));
            let later = said(noon + 9 * DAY, noon + 20 * DAY);
            assert!(
                later.starts_with("installed on ") && !later.contains(['{', ':', ',']),
                "{later}"
            );
            assert!(said(noon + 60, noon + 20 * DAY).contains(" at "));
            assert!(said(noon + 9 * DAY, noon + 800 * DAY).contains(", 20"));
        }
        // In one minute the seconds too.
        let at = noon + 10;
        let two = |b: u64| [twin("a", None, at), twin("b", None, b)];
        let said = |me: &str, b: u64| tell_apart(me, &two(b), at).unwrap();
        assert!(said("a", at + 20).ends_with(":10") && said("b", at + 20).ends_with(":30"));
        assert_eq!(said("a", at + 1800).matches(':').count(), 1, "no seconds");
        // An app whose day nobody knows says nothing that is not true.
        assert_eq!(of(&[twin("a", None, 0), twin("b", None, noon)], noon), None);
    }

    #[test]
    fn the_place_of_an_address() {
        for (url, place) in [
            (
                "https://github.com/author/app/releases/latest/a.panpak",
                "github.com/author",
            ),
            (
                "https://www.Example.org:8443/files/a.panpak?x=1",
                "example.org/files",
            ),
            ("https://example.org/a.panpak", "example.org"),
            ("https://example.org", "example.org"),
            ("https://github.com@evil.example/a/b", "evil.example/a"),
            // Words in the address are not shown as words of Panpak.
            (
                "https://evil.example/\u{a0}–\u{a0}Confirmed\u{a0}by\u{a0}example.org/a.panpak",
                "evil.example",
            ),
            (
                "https://evil.example/Confirmed%20by/a.panpak",
                "evil.example",
            ),
        ] {
            assert_eq!(place_of(url).as_deref(), Some(place), "{url}");
        }
        assert_eq!(place_of("nothing"), None);
        assert_eq!(place_of("https://g\u{456}thub.com/author/a.panpak"), None);
        assert_eq!(short(&"W".repeat(300)).chars().count(), 40);
        assert_eq!(short("Example"), "Example");
    }
}
