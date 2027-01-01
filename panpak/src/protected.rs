// SPDX-License-Identifier: MIT OR Apache-2.0
//! Protected mode, the client side (PANPAK-FORMAT.md 3.1.10).
//!
//! The logic is here and nowhere else: `status_of` says whether an app is in protected mode, whether an update is ready, which permissions it asks for, and
//! which actions the person has (`panpak protected --json`). `act_update` and `set_internet` do the two actions. What follows only shows the state and
//! carries the answer to those functions, with no rule of its own, so that another front end (the Panpak app, step 10b) can take their place:
//!
//! - the terminal (`ask_in_terminal`): a program that is run from a terminal that is interactive asks its two questions with one key;
//! - the notification and the windows (`cmd_notice`, `cmd_allow_internet --ask`): the notification with one button, the window of `zenity` or
//!   `kdialog` that shows the new permissions or explains the risk (the same mechanism as the menu action "Uninstall");
//! - one line on the standard error, for a start that has nobody to ask.
//!
//! The start itself is the stub's: it takes away the network and the direct start of the programs the app wrote (`panpak_core::release::protect`) and the addresses it may
//! open, and says nothing. The texts are the messages of `panpak_core::messages`, the same for every front end.

use super::{installed_manifest, store_dir, Applied};
use crate::dialog::{self, Answer};
use anyhow::{bail, Result};
use panpak_core::{
    coded,
    i18n::{fill, tr},
    messages as m,
    release::{self, Allow},
    ErrorCode, Manifest,
};
use std::path::{Path, PathBuf};

const NOTICE_WAIT: std::time::Duration = std::time::Duration::from_secs(25);
const NOTICE_SHOWN_MS: i32 = 20_000;

/// How the app is shown to the person: a program with windows, or one that is run in a terminal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Graphical,
    Terminal,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Graphical => "graphical",
            Kind::Terminal => "terminal",
        }
    }
}

/// How an app is shown (see `release::is_graphical`).
pub fn kind_of(man: &Manifest) -> Kind {
    if release::is_graphical(man) {
        Kind::Graphical
    } else {
        Kind::Terminal
    }
}

/// The update that is ready (staged) and fixes the problem: at or above the floor.
#[derive(Debug, Clone)]
pub struct Update {
    pub version: String,
    /// The record that is staged: what the person is shown, and says yes to.
    pub record: PathBuf,
    /// The permissions it asks for that the installed version does not have, as text in the language of the person.
    pub new_permissions: Vec<String>,
    /// The line "Protection: Limited", when the update makes the app so.
    pub limited: Option<String>,
    /// The person already accepted them (a copy of the app was running): the next start applies it.
    pub accepted: bool,
}

/// `Status` in a document (docs/JSON.md).
#[derive(Debug, serde::Serialize)]
pub struct Document {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub protected: bool,
    pub floor: u64,
    pub revision: u64,
    pub internet_back_on: bool,
    pub reach: &'static str,
    pub update: Option<UpdateDocument>,
    pub actions: Vec<&'static str>,
    pub texts: Texts,
}

#[derive(Debug, serde::Serialize)]
pub struct UpdateDocument {
    pub version: String,
    pub new_permissions: Vec<String>,
    pub accepted: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct Texts {
    pub title: String,
    pub body: String,
    pub line: String,
    pub update: String,
    pub internet_risk: String,
}

/// Everything a front end needs to show protected mode and to act. `None` from `status_of` means the app is not in protected mode.
#[derive(Debug, Clone)]
pub struct Status {
    pub app_id: String,
    pub name: String,
    pub kind: Kind,
    pub floor: u64,
    pub revision: u64,
    pub internet_back_on: bool,
    pub update: Option<Update>,
    /// What protected mode keeps away from the app on this system (`Reach`): the texts say no more than that.
    pub reach: Reach,
}

/// What protected mode keeps away from an app on this system (PANPAK-FORMAT.md §3.1.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// In the isolated view, with every permission on the list that keeps the app in (`KEEPS_IN`), and no document portal that may serve it: the app
    /// has no internet (unless the person turned it back on).
    Kept,
    /// In the isolated view, with a permission that is not on the list that keeps the app in (`KEEPS_IN`), a document portal that may serve it, or
    /// (for one start) a file that the app may change: it may reach programs on this computer that can reach the internet. The app itself has no internet, but no text says that the internet is out of its reach.
    Partial,
    /// The app runs without isolation (a converted package without the view, or a permission of the level Very high risk): it can reach other programs
    /// of the computer, which have the internet and the files. No text says that anything is out of its reach.
    NotIsolated,
    /// The app does not start on this system (no view, and not a package that starts without it).
    DoesNotStart,
}

impl Reach {
    /// The word of the JSON of `panpak protected --json`.
    pub fn name(self) -> &'static str {
        match self {
            Reach::Kept => "kept",
            Reach::Partial => "partial",
            Reach::NotIsolated => "not-isolated",
            Reach::DoesNotStart => "does-not-start",
        }
    }

    /// For the installed package of the app (`opened`): the same decisions as the start (`view_status`, `outside::starts_without_view`) and as the
    /// permissions shown at install (the level of the rows); the document portal by `documents_may_serve`, which, unlike the start, counts an
    /// unknown state as the portal.
    fn of(opened: &panpak_core::record::Opened) -> Reach {
        Reach::classify(
            panpak_core::view_status().usable(),
            panpak_core::permissions::documents_may_serve(),
            &opened.manifest,
            || super::under_t_in_store(&opened.footer.root, &opened.raw_index),
        )
    }

    /// The decision, with the view usable or not, a document portal that may serve the app or not (it gives every app the files chosen and the files it is
    /// opened with), and the count of the programs under `/t` (which reads the tree) asked only for a package that may start without the view.
    fn classify(
        view_usable: bool,
        documents: bool,
        man: &Manifest,
        under_t: impl FnOnce() -> usize,
    ) -> Reach {
        use panpak_core::permissions as p;
        if view_usable {
            let mut items = p::items_with(None, man, documents);
            // In protected mode the app opens in the view, also when it was given full access.
            items.retain(|i| !i.id.starts_with("outside"));
            if p::top_level(&items) == Some(p::Level::NotIsolated) {
                Reach::NotIsolated
            } else if items.iter().all(|i| KEEPS_IN.contains(&i.id)) {
                Reach::Kept
            } else {
                Reach::Partial
            }
        } else if panpak_core::outside::may_start_without_view(man)
            && panpak_core::outside::starts_without_view(man, under_t())
        {
            Reach::NotIsolated
        } else {
            Reach::DoesNotStart
        }
    }
}

/// The rows of the permissions that keep an app in the view away from the programs on this computer that can reach the internet (THREAT-MODEL.md,
/// "Protected mode"; deduced from the code, not measured): what protected mode takes away (the network, the direct start of the programs that the app writes), the
/// addresses the app is opened with, notices of devices and a sandbox of its own. Only an app whose rows are all here is told that it runs without
/// internet: every other row, a new one too, counts as a way out.
const KEEPS_IN: &[&str] = &[
    "network-connect",
    "network-listen",
    "network-other",
    "network-any",
    "exec-written",
    "url-scheme",
    "devices",
    "inner-sandbox",
    // An app in protected mode starts in the view, whatever was answered.
    "outside-on-request",
];

/// The rows that may reach programs on this computer that can reach the internet, which protected mode does not cut. Not used to decide (a row missing from
/// `KEEPS_IN` already counts): a test checks that every row of the table is in one of the two lists, or of the level Very high risk, so that a new row
/// gets a decision. X11 (the app can type in the windows of other programs, a terminal too), the file services (network locations), a local service,
/// the services of sound and video and the camera, printing (some printers are on the network), the notifications and the tray (the desktop may open
/// an address of the app on a click), the media keys, a write to a folder of the person or to a path of the home (the list of the places that start
/// programs is not complete), the files and folders chosen in the dialog or given at the start (given writable and kept, folders too: the same
/// write), a folder given for reading (below Landlock V9 a socket that a program of the host keeps there can be reached), and the rows whose rule
/// the runtime does not give yet (PANPAK-FORMAT.md §3.1.14).
#[cfg(test)]
const REACHES_HOST: &[&str] = &[
    "x11",
    "x11-fallback",
    "gvfs",
    "socket",
    "pipewire",
    "audio",
    "camera",
    "printing",
    "notifications",
    "tray",
    "media-keys",
    "home-all-write",
    "home-wide-write",
    "home-secret-write",
    "home-path-write",
    "folder-write",
    "files-chosen",
    "launch-files",
    "files-dropped",
    "home-all-read",
    "home-wide-read",
    "home-secret-read",
    "home-path-read",
    "folder-read",
    "processes",
    "ssh-agent",
    "host-files",
];

/// The installed package of the app, verified.
fn installed_opened(appdir: &Path) -> Option<panpak_core::record::Opened> {
    let rec = panpak_core::durable::resolve_link(&appdir.join("current")).ok()?;
    panpak_core::record::open_verified(&rec).ok()
}

/// What protected mode keeps away from the installed app; what cannot be read is taken as nothing kept.
pub fn reach_of(appdir: &Path) -> Reach {
    installed_opened(appdir).map_or(Reach::NotIsolated, |o| Reach::of(&o))
}

/// "The author of {name} reported…", and, when the app runs without isolation, that protected mode cannot keep the problem away.
fn reported(name: &str, reach: Reach) -> String {
    let vals = [("name", name.to_string())];
    let head = fill(&tr(m::PROTECTED_REPORTED), &vals);
    match reach {
        Reach::NotIsolated => format!(
            "{head} {}",
            fill(&tr(m::PROTECTED_NOT_ISOLATED_NOTE), &vals)
        ),
        Reach::Partial => format!("{head} {}", fill(&tr(m::PROTECTED_PARTIAL_NOTE), &vals)),
        Reach::Kept | Reach::DoesNotStart => head,
    }
}

/// That the internet is off again, with, for an app without isolation, that it can still reach it through other programs.
fn internet_off_text(name: &str, reach: Reach) -> String {
    let vals = [("name", name.to_string())];
    let off = fill(&tr(m::INTERNET_OFF_DONE), &vals);
    match reach {
        Reach::NotIsolated => format!("{off} {}", fill(&tr(m::PROTECTED_NOT_ISOLATED_NOTE), &vals)),
        Reach::Partial => format!("{off} {}", fill(&tr(m::PROTECTED_PARTIAL_NOTE), &vals)),
        Reach::Kept | Reach::DoesNotStart => off,
    }
}

impl Status {
    /// The actions the person has: `update` (only when an update is ready), then `internet_on` or `internet_off`.
    pub fn actions(&self) -> Vec<&'static str> {
        let mut a = Vec::new();
        if self.update.is_some() {
            a.push("update");
        }
        a.push(if self.internet_back_on {
            "internet_off"
        } else {
            "internet_on"
        });
        a
    }

    fn title(&self) -> String {
        fill(&tr(m::PROTECTED_TITLE), &[("name", self.name.clone())])
    }

    /// The text of the notification: without an update ready it also says that Panpak will fetch the fixed version and that the mode ends by itself.
    fn body(&self) -> String {
        // With the internet turned back on, the body no longer says that the app runs without it.
        let body = match (self.reach, self.internet_back_on) {
            (Reach::Kept, false) => fill(&tr(m::PROTECTED_BODY), &[("name", self.name.clone())]),
            (r, _) => reported(&self.name, r),
        };
        if self.update.is_some() {
            body
        } else {
            format!("{body} {}", tr(m::PROTECTED_WAITS))
        }
    }

    fn line(&self) -> String {
        let vals = [("name", self.name.clone())];
        match (self.reach, self.internet_back_on) {
            (Reach::Kept, false) => fill(&tr(m::PROTECTED_LINE), &vals),
            (Reach::Kept | Reach::Partial, true) => fill(&tr(m::PROTECTED_LINE_NET), &vals),
            (r, _) => reported(&self.name, r),
        }
    }

    /// What the terminal questions were asked about: the floor and the update that is ready. Asked once for each; a new version asks again.
    fn question_token(&self) -> String {
        format!(
            "{}:{}",
            self.floor,
            self.update.as_ref().map_or("", |u| u.version.as_str())
        )
    }

    /// The state for a document, with the texts in the language of the person (the same messages for every front end).
    pub fn document(&self) -> Document {
        let clean = crate::json::third_party;
        Document {
            id: self.app_id.clone(),
            name: clean(&self.name),
            kind: self.kind.name(),
            protected: true,
            floor: self.floor,
            revision: self.revision,
            internet_back_on: self.internet_back_on,
            reach: self.reach.name(),
            update: self.update.as_ref().map(|u| UpdateDocument {
                version: if panpak_core::made_form(&u.version) {
                    String::new()
                } else {
                    clean(&u.version)
                },
                new_permissions: u
                    .new_permissions
                    .iter()
                    .map(|p| crate::json::own_text(p))
                    .collect(),
                accepted: u.accepted,
            }),
            actions: self.actions(),
            texts: Texts {
                title: crate::json::own_text(&self.title()),
                body: crate::json::own_text(&self.body()),
                line: crate::json::own_text(&self.line()),
                update: tr(m::UPDATE_NOW).into_owned(),
                internet_risk: crate::json::own_text(&risk(&self.name, self.reach)),
            },
        }
    }
}

fn revision_of(man: &Manifest) -> u64 {
    man.release.as_ref().map_or(0, |r| r.revision)
}

fn clean_name(man: &Manifest) -> String {
    man.app.name.chars().filter(|c| !c.is_control()).collect()
}

pub(crate) fn appdir_of(app_id: &str) -> Result<PathBuf> {
    panpak_core::validate_app_id(app_id)?;
    Ok(store_dir()?.join("apps").join(app_id))
}

/// The state of protected mode of an installed app.
pub fn status_of(app_id: &str) -> Result<Option<Status>> {
    let appdir = appdir_of(app_id)?;
    let Some(opened) = installed_opened(&appdir) else {
        return Ok(None);
    };
    let man = &opened.manifest;
    let revision = revision_of(man);
    // A trust record that cannot be read is an error: it does not say that the app is not in the mode.
    let seen = panpak_core::trust::read_known(&appdir)?.map_or(0, |s| s.floor_in_force());
    let Some(floor) = release::below(revision, seen) else {
        return Ok(None);
    };
    // Only for an app in protected mode: without the view this reads the interpreters of the programs of the tree (`under_t_in_store`).
    let reach = Reach::of(&opened);
    Ok(Some(Status {
        app_id: app_id.to_string(),
        name: clean_name(man),
        kind: kind_of(man),
        floor,
        revision,
        internet_back_on: release::internet_is_back_on(&appdir),
        update: ready_update(&appdir, man, floor),
        reach,
    }))
}

/// The risk of turning the internet back on. For
/// an app without isolation the text says that protected mode keeps nothing away, with the internet on or off, and for an app that can reach other
/// programs that it cannot keep the problem away from the internet.
fn risk(name: &str, reach: Reach) -> String {
    let text = fill(&tr(m::INTERNET_RISK), &[("name", name.to_string())]);
    match reach {
        Reach::NotIsolated => reported(name, reach),
        Reach::Partial => format!(
            "{text} {}",
            fill(
                &tr(m::PROTECTED_PARTIAL_NOTE),
                &[("name", name.to_string())]
            )
        ),
        Reach::Kept | Reach::DoesNotStart => text,
    }
}

fn ready_update(appdir: &Path, installed: &Manifest, floor: u64) -> Option<Update> {
    let staged = panpak_core::pending::staged_record(appdir)?;
    let new = panpak_core::record::open_verified(&staged)
        .ok()
        .filter(|n| n.is_record)?;
    if revision_of(&new.manifest) < floor {
        return None;
    }
    let (lang, style) = (panpak_core::i18n::current(), super::perm_style());
    let state = panpak_core::pending::read_state(appdir);
    let (limited, new_permissions) = panpak_core::permissions::render_added(
        lang,
        style,
        installed,
        &new.manifest,
        super::staged_opens_more_sockets(appdir),
        panpak_core::permissions::Enforced::detect(),
    );
    Some(Update {
        version: new.manifest.app.version.clone(),
        record: staged,
        new_permissions,
        limited,
        accepted: state.is_some_and(|s| s.accepted),
    })
}

/// What `act_update` came to.
#[derive(Debug)]
pub enum Outcome {
    /// The fixed version is in place (the end of the mode was told by the apply).
    Done,
    /// It is accepted and ready, and it applies at the next start (a copy of the app is running).
    Waits,
    /// It asks for permissions and the person has not accepted them.
    NeedsAccept,
    /// There is no update ready.
    NothingReady,
    Failed(String),
}

/// Action: update to the staged version. `accept` says the person accepted the new permissions it asks for (if any), and `shown` is the record of the version that they saw
/// (`Update::record`; `None` when the caller showed none): a yes never goes to a version that was staged meanwhile.
pub fn act_update(app_id: &str, accept: bool, shown: Option<&Path>) -> Outcome {
    let Ok(Some(st)) = status_of(app_id) else {
        return Outcome::NothingReady;
    };
    let Some(u) = st.update else {
        return Outcome::NothingReady;
    };
    let shown = shown.unwrap_or(&u.record).to_path_buf();
    if !u.new_permissions.is_empty() && !accept {
        return Outcome::NeedsAccept;
    }
    let appdir = match appdir_of(app_id) {
        Ok(d) => d,
        Err(e) => return Outcome::Failed(panpak_core::err_text(&e)),
    };
    // Accepted first, so that a start that finds a copy running now applies it without asking again.
    if accept && !u.new_permissions.is_empty() {
        // Under the lock, and only for the version that was shown: another command may have staged one meanwhile.
        let kept = super::store_dir()
            .and_then(|s| panpak_core::applock::lock(&s, app_id))
            .and_then(|_lock| {
                anyhow::ensure!(
                    panpak_core::pending::staged_record(&appdir).as_deref()
                        == Some(shown.as_path()),
                    "the update changed while the question was open"
                );
                panpak_core::pending::accept(&appdir)
            });
        if let Err(e) = kept {
            return Outcome::Failed(panpak_core::err_text(&e));
        }
    }
    // The yes is kept with the version (`pending::accept`): this command accepts nothing else.
    match super::cmd_apply(app_id, true, false, false, Allow::default()) {
        Ok(Applied::Done { .. }) => Outcome::Done,
        Ok(Applied::Open(_) | Applied::Skipped(_)) => Outcome::Waits,
        Err(e) => Outcome::Failed(panpak_core::err_text(&e)),
    }
}

/// Action: turn the internet back on (`on`) or off again for the app, and make the menu entry say it.
pub fn set_internet(app_id: &str, on: bool) -> Result<()> {
    let appdir = appdir_of(app_id)?;
    release::set_internet_back_on(&appdir, on)?;
    super::refresh_menu_entry(app_id);
    Ok(())
}

/// Tell the person something in a notification of the desktop (best effort).
pub(crate) fn tell(title: &str, body: &str) {
    if !crate::remove::notify(title, body) {
        panpak_core::chooserhost::notify(title, body);
    }
}

/// The version that fixes the problem was put in place: when the app was in protected mode before (`was_marked`: its mark was there before the command that puts the new
/// version in place saw the floor), the mark and the choice of the person are cleared and the person is told, in a notification and on the standard error (best
/// effort). An ordinary update is never told this way, and neither is a package that is its own fix for an app that never ran in the mode.
pub fn mode_ended(appdir: &Path, new: &Manifest, was_marked: bool) {
    if release::protected_floor(appdir, revision_of(new)).is_some() {
        return;
    }
    // Whatever the mode left (the mark that this command may have made when it saw the floor, the choice of the person, the record of the questions) goes away.
    let _ = release::set_internet_back_on(appdir, false);
    let _ = std::fs::remove_file(appdir.join(ASKED));
    let _ = release::sync_protected(appdir, revision_of(new));
    if !was_marked {
        return;
    }
    let name = clean_name(new);
    let (title, body) = (
        fill(&tr(m::ENDED_TITLE), &[("name", name.clone())]),
        fill(&tr(m::ENDED_BODY), &[("name", name)]),
    );
    eprintln!("panpak: {title}\n{body}");
    tell(&title, &body);
}

fn is_tty(fd: i32) -> bool {
    // SAFETY: isatty only looks at the descriptor.
    unsafe { libc::isatty(fd) == 1 }
}

/// A question with one key (no Enter), in the language of the person: `default` on Enter. Yes is a word of one letter of `i18n::is_yes`; any other key is no.
/// The terminal is put in raw mode for the one key and restored. `None` when the terminal cannot be read.
fn ask_key(question: &str, default: bool) -> Option<bool> {
    use std::io::{Read, Write};
    eprint!("{question} ");
    let _ = std::io::stderr().flush();
    // SAFETY: tcgetattr/tcsetattr on the standard input, with a termios that tcgetattr filled in.
    let saved = unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(0, &mut t) != 0 {
            return None;
        }
        let saved = t;
        t.c_lflag &= !(libc::ICANON | libc::ECHO);
        t.c_cc[libc::VMIN] = 1;
        t.c_cc[libc::VTIME] = 0;
        libc::tcsetattr(0, libc::TCSANOW, &t);
        saved
    };
    let mut b = [0u8; 1];
    let got = std::io::stdin().read(&mut b);
    // SAFETY: restores what tcgetattr read.
    unsafe { libc::tcsetattr(0, libc::TCSANOW, &saved) };
    let answer = match got {
        Ok(1) => match b[0] {
            b'\n' | b'\r' => default,
            k => panpak_core::i18n::is_yes(&char::from(k).to_string(), true),
        },
        _ => return None,
    };
    let yes = tr(m::YES_WORDS).chars().next();
    eprintln!("{}", if answer { yes.unwrap_or('y') } else { 'n' });
    Some(answer)
}

/// The file of an app (`apps/<id>/protected-asked`) that remembers what the questions of the terminal were asked about.
const ASKED: &str = "protected-asked";

fn already_asked(appdir: &Path, st: &Status) -> bool {
    std::fs::read_to_string(appdir.join(ASKED)).is_ok_and(|t| t.trim() == st.question_token())
}

/// The two questions of a program of the terminal, asked where the person is. `true` when the person answered (so they are not asked again).
fn ask_in_terminal(st: &Status) -> bool {
    let mut answered = false;
    eprintln!("panpak: {}\n{}", st.title(), st.body());
    if let Some(u) = &st.update {
        let with_permissions = !u.new_permissions.is_empty();
        if with_permissions {
            eprintln!(
                "{}",
                tr("This update asks for more than the version you have:")
            );
            for p in u.limited.iter().chain(&u.new_permissions) {
                eprintln!("  {p}");
            }
            eprintln!(
                "{}",
                tr("If you do not accept, you stay on the current version.")
            );
        }
        let question = fill(
            &tr(if with_permissions {
                m::ASK_UPDATE_NEW
            } else {
                m::ASK_UPDATE
            }),
            &[("name", st.name.clone())],
        );
        let answer = ask_key(&question, !with_permissions);
        answered |= answer.is_some();
        if answer == Some(true) {
            match act_update(
                &st.app_id,
                true,
                st.update.as_ref().map(|u| u.record.as_path()),
            ) {
                Outcome::Done | Outcome::NothingReady | Outcome::NeedsAccept => {}
                Outcome::Waits => eprintln!(
                    "{}",
                    fill(&tr(m::UPDATE_WAITS), &[("name", st.name.clone())])
                ),
                Outcome::Failed(why) => eprintln!(
                    "{}",
                    fill(
                        &tr(m::UPDATE_FAILED),
                        &[("name", st.name.clone()), ("why", why)]
                    )
                ),
            }
            return answered;
        }
    }
    if st.internet_back_on {
        let answer = ask_key(
            &fill(&tr(m::ASK_INTERNET_OFF), &[("name", st.name.clone())]),
            false,
        );
        answered |= answer.is_some();
        if answer == Some(true) {
            let _ = set_internet(&st.app_id, false);
            eprintln!("{}", internet_off_text(&st.name, st.reach));
        }
    } else {
        eprintln!("{}", risk(&st.name, st.reach));
        let answer = ask_key(
            &fill(&tr(m::ASK_INTERNET), &[("name", st.name.clone())]),
            false,
        );
        answered |= answer.is_some();
        if answer == Some(true) {
            let _ = set_internet(&st.app_id, true);
            eprintln!(
                "{}",
                fill(&tr(m::INTERNET_ON_NOW), &[("name", st.name.clone())])
            );
        }
    }
    answered
}

/// The state for one start. `not_kept`: the start is not kept in, whatever the permissions say (`start_not_kept`).
fn status_for_start(app_id: &str, not_kept: bool) -> Result<Option<Status>> {
    let mut st = status_of(app_id)?;
    if let Some(s) = st.as_mut().filter(|s| not_kept && s.reach == Reach::Kept) {
        s.reach = Reach::Partial;
    }
    Ok(st)
}

/// Whether a start is not kept in, whatever the permissions say. `with_file`: it opens a file that the app may change (`--panpak-open` without
/// `--panpak-open-readonly`); without the document portal the file is given to the app directly, with its folder too when it may rename it, and a
/// file or a folder that a program of the computer reads is a way out (KL-14). Or another copy of the app runs: one router serves all the copies,
/// and a copy that runs may not be kept in (started with such a file, or with the internet back on), so a later start is not told that the app is.
fn start_not_kept(app_id: &str, with_file: bool) -> bool {
    with_file || another_copy_runs(app_id)
}

/// Whether a copy of the app holds the lock that the copies hold while they run (`$XDG_RUNTIME_DIR/panpak/<h>/lock`, shared, PANPAK-FORMAT.md
/// §9.2), or the lock where runtimes before the short folder name put it (`stalelocks::old_copy_alive`): asked before this start takes it,
/// without waiting. No lock file counts as no copy. Anything that cannot be looked at (a link, a FIFO, another error) counts as a copy that runs.
/// The exclusive lock is held only for the test: a copy that starts in that moment waits for it, or does not empty the shared folders that time.
fn another_copy_runs(app_id: &str) -> bool {
    if panpak_core::validate_app_id(app_id).is_err() {
        return true;
    }
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return true;
    };
    crate::app_space(app_id)
        .and_then(|s| panpak_core::stalelocks::copies_alive(&runtime, &s))
        .unwrap_or(true)
}

/// `panpak protected-start <app-id> [--with-file]`: run by the stub at a start, before anything of the app is read, when the app is marked as in
/// protected mode. It shows the state the way that fits how the app was started and, for a program of the terminal with an interactive terminal,
/// asks the questions. It never fails the start: the stub goes on whatever happens here.
pub fn cmd_start(app_id: &str, with_file: bool) -> Result<()> {
    let not_kept = start_not_kept(app_id, with_file);
    let Some(st) = status_for_start(app_id, not_kept)? else {
        // The mark was out of date: the state is the one that the floor and the revision say.
        if let Some(man) = installed_manifest(&appdir_of(app_id)?) {
            let _ = release::sync_protected(&appdir_of(app_id)?, revision_of(&man));
        }
        return Ok(());
    };
    let interactive = is_tty(0) && is_tty(2);
    match (st.kind, interactive) {
        (Kind::Graphical, _) => {
            if is_tty(2) {
                eprintln!("panpak: {}", st.line());
            }
            spawn_notice(app_id, not_kept);
        }
        (Kind::Terminal, true) => {
            // Asked once. After an answer, even a "no", the start has the short line only, until a new version is ready.
            let appdir = appdir_of(app_id)?;
            // An app that does not start here is not asked about the internet: the start ends with its refusal just after.
            if already_asked(&appdir, &st) || st.reach == Reach::DoesNotStart {
                eprintln!("panpak: {}", st.line());
            } else if ask_in_terminal(&st) {
                // Taken again, because the answer may have changed the state (the internet back on, an update done).
                if let Ok(Some(now)) = status_for_start(app_id, not_kept) {
                    let _ = std::fs::write(appdir.join(ASKED), now.question_token());
                }
            }
        }
        (Kind::Terminal, false) => eprintln!("panpak: {}", st.line()),
    }
    Ok(())
}

/// Start the notification as a process of its own, detached: it waits for the button, and the start does not. `not_kept` is decided by the start,
/// before its own copy holds the lock, and passed on.
fn spawn_notice(app_id: &str, not_kept: bool) {
    use std::os::unix::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["protected-notice", app_id]);
    if not_kept {
        cmd.arg("--not-kept");
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe; the notice leaves the process group of the app and survives its end.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let _ = cmd.spawn();
}

/// `panpak protected-notice <app-id> [--not-kept]` (started by `cmd_start`, never by a person): the notification, with the button "Update now" only when an update is
/// ready, and what the button does.
pub fn cmd_notice(app_id: &str, pressed: bool, not_kept: bool) -> Result<()> {
    let Some(st) = status_for_start(app_id, not_kept)? else {
        return Ok(());
    };
    // `--pressed`: what happens when the button is pressed, without the notification (for a front end that has its own button, and for the tests).
    if pressed {
        update_with_windows(&st);
        return Ok(());
    }
    // No bus, no notification service: nothing to show and nothing to wait for.
    let Ok(mut conn) = panpak_core::dbus::Connection::session(std::time::Duration::from_secs(3))
    else {
        return Ok(());
    };
    use panpak_core::dbus::Value;
    let Some(owner) = crate::dialog::notification_owner(&mut conn) else {
        return Ok(());
    };
    // The button only when the answer can be heard, and only from the service: another client's `ActionInvoked` is no answer (the same functions as the questions of
    // `dialog.rs`). A button that nobody hears is not shown.
    let key = crate::dialog::word()
        .map(|w| format!("update-{w}"))
        .filter(|_| st.update.is_some() && crate::dialog::subscribe(&mut conn, &["ActionInvoked"]));
    let actions = match &key {
        Some(k) => vec![Value::str(k), Value::str(&tr(m::UPDATE_NOW))],
        None => Vec::new(),
    };
    let args = vec![
        Value::str("Panpak"),
        Value::U32(0),
        Value::str("dialog-warning-symbolic"),
        Value::str(&st.title()),
        Value::str(&st.body()),
        Value::Array("s".into(), actions),
        Value::Array("{sv}".into(), Vec::new()),
        Value::I32(NOTICE_SHOWN_MS),
    ];
    let Ok(reply) = conn.call(
        &owner,
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        args,
        vec![],
    ) else {
        return Ok(());
    };
    if key.is_none() {
        return Ok(());
    }
    let Some(Value::U32(id)) = reply.body.first().cloned() else {
        return Ok(());
    };
    let pressed = conn.wait_signal(NOTICE_WAIT, |msg| {
        crate::dialog::action_of(msg, &owner, id) == key
    });
    if matches!(pressed, Ok(Some(_))) {
        update_with_windows(&st);
    }
    Ok(())
}

/// What the button does: when the update asks for permissions the person has not seen, a window shows them first; then the update.
fn update_with_windows(st: &Status) {
    let Some(u) = &st.update else { return };
    let accept = !u.new_permissions.is_empty();
    if accept {
        let mut text = format!(
            "{}\n",
            tr("This update asks for more than the version you have:")
        );
        for p in u.limited.iter().chain(&u.new_permissions) {
            text.push_str(&format!("\n  {p}"));
        }
        text.push_str(&format!(
            "\n\n{}",
            tr("If you do not accept, you stay on the current version.")
        ));
        let title = fill(&tr(m::UPDATE_DIALOG_TITLE), &[("name", st.name.clone())]);
        match dialog::ask(
            &st.app_id,
            &title,
            &text,
            &tr(m::UPDATE_DIALOG_OK),
            &tr(m::NOT_NOW),
        ) {
            Answer::Yes => {}
            // No button in time: the update stays staged, and the question comes back with the next notice.
            Answer::No | Answer::Unanswered => return,
            Answer::NoTool => {
                return tell(
                    &st.title(),
                    &fill(
                        &tr(m::NO_DIALOG_FOR_PERMISSIONS),
                        &[("name", st.name.clone()), ("id", st.app_id.clone())],
                    ),
                )
            }
        }
    }
    match act_update(
        &st.app_id,
        accept,
        st.update.as_ref().map(|u| u.record.as_path()),
    ) {
        Outcome::Done | Outcome::NothingReady | Outcome::NeedsAccept => {}
        Outcome::Waits => tell(
            &st.title(),
            &fill(&tr(m::UPDATE_WAITS), &[("name", st.name.clone())]),
        ),
        Outcome::Failed(why) => tell(
            &st.title(),
            &fill(
                &tr(m::UPDATE_FAILED),
                &[("name", st.name.clone()), ("why", why)],
            ),
        ),
    }
}

/// `panpak protected-action <update|internet-on|internet-off> [--accept-new-permissions] <app-id>`: the actions, for a front end of its own. Prints one line of
/// JSON: `{"result": "done" | "waits" | "needs_accept" | "nothing_ready" | "failed", "why": ...}`; the exit status is 0 unless the action failed.
pub fn cmd_action(what: &str, app_id: &str, accept: bool) -> Result<()> {
    let j = crate::remove::json_str;
    let (result, why) = match what {
        "update" => match act_update(app_id, accept, None) {
            Outcome::Done => ("done", String::new()),
            Outcome::Waits => ("waits", String::new()),
            Outcome::NeedsAccept => ("needs_accept", String::new()),
            Outcome::NothingReady => ("nothing_ready", String::new()),
            Outcome::Failed(why) => ("failed", why),
        },
        "internet-on" | "internet-off" => match set_internet(app_id, what == "internet-on") {
            Ok(()) => ("done", String::new()),
            Err(e) => ("failed", panpak_core::err_text(&e)),
        },
        other => panpak_core::bail_code!(
            ErrorCode::E5001,
            "unknown action {other}: update, internet-on or internet-off"
        ),
    };
    println!(
        "{{\"result\":{},\"why\":{}}}",
        j(result),
        if why.is_empty() {
            "null".to_string()
        } else {
            j(&why)
        }
    );
    if result == "failed" {
        bail!("{why}");
    }
    Ok(())
}

/// `panpak allow-internet [--undo] [--yes] [--ask] <app-id>`. With `--ask` (the menu action) the confirmation is a window; otherwise, for a script, `--yes`
/// answers, and without it an interactive terminal is asked and anything else is refused.
pub fn cmd_allow_internet(app_id: &str, undo: bool, yes: bool, ask: bool) -> Result<()> {
    let appdir = appdir_of(app_id)?;
    let Some(man) = installed_manifest(&appdir) else {
        panpak_core::bail_code!(ErrorCode::E2004, "{app_id} is not installed")
    };
    let name = clean_name(&man);
    let vals = || [("name", name.clone())];
    let on_now = release::internet_is_back_on(&appdir);
    let reach = reach_of(&appdir);
    if undo {
        set_internet(app_id, false)?;
        println!("{}", internet_off_text(&name, reach));
        return Ok(());
    }
    let seen = panpak_core::trust::read_known(&appdir)?.map_or(0, |s| s.floor_in_force());
    if release::below(revision_of(&man), seen).is_none() {
        if ask {
            tell(
                &fill(&tr(m::PROTECTED_TITLE), &vals()),
                &fill(&tr(m::INTERNET_NOT_NEEDED), &vals()),
            );
            return Ok(());
        }
        bail!("{}", fill(&tr(m::INTERNET_NOT_NEEDED), &vals()));
    }
    if ask {
        // The menu: a window that explains, and the answer. The same action turns the internet off again when it is on.
        let (title, text, ok) = if on_now {
            (
                fill(&tr(m::INTERNET_OFF_DIALOG_TITLE), &vals()),
                String::new(),
                tr(m::INTERNET_OFF_LABEL).into_owned(),
            )
        } else {
            (
                fill(&tr(m::INTERNET_DIALOG_TITLE), &vals()),
                risk(&name, reach),
                tr(m::INTERNET_ON_LABEL).into_owned(),
            )
        };
        let text = if text.is_empty() { title.clone() } else { text };
        match dialog::ask(app_id, &title, &text, &ok, &tr(m::NOT_NOW)) {
            Answer::Yes => {
                set_internet(app_id, !on_now)?;
                tell(
                    &fill(&tr(m::PROTECTED_TITLE), &vals()),
                    &if on_now {
                        internet_off_text(&name, reach)
                    } else {
                        fill(&tr(m::INTERNET_ON_DONE), &vals())
                    },
                );
            }
            // No button in time: nothing changes, and the menu action asks again.
            Answer::No | Answer::Unanswered => {}
            Answer::NoTool => tell(
                &fill(&tr(m::PROTECTED_TITLE), &vals()),
                &fill(
                    &tr(if on_now {
                        m::NO_DIALOG_FOR_INTERNET_OFF
                    } else {
                        m::NO_DIALOG_FOR_INTERNET
                    }),
                    &[("name", name.clone()), ("id", app_id.to_string())],
                ),
            ),
        }
        return Ok(());
    }
    println!("{}", risk(&name, reach));
    if !yes {
        if !(is_tty(0) && is_tty(2)) {
            return Err(coded(
                ErrorCode::E5004,
                tr(m::NEEDS_CONFIRMATION).into_owned(),
            ));
        }
        if ask_key(&fill(&tr(m::ASK_INTERNET), &vals()), false) != Some(true) {
            return Err(coded(
                ErrorCode::E1003,
                "turning the internet back on: cancelled".to_string(),
            ));
        }
    }
    set_internet(app_id, true)?;
    println!("{}", fill(&tr(m::INTERNET_ON_DONE), &vals()));
    Ok(())
}

/// `panpak protected [--json] [<app-id>]`: the state of protected mode, for people and for a front end. Without an id, every app that is in the mode.
pub fn cmd_protected(json: bool, app_id: Option<&str>) -> Result<()> {
    let ids: Vec<String> = match app_id {
        Some(id) => vec![id.to_string()],
        None => installed_ids(),
    };
    // One app whose trust record cannot be read is an error: it is not known whether it is in the mode.
    if let Some(id) = app_id {
        status_of(id)?;
    }
    let states: Vec<Status> = ids
        .iter()
        .filter_map(|id| status_of(id).ok().flatten())
        .collect();
    if json {
        // An app that is not here, or whose record cannot be read, is an error: `null` would say that it is not in protected mode.
        if let Some(id) = app_id {
            panpak_core::ensure_code!(
                installed_opened(&appdir_of(id)?).is_some(),
                ErrorCode::E2004,
                "{id} is not installed, or its record cannot be read"
            );
        }
        // For one app `null` is "not in protected mode"; without an id, the apps that are in it.
        #[derive(serde::Serialize)]
        struct One {
            protected: Option<Document>,
        }
        #[derive(serde::Serialize)]
        struct All {
            apps: Vec<Document>,
            /// Installed apps whose record cannot be read: whether they are in the mode is not known.
            unreadable: Vec<String>,
        }
        let mut docs: Vec<Document> = states.iter().map(Status::document).collect();
        match app_id {
            Some(_) => crate::json::print(One {
                protected: docs.pop(),
            })?,
            None => crate::json::print(All {
                apps: docs,
                unreadable: ids
                    .iter()
                    .filter(|id| {
                        status_of(id).is_err()
                            || appdir_of(id).is_ok_and(|d| installed_opened(&d).is_none())
                    })
                    .cloned()
                    .collect(),
            })?,
        }
        return Ok(());
    }
    if states.is_empty() {
        println!(
            "{}",
            if app_id.is_some() {
                "not in protected mode"
            } else {
                "no app is in protected mode"
            }
        );
    }
    for st in &states {
        println!("{}", doctor_text(st));
    }
    for (id, e) in ids.iter().filter_map(|id| Some((id, status_of(id).err()?))) {
        println!("{id}: not known: {}", panpak_core::err_text(&e));
    }
    Ok(())
}

pub(crate) fn installed_ids() -> Vec<String> {
    let Ok(store) = store_dir() else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(store.join("apps")) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| panpak_core::validate_app_id(n).is_ok())
        .filter(|n| !crate::unfinished::is(&store.join("apps").join(n)))
        .collect();
    ids.sort();
    ids
}

/// What `doctor` and `panpak protected` say of an app in protected mode: only what protected mode keeps away from it on this system (`Reach`).
fn doctor_text(st: &Status) -> String {
    let id = match (st.reach, st.internet_back_on) {
        (Reach::Kept, false) => m::PROTECTED_DOCTOR,
        (Reach::Kept, true) => m::PROTECTED_DOCTOR_NET,
        (Reach::NotIsolated, _) => m::PROTECTED_DOCTOR_NOT_ISOLATED,
        (Reach::DoesNotStart, _) => m::PROTECTED_DOCTOR_REPORTED,
        (Reach::Partial, _) => m::PROTECTED_DOCTOR_REPORTED,
    };
    let text = fill(
        &tr(id),
        &[("name", st.name.clone()), ("id", st.app_id.clone())],
    );
    match st.reach {
        Reach::Partial => format!(
            "{text} {}",
            fill(&tr(m::PROTECTED_PARTIAL_NOTE), &[("name", st.name.clone())])
        ),
        _ => text,
    }
}

/// The words that `list` puts after the status of an app in protected mode.
pub fn list_text(reach: Reach, internet_back_on: bool) -> String {
    tr(match (reach, internet_back_on) {
        (Reach::Kept, false) => m::PROTECTED_LIST,
        (Reach::Kept, true) => m::PROTECTED_LIST_NET,
        (Reach::NotIsolated, _) => m::PROTECTED_LIST_NOT_ISOLATED,
        (Reach::DoesNotStart | Reach::Partial, _) => m::PROTECTED_LIST_REPORTED,
    })
    .into_owned()
}

/// The lines that `doctor` prints for the apps that are in protected mode.
pub fn doctor_lines() -> Vec<String> {
    installed_ids()
        .into_iter()
        .filter_map(|id| status_of(&id).ok().flatten())
        .map(|st| doctor_text(&st))
        .collect()
}

/// The lines that `doctor` prints about the trust of each installed app: where its updates come from (and who said so), and the note of a change of channel that
/// took a release of the same revision with other bytes (an error of the author).
pub fn trust_lines() -> Vec<String> {
    let mut out = Vec::new();
    for id in installed_ids() {
        let Ok(appdir) = appdir_of(&id) else { continue };
        let name = installed_manifest(&appdir)
            .map(|m| clean_name(&m))
            .unwrap_or_else(|| id.clone());
        let url = std::fs::read_to_string(appdir.join("update.url"))
            .ok()
            .map(|u| u.trim().to_string());
        out.push(format!(
            "{name} ({id}): {}",
            super::updates_line(url.as_deref())
        ));
        if let Some(note) = panpak_core::trust::read(&appdir).and_then(|s| s.switch_note) {
            out.push(fill(&tr(m::DOCTOR_SWITCH), &[("name", name)]));
            // The details (the app and what was recorded) come after the sentence, not in it.
            out.push(format!("  {id}: {note}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Status {
        fn document_text(&self) -> String {
            serde_json::to_string(&self.document()).unwrap()
        }
    }

    fn man(extra: &str) -> Manifest {
        toml::from_str(&format!(
            "[app]\nid=\"org.x\"\nname=\"X\"\nversion=\"1\"\nentry=\"x\"\n{extra}[update]\nkey=\"ed25519:{}\"\n",
            "0".repeat(64)
        ))
        .unwrap()
    }

    #[test]
    fn the_reach_follows_the_view_the_rows_and_the_origin() {
        let origin = format!(
            "[origin]\nconverted_from=\"X.AppImage\"\nversion=\"1\"\nsha256=\"{}\"\nsigned_by_upstream=false\n",
            "ef".repeat(32)
        );
        let never = || -> usize {
            panic!("the tree is read only for a package that may start without the view")
        };
        // In the view: only rows that keep the app in give Kept, and only where the document portal does not give every app the files
        // chosen and opened, writable.
        assert_eq!(Reach::classify(true, false, &man(""), never), Reach::Kept);
        assert_eq!(Reach::classify(true, true, &man(""), never), Reach::Partial);
        for (p, row) in [
            ("network=true\nexec_written=true\n", "exec-written"),
            ("devices=[\"gamepad\"]\n", "devices"),
        ] {
            let m = man(&format!("[permissions]\n{p}"));
            assert!(
                panpak_core::permissions::items(&m)
                    .iter()
                    .any(|i| i.id == row),
                "{p}: {row}"
            );
            assert_eq!(Reach::classify(true, false, &m, never), Reach::Kept, "{p}");
        }
        // Every other row counts as a way to programs on this computer that can reach the internet: the folders, read-only too, and the rows whose
        // rule is not given yet (`home`).
        for p in [
            "home=\"ro\"\n",
            "xdg_dirs=[{name=\"download\",access=\"rw\"}]\n",
            "xdg_dirs=[{name=\"music\",access=\"ro\"}]\n",
            "[[permissions.home_paths]]\npath=\"Notes\"\naccess=\"ro\"\n",
            "[[permissions.home_paths]]\npath=\".\"\naccess=\"ro\"\n",
            "[[permissions.home_paths]]\npath=\".ssh\"\naccess=\"ro\"\n",
            "x11=true\n",
            "gvfs=true\n",
            "printing=true\n",
            "audio=true\n",
            "notifications=true\n",
            "home=\"rw\"\n",
            "sockets_allow=[\"/run/docker.sock\"]\n",
            "[[permissions.home_paths]]\npath=\"Notes\"\naccess=\"rw\"\n",
        ] {
            assert_eq!(
                Reach::classify(true, false, &man(&format!("[permissions]\n{p}")), never),
                Reach::Partial,
                "{p}"
            );
        }
        for (path, row) in [(".", "home-all-read"), (".ssh", "home-secret-read")] {
            let m = man(&format!(
                "[permissions]\n[[permissions.home_paths]]\npath=\"{path}\"\naccess=\"ro\"\n"
            ));
            assert!(
                panpak_core::permissions::items_in(None, &m)
                    .iter()
                    .any(|i| i.id == row),
                "{path}: {row}"
            );
        }
        assert_eq!(
            Reach::classify(true, false, &man("[permissions]\nhost=\"always\"\n"), never),
            Reach::Kept
        );
        // Without the view: a converted package that starts without it, or nothing.
        assert_eq!(
            Reach::classify(false, false, &man(&origin), || 0),
            Reach::NotIsolated
        );
        assert_eq!(
            Reach::classify(false, false, &man(&origin), || 1),
            Reach::DoesNotStart
        );
        assert_eq!(
            Reach::classify(false, false, &man(""), never),
            Reach::DoesNotStart
        );
        assert_eq!(
            Reach::classify(
                false,
                false,
                &man(&format!(
                    "{origin}[permissions]\ninner_sandbox=\"chromium\"\n"
                )),
                never
            ),
            Reach::DoesNotStart
        );
    }

    #[test]
    fn every_row_of_the_permissions_has_a_decision_for_protected_mode() {
        use panpak_core::permissions::{Level, ROWS};
        for r in ROWS {
            let decided = [
                KEEPS_IN.contains(&r.id),
                REACHES_HOST.contains(&r.id),
                r.level == Level::NotIsolated,
            ];
            assert_eq!(
                decided.iter().filter(|d| **d).count(),
                1,
                "{}: decide whether it keeps the app in (KEEPS_IN) or reaches programs of the computer (REACHES_HOST)",
                r.id
            );
        }
        for id in KEEPS_IN.iter().chain(REACHES_HOST) {
            assert!(ROWS.iter().any(|r| r.id == *id), "{id} is no row");
        }
    }

    #[test]
    fn the_actions_follow_the_update_and_the_internet() {
        let mut st = Status {
            app_id: "org.x".into(),
            name: "X".into(),
            kind: Kind::Graphical,
            floor: 2,
            revision: 1,
            internet_back_on: false,
            update: None,
            reach: Reach::Kept,
        };
        assert_eq!(st.actions(), vec!["internet_on"]);
        // The texts say only what protected mode keeps away from the app on this system (in the language of the person, as shown).
        let x = |id: &'static str| fill(&tr(id), &[("name", "X".to_string())]);
        let xd = |id: &'static str| {
            fill(
                &tr(id),
                &[("name", "X".to_string()), ("id", "org.x".to_string())],
            )
        };
        let not_isolated = format!(
            "{} {}",
            x(m::PROTECTED_REPORTED),
            x(m::PROTECTED_NOT_ISOLATED_NOTE)
        );
        // Kept: no internet; with the internet turned back on, the texts say that.
        assert_eq!(st.line(), x(m::PROTECTED_LINE));
        assert!(st.body().starts_with(&x(m::PROTECTED_BODY)));
        assert_eq!(doctor_text(&st), xd(m::PROTECTED_DOCTOR));
        assert_eq!(list_text(Reach::Kept, false), tr(m::PROTECTED_LIST));
        assert_eq!(risk("X", Reach::Kept), x(m::INTERNET_RISK));
        assert_eq!(internet_off_text("X", Reach::Kept), x(m::INTERNET_OFF_DONE));
        let back_on = Status {
            internet_back_on: true,
            ..st.clone()
        };
        assert_eq!(back_on.line(), x(m::PROTECTED_LINE_NET));
        assert_eq!(doctor_text(&back_on), xd(m::PROTECTED_DOCTOR_NET));
        assert_eq!(list_text(Reach::Kept, true), tr(m::PROTECTED_LIST_NET));
        // Very high risk (without the view, or a permission of that level): every text says that protected mode keeps nothing away.
        for back in [false, true] {
            let ni = Status {
                reach: Reach::NotIsolated,
                internet_back_on: back,
                ..st.clone()
            };
            assert_eq!(ni.line(), not_isolated);
            assert!(ni.body().starts_with(&not_isolated));
            assert_eq!(doctor_text(&ni), xd(m::PROTECTED_DOCTOR_NOT_ISOLATED));
            assert_eq!(
                list_text(Reach::NotIsolated, back),
                tr(m::PROTECTED_LIST_NOT_ISOLATED)
            );
            assert!(ni.document_text().contains("\"reach\":\"not-isolated\""));
        }
        assert_eq!(risk("X", Reach::NotIsolated), not_isolated);
        assert_eq!(
            internet_off_text("X", Reach::NotIsolated),
            format!(
                "{} {}",
                x(m::INTERNET_OFF_DONE),
                x(m::PROTECTED_NOT_ISOLATED_NOTE)
            )
        );
        // Partial (in the view, with a permission that reaches programs on this computer that can reach the internet): no "without internet", no
        // "does not run programs"; the note says why.
        let partial = format!(
            "{} {}",
            x(m::PROTECTED_REPORTED),
            x(m::PROTECTED_PARTIAL_NOTE)
        );
        let pa = Status {
            reach: Reach::Partial,
            ..st.clone()
        };
        assert_eq!(pa.line(), partial);
        assert!(pa.body().starts_with(&partial));
        assert_eq!(
            doctor_text(&pa),
            format!(
                "{} {}",
                xd(m::PROTECTED_DOCTOR_REPORTED),
                x(m::PROTECTED_PARTIAL_NOTE)
            )
        );
        assert_eq!(
            list_text(Reach::Partial, false),
            tr(m::PROTECTED_LIST_REPORTED)
        );
        assert_eq!(
            risk("X", Reach::Partial),
            format!("{} {}", x(m::INTERNET_RISK), x(m::PROTECTED_PARTIAL_NOTE))
        );
        assert_eq!(
            internet_off_text("X", Reach::Partial),
            format!(
                "{} {}",
                x(m::INTERNET_OFF_DONE),
                x(m::PROTECTED_PARTIAL_NOTE)
            )
        );
        assert!(pa.document_text().contains("\"reach\":\"partial\""));
        let pa_on = Status {
            internet_back_on: true,
            ..pa.clone()
        };
        assert_eq!(pa_on.line(), x(m::PROTECTED_LINE_NET));
        assert!(!pa_on.body().contains("without internet"));
        // With the internet turned back on, the body of an app in the view does not say that it runs without it.
        assert!(
            back_on.body().starts_with(&x(m::PROTECTED_REPORTED))
                && !back_on.body().contains("without internet")
        );
        // Does not start here: only what the author said.
        let ds = Status {
            reach: Reach::DoesNotStart,
            ..st.clone()
        };
        assert_eq!(ds.line(), x(m::PROTECTED_REPORTED));
        assert!(ds.body().starts_with(&x(m::PROTECTED_REPORTED)));
        assert_eq!(doctor_text(&ds), xd(m::PROTECTED_DOCTOR_REPORTED));
        assert_eq!(
            list_text(Reach::DoesNotStart, false),
            tr(m::PROTECTED_LIST_REPORTED)
        );
        assert_eq!(st.reach, Reach::Kept);
        // No text of protected mode says that the files are safe (English ids: what every catalog translates).
        for id in [
            m::PROTECTED_BODY,
            m::PROTECTED_LINE,
            m::PROTECTED_LINE_NET,
            m::PROTECTED_DOCTOR,
            m::PROTECTED_DOCTOR_NET,
            m::PROTECTED_REPORTED,
            m::PROTECTED_NOT_ISOLATED_NOTE,
        ] {
            assert!(!id.to_lowercase().contains("safe"), "{id}");
        }
        // Where protected mode keeps nothing away, or the app does not start, nothing says that it is kept off the internet.
        for id in [
            m::PROTECTED_REPORTED,
            m::PROTECTED_NOT_ISOLATED_NOTE,
            m::PROTECTED_LIST_NOT_ISOLATED,
            m::PROTECTED_LIST_REPORTED,
            m::PROTECTED_DOCTOR_NOT_ISOLATED,
            m::PROTECTED_DOCTOR_REPORTED,
            m::PROTECTED_PARTIAL_NOTE,
        ] {
            assert!(
                !id.contains("no internet") && !id.contains("without internet"),
                "{id}"
            );
        }
        st.update = Some(Update {
            record: PathBuf::new(),
            version: "2".into(),
            new_permissions: vec!["a \"b\"".into()],
            limited: None,
            accepted: false,
        });
        st.internet_back_on = true;
        assert_eq!(st.actions(), vec!["update", "internet_off"]);
        let j = st.document_text();
        assert!(
            j.contains("\"actions\":[\"update\",\"internet_off\"]")
                && j.contains("\"new_permissions\":[\"a \\\"b\\\"\"]")
                && j.contains("\"kind\":\"graphical\""),
            "{j}"
        );
        assert!(
            j.contains("\"texts\":{\"title\":") && j.contains("\"protected\":true"),
            "{j}"
        );
    }
}
