// SPDX-License-Identifier: MIT OR Apache-2.0
//! `panpak list` and `panpak remove`. Rules: PANPAK-FORMAT.md §9.6, THREAT-MODEL.md "Removal".
//!
//! Everything below the store, the user data, the cache and the runtime folder is reached through
//! descriptors of folders (`panpak_core::safefs`): no path is built from strings after a folder
//! was opened, and a link is never followed.
use super::{
    confirm, desktop_is_ours, desktop_path, launcher_is_ours, legacy_desktop_path,
    refresh_desktop_database, store_dir,
};
use anyhow::{Context, Result};
use panpak_core::space::Space;
use panpak_core::{
    coded, ensure_code,
    i18n::{self, tr},
    messages as m,
    removal::{
        is_record_tmp, valid_package_name, Journal, DATA_USED, JOURNAL_FILE, MAX_JOURNAL_BYTES,
    },
    safefs::{Dir, Kind},
    ErrorCode,
};
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn os(s: &str) -> OsString {
    OsString::from(s)
}

/// Remove the folder of `space` below `/dev/shm/panpak-<uid>-tmp` and `/dev/shm/panpak-<uid>` (the shared `/tmp` and `/dev/shm` of the copies
/// of an app in the view), and what was moved aside for it after a partial removal (`.left-<pid>-<id>`). A top folder that is missing, a
/// link, not ours or open to others is left alone. Returns the problems.
fn remove_in_system_shm(space: &Space) -> Vec<String> {
    // SAFETY: geteuid(2) cannot fail.
    let uid = unsafe { libc::geteuid() };
    let Ok(shm) = Dir::open_path(std::path::Path::new("/dev/shm")) else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    for top in [format!("panpak-{uid}-tmp"), format!("panpak-{uid}")] {
        let Ok(Some(d)) = shm.open_dir_opt(OsStr::new(&top)) else {
            continue;
        };
        if !d.fstat().is_ok_and(|s| s.uid == uid && s.mode & 0o077 == 0) {
            continue;
        }
        let left = d
            .list()
            .map(|l| {
                l.into_iter()
                    .filter(|e| panpak_core::safefs::is_left_of(e, OsStr::new(space.name())))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for name in std::iter::once(OsString::from(space.name())).chain(left) {
            match d.remove_all(&name) {
                Ok(r) if r.failed == 0 => {}
                Ok(r) => problems.extend(r.failures),
                Err(e) => problems.push(format!("/dev/shm/{top}/{}: {e}", name.to_string_lossy())),
            }
        }
    }
    problems
}

/// The store folder, or `None` while nothing was ever installed.
struct Store {
    root: Dir,
}

impl Store {
    fn open() -> Result<Option<Store>> {
        let path = store_dir()?;
        match Dir::open_path(&path) {
            Ok(root) => Ok(Some(Store { root })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(coded(
                ErrorCode::E2003,
                format!(
                    "cannot open the store {}: {e} (a link in its place is not followed)",
                    path.display()
                ),
            )),
        }
    }

    /// A folder of the store, `None` when it is not there. A link in its place is an error.
    fn sub(&self, name: &str) -> Result<Option<Dir>> {
        self.root.open_dir_opt(OsStr::new(name)).map_err(|e| coded(ErrorCode::E2003, format!("the store folder {name} cannot be used: {e} (a link in its place is not followed)")))
    }
}

/// The folder `<base>/panpak` of a base such as the cache folder, `None` when not there.
fn under(base: Option<PathBuf>, name: &str) -> Option<Dir> {
    let b = Dir::open_path(&base?).ok()?;
    b.open_dir_opt(OsStr::new(name)).ok().flatten()
}

fn cache_panpak() -> Option<Dir> {
    under(dirs::cache_dir(), "panpak")
}

pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

pub(crate) fn human(b: u64) -> String {
    const U: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if b < 1024 {
        return format!("{b} B");
    }
    let mut v = b as f64 / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", U[i])
}

pub(crate) fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                o.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// What `list` says of a version that this panpak cannot read.
pub const UNREAD_NEWER: &str = "made with a newer Panpak: update Panpak";
pub const UNREAD_DAMAGED: &str = "its record is damaged: install the app again";
pub const UNREAD_MISSING: &str = "its record is missing: install the app again";
pub const UNREAD_NOW: &str = "its record could not be read now";

/// What the manifest and footer of a package file say.
struct PkgInfo {
    id: String,
    name: String,
    version: String,
    root: String,
    revision: u64,
    perms: Vec<panpak_core::permissions::Item>,
    trust: Option<panpak_core::trust::Trust>,
    updates_host: Option<String>,
}

/// The package, or what to tell the person when this panpak cannot read it: a package made with a newer panpak is not a damaged one.
fn read_pkg(packages: &Dir, name: &OsStr) -> std::result::Result<PkgInfo, &'static str> {
    let read = || -> Result<_> {
        let mut f = packages.open_file(name)?;
        let (ft, _) = panpak_core::record::read_any_footer(&mut f)?;
        let (m, _) = panpak_core::verify(&mut f, &ft)?;
        Ok((ft, m))
    };
    let (ft, m) = read().map_err(|e| {
        if panpak_core::code_of(&e, ErrorCode::E2000) == ErrorCode::E0002 {
            UNREAD_NEWER
        } else if panpak_core::record::not_read(&e) {
            UNREAD_NOW
        } else {
            UNREAD_DAMAGED
        }
    })?;
    let perms = panpak_core::permissions::items(&m);
    let revision = m.release.as_ref().map_or(0, |r| r.revision);
    let version = panpak_core::version_said(&m).to_string();
    let url = m.update.as_ref().and_then(|u| u.url.as_deref());
    Ok(PkgInfo {
        updates_host: url.and_then(crate::update_host),
        id: m.app.id,
        name: m.app.name,
        version,
        root: panpak_core::hex(&ft.root),
        revision,
        perms,
        trust: m.trust,
    })
}

/// The name of a record (`<id>@<version>@<root>.rec`) for the person: without the version when `convert` made it.
fn said_name(name: &str) -> String {
    let parts: Vec<&str> = name.split('@').collect();
    match parts[..] {
        [id, v, root] if panpak_core::made_form(v) => format!("{id}@{root}"),
        _ => name.to_string(),
    }
}

fn package_names(packages: &Option<Dir>) -> Vec<String> {
    let Some(p) = packages else { return Vec::new() };
    let mut v: Vec<String> = p
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|n| n.into_string().ok())
        .filter(|n| valid_package_name(n))
        .collect();
    v.sort();
    v
}

/// Everything known about one app id.
pub struct Facts {
    pub id: String,
    pub in_apps: bool,
    /// The folder of the app is of a first install that is not done, or did not end: `in_apps` is false.
    unfinished: bool,
    pub problems: Vec<String>,
    /// How many of the problems are that a part of the app is not there: installing it again puts it back.
    pub parts_missing: usize,
    pub name: Option<String>,
    pub version: Option<String>,
    pub packages: Vec<String>,
    pub package_bytes: u64,
    pub roots: Vec<String>,
    pub tree_bytes: u64,
    pub data_bytes: Option<u64>,
    pub cache_bytes: Option<u64>,
    /// What the installed version asks for; `None` when there is no readable current package.
    pub perms: Option<Vec<panpak_core::permissions::Item>>,
    pub has_launcher: bool,
    pub has_desktop: bool,
    pub has_icon: bool,
    /// Protected mode (the installed version is below the floor its author set): `Some(true)` when the person turned the internet back on.
    pub protected: Option<bool>,
    /// The person took the app out of the menu with `panpak hide`.
    pub menu_hidden: bool,
    /// Where updates come from: the host of `[update].url` (`None` when the app has none) and who named the place (`author`).
    pub updates_host: Option<String>,
    pub updates_source: String,
    /// An update that is staged: its version, and whether it waits for the user (it asks for permissions that the installed version does not have).
    pub pending: Option<(String, bool)>,
    /// The person already accepted those permissions while a copy was running: the next start applies it and asks nothing.
    pub pending_accepted: bool,
    /// When the background verification last came to the end of the files of the installed version.
    pub last_round: Option<u64>,
}

impl Facts {
    pub fn status(&self) -> &'static str {
        if !self.in_apps && self.packages.is_empty() {
            "data-only"
        } else if self.problems.is_empty() {
            "ok"
        } else {
            "incomplete"
        }
    }
    fn part_missing(&mut self, what: String) {
        self.problems.push(what);
        self.parts_missing += 1;
    }
    fn found_anything(&self) -> bool {
        self.in_apps
            || !self.packages.is_empty()
            || self.data_bytes.is_some()
            || self.cache_bytes.is_some()
            || self.has_launcher
            || self.has_desktop
            || self.has_icon
    }
}

struct Ctx {
    store: Option<Store>,
    apps: Option<Dir>,
    packages: Option<Dir>,
    trees: Option<Dir>,
    farms: Option<Dir>,
    userdata: Option<Dir>,
    cache: Option<Dir>,
}

impl Ctx {
    /// Is the tree of `root` there and complete? A tree that the system does not let us look at is not reported as missing.
    fn has_files(&self, root: &str) -> bool {
        let Some(trees) = &self.trees else {
            return false;
        };
        match trees.open_dir_opt(OsStr::new(root)) {
            Ok(Some(t)) => !matches!(t.lstat(OsStr::new(".complete")), Ok(None)),
            Ok(None) => false,
            Err(_) => true,
        }
    }

    fn open() -> Result<Ctx> {
        let store = Store::open()?;
        let (apps, packages, trees, farms, userdata) = match &store {
            Some(s) => (
                s.sub("apps")?,
                s.sub("packages")?,
                s.sub("trees")?,
                s.sub("farms")?,
                s.sub("userdata")?,
            ),
            None => (None, None, None, None, None),
        };
        Ok(Ctx {
            store,
            apps,
            packages,
            trees,
            farms,
            userdata,
            cache: cache_panpak(),
        })
    }

    fn app_ids(&self) -> Vec<String> {
        let mut ids: HashSet<String> = HashSet::new();
        for d in [&self.apps, &self.userdata].into_iter().flatten() {
            for n in d.list().unwrap_or_default() {
                if let Ok(s) = n.into_string() {
                    // Data of another owner of the id (`<id>@<16 digits>`).
                    let s = Space::parse(&s).map_or(s, |x| x.id().to_string());
                    // `<id>.in-use` beside the data folder is the mark "in use", not an app.
                    if panpak_core::validate_app_id(&s).is_ok() && !s.ends_with(".in-use") {
                        ids.insert(s);
                    }
                }
            }
        }
        let mut v: Vec<String> = ids.into_iter().collect();
        v.sort();
        v
    }

    fn facts(&self, id: &str) -> Facts {
        self.facts_sized(id, true)
    }

    /// `sized`: also what everything takes on the disk, which reads every folder of the app; else the sizes are zero.
    fn facts_sized(&self, id: &str, sized: bool) -> Facts {
        let mut f = Facts {
            id: id.to_string(),
            in_apps: false,
            unfinished: false,
            problems: Vec::new(),
            parts_missing: 0,
            name: None,
            version: None,
            packages: Vec::new(),
            package_bytes: 0,
            roots: Vec::new(),
            tree_bytes: 0,
            data_bytes: None,
            cache_bytes: None,
            perms: None,
            has_launcher: false,
            pending: None,
            pending_accepted: false,
            last_round: None,
            has_desktop: false,
            has_icon: false,
            protected: None,
            menu_hidden: false,
            updates_host: None,
            updates_source: panpak_core::trust::SOURCE_AUTHOR.to_string(),
        };
        // A first install that is not done, or did not end, is no app.
        f.unfinished = crate::protected::appdir_of(id).is_ok_and(|d| crate::unfinished::is(&d));
        let appdir = self.apps.as_ref().filter(|_| !f.unfinished).and_then(|a| {
            match a.lstat(OsStr::new(id)) {
                Ok(Some(st)) => Some((a, st)),
                _ => None,
            }
        });
        let mut current_pkg: Option<String> = None;
        let mut installed_trust: Option<panpak_core::trust::Trust> = None;
        // What the folder of the app says about protected mode: the highest floor seen, and the person's choice.
        let (mut floor_seen, mut internet_back_on) = (0u64, false);
        let mut opened = false;
        if let Some((apps, st)) = appdir {
            f.in_apps = true;
            if st.kind != Kind::Dir {
                f.problems
                    .push("its store folder is a link or a file".into());
            } else if let Ok(d) = apps.open_dir(OsStr::new(id)) {
                opened = true;
                let state = crate::protected::appdir_of(id)
                    .ok()
                    .and_then(|d| panpak_core::trust::read(&d));
                floor_seen = state.as_ref().map_or(0, |s| s.floor_in_force());
                if let Some(s) = &state {
                    f.updates_source = s.source.clone();
                }
                f.updates_host = read_text(&d, OsStr::new("update.url"))
                    .and_then(|u| crate::update_host(u.trim()));
                internet_back_on = matches!(d.lstat(OsStr::new(panpak_core::release::INTERNET_BACK_ON)), Ok(Some(st)) if st.kind == Kind::File);
                f.menu_hidden = matches!(d.lstat(OsStr::new(panpak_core::desktop::MENU_HIDDEN)), Ok(Some(st)) if st.kind == Kind::File);
                let bg = read_text(&d, OsStr::new(panpak_core::bgstate::FILE))
                    .map(|t| panpak_core::bgstate::parse(&t))
                    .unwrap_or_default();
                if bg.damaged > 0 {
                    f.problems.push(format!("{} file(s) do not match the signed index (for example {}): run `panpak repair {id}`", bg.damaged, bg.damaged_first));
                }
                f.last_round = (bg.last_round > 0).then_some(bg.last_round);
                if let Ok(Some(l)) = d.lstat(OsStr::new(panpak_core::pending::LINK)) {
                    if l.kind == Kind::Link {
                        let target = d
                            .read_link(OsStr::new(panpak_core::pending::LINK))
                            .ok()
                            .and_then(|t| {
                                std::path::Path::new(&t)
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                            });
                        let state = crate::protected::appdir_of(id)
                            .ok()
                            .and_then(|d| panpak_core::pending::read_state(&d));
                        if let (Some(t), Some(p)) = (target, self.packages.as_ref()) {
                            if let Ok(i) = read_pkg(p, OsStr::new(&t)) {
                                f.pending =
                                    Some((i.version, state.is_some_and(|s| s.needs_accept)));
                                f.pending_accepted = state.is_some_and(|s| s.accepted);
                            }
                        }
                    }
                }
                match d.lstat(OsStr::new("current")) {
                    Ok(Some(c)) if c.kind == Kind::Link => {
                        current_pkg = d.read_link(OsStr::new("current")).ok().and_then(|t| {
                            std::path::Path::new(&t)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                        });
                    }
                    Ok(Some(_)) => f.problems.push("`current` is not a link".into()),
                    _ => f.part_missing("no `current` link".into()),
                }
            } else {
                f.problems.push("its store folder cannot be opened".into());
            }
        }
        // Packages of the app: by file name, then by what their manifest says.
        if let Some(p) = self.packages.as_ref().filter(|_| !f.unfinished) {
            // `<id>@<version>@<root>.rec`: `@` is in no app id, so the name says whose the record is (an id that is the start of another one takes nothing of it).
            let prefix = format!("{id}@");
            for n in package_names(&self.packages)
                .into_iter()
                .filter(|n| n.starts_with(&prefix))
            {
                let info = read_pkg(p, OsStr::new(&n));
                let ours = info.as_ref().map_or(true, |i| i.id == id);
                if !ours {
                    continue;
                }
                if let Ok(Some(st)) = p.lstat(OsStr::new(&n)) {
                    f.package_bytes += st.blocks * 512;
                }
                let is_current = current_pkg.as_deref() == Some(n.as_str());
                if is_current {
                    // Only whether they are there, so that the list stays fast; `panpak doctor <app>` reads them.
                    if info.as_ref().is_ok_and(|i| !self.has_files(&i.root)) {
                        f.part_missing(files_missing(id, f.updates_host.is_some()));
                    }
                }
                match info {
                    Ok(i) => {
                        // An install that did not end left no current version, and the name is known.
                        if f.name.is_none() && current_pkg.is_none() {
                            f.name = Some(i.name.clone());
                        }
                        if is_current {
                            f.name = Some(i.name.clone());
                            f.version = Some(i.version.clone());
                            f.perms = Some(i.perms.clone());
                            // What the signed manifest says; the file beside it is a copy.
                            f.updates_host = i.updates_host.clone();
                            installed_trust = i.trust.clone();
                            f.protected = (i.revision < floor_seen).then_some(internet_back_on);
                        }
                        if !f.roots.contains(&i.root) {
                            f.roots.push(i.root);
                        }
                    }
                    Err(_) if is_record_tmp(&n) => {}
                    Err(why) if is_current => f.problems.push(why.into()),
                    Err(why) => f.problems.push(format!("another version ({n}): {why}")),
                }
                f.packages.push(n);
            }
        }
        // A version of a newer Panpak may have a key record that this one does not read, and one that could not be read now may be such a version: only that is said.
        if !f
            .problems
            .iter()
            .any(|p| p == UNREAD_NEWER || p == UNREAD_NOW)
            && opened
        {
            let appdir = crate::protected::appdir_of(id).ok();
            f.problems
                .extend(appdir.and_then(|d| key_problem(&d, id, installed_trust.as_ref())));
        }
        if f.in_apps {
            match &current_pkg {
                Some(c) if f.packages.contains(c) => {}
                Some(c) => f.part_missing(format!("the package {c} is missing")),
                None => {}
            }
            // Two versions of an app have most of their files in common: each is counted once.
            let mut seen = std::collections::HashSet::new();
            for r in f.roots.iter().filter(|_| sized) {
                if let Some(t) = &self.trees {
                    f.tree_bytes += t.disk_usage_once(OsStr::new(r), &mut seen).unwrap_or(0);
                }
                if let Some(t) = &self.farms {
                    f.tree_bytes += t.disk_usage_once(OsStr::new(r), &mut seen).unwrap_or(0);
                }
            }
        }
        // The folders of its space, never folders named by the id: they may be of another owner.
        let space = crate::store_dir()
            .and_then(|s| crate::data_space(&s, id, None))
            .ok();
        let used = |d: &Dir| {
            let name = OsStr::new(space.as_ref()?.name());
            d.lstat(name).ok().flatten().map(|_| {
                if sized {
                    d.disk_usage(name).unwrap_or(0)
                } else {
                    0
                }
            })
        };
        f.data_bytes = self.userdata.as_ref().and_then(used);
        f.cache_bytes = self.cache.as_ref().and_then(used);
        if let Some(bin) = dirs::home_dir()
            .map(|h| h.join(".local/bin"))
            .and_then(|p| Dir::open_path(&p).ok())
        {
            f.has_launcher = matches!(bin.lstat(OsStr::new(id)), Ok(Some(_)));
        }
        if let Some(apps_dir) = dirs::data_dir()
            .map(|d| d.join("applications"))
            .and_then(|p| Dir::open_path(&p).ok())
        {
            f.has_desktop = matches!(
                apps_dir.lstat(&os(&panpak_core::desktop::desktop_id(id)
                    .map(|d| format!("{d}.desktop"))
                    .unwrap_or_default())),
                Ok(Some(_))
            );
        }
        f.has_icon = !crate::icons::present(id).is_empty();
        if f.in_apps || !f.packages.is_empty() {
            if !f.has_launcher {
                f.part_missing("no launcher".into());
            }
            if !f.has_desktop {
                f.part_missing("no desktop entry".into());
            }
        }
        f
    }
}

/// What the store has of `id`; `sized`: also what it takes on the disk, which reads every folder of the app. None when nothing of it is there.
pub fn facts_of(id: &str, sized: bool) -> Result<Option<Facts>> {
    let f = Ctx::open()?.facts_sized(id, sized);
    Ok(f.found_anything().then_some(f))
}

/// `panpak list [--json]`.
pub fn cmd_list(json: bool) -> Result<()> {
    let ctx = Ctx::open()?;
    recover_removals(&ctx);
    let ids = ctx.app_ids();
    let mut facts: Vec<Facts> = ids.iter().map(|id| ctx.facts_sized(id, !json)).collect();
    // The folder of a first install that did not end is not an app.
    facts.retain(|f| !f.unfinished || f.found_anything());
    if json {
        return crate::frontend::list(&facts);
    }
    if facts.is_empty() {
        println!("no apps installed. Install one with `panpak install <file.panpak>`.");
        return Ok(());
    }
    let rows: Vec<[String; 8]> = facts
        .iter()
        .map(|f| {
            let mut status = if f.problems.is_empty() {
                f.status().to_string()
            } else {
                format!("{}: {}", f.status(), f.problems.join(", "))
            };
            // Only what protected mode keeps away from this app on this system (`protected::Reach`), read only for an app in protected mode.
            if let Some(back_on) = f.protected {
                let reach = crate::protected::appdir_of(&f.id)
                    .map_or(crate::protected::Reach::NotIsolated, |d| {
                        crate::protected::reach_of(&d)
                    });
                status.push_str(&format!(
                    " ({})",
                    crate::protected::list_text(reach, back_on)
                ));
            }
            if crate::full_access_since(&f.id).is_some() {
                status.push_str(&format!(" ({})", tr(m::FULL_ACCESS_LIST)));
            }
            if f.menu_hidden {
                status.push_str(&format!(" ({})", tr(m::MENU_HIDDEN_LIST)));
            }
            if let Some((v, waits)) = &f.pending {
                // An unknown version is not named: "(update waits for you …)".
                let v = if v.is_empty() {
                    String::new()
                } else {
                    format!("{v} ")
                };
                if *waits {
                    status.push_str(&format!(
                        " (update {v}waits for you: `panpak update --accept-new-permissions {}`)",
                        f.id
                    ));
                } else if crate::protected::appdir_of(&f.id)
                    .ok()
                    .and_then(|d| panpak_core::pending::read_state(&d))
                    .is_some_and(|s| {
                        s.by_hand && !s.enters_by_itself(panpak_core::config::load().updates)
                    })
                {
                    let id = &f.id;
                    status.push_str(&format!(" (update {v}is ready: `panpak update {id}`)"));
                } else {
                    status.push_str(&format!(" (update {v}is ready: applied at the next start)"));
                }
            }
            let data = f.data_bytes.unwrap_or(0) + f.cache_bytes.unwrap_or(0);
            [
                clean(&f.id),
                clean(f.name.as_deref().unwrap_or("-")),
                match f.version.as_deref() {
                    None => "-".into(),
                    Some("") => tr(m::FRONT_VERSION_UNKNOWN).into_owned(),
                    Some(v) => clean(v),
                },
                if f.in_apps || !f.packages.is_empty() {
                    human(f.package_bytes + f.tree_bytes)
                } else {
                    "-".into()
                },
                if f.data_bytes.is_some() || f.cache_bytes.is_some() {
                    human(data)
                } else {
                    "-".into()
                },
                f.perms.as_deref().map_or("-".to_string(), |p| {
                    panpak_core::permissions::short_summary(panpak_core::i18n::current(), p)
                }),
                f.updates_host.as_deref().map_or("none".to_string(), |h| {
                    format!("{} ({})", clean(h), clean(&f.updates_source))
                }),
                clean(&status),
            ]
        })
        .collect();
    let head = [
        "ID",
        "NAME",
        "VERSION",
        "APP",
        "DATA",
        "PERMISSIONS",
        "UPDATES",
        "STATUS",
    ];
    let mut w = head.map(str::len);
    for r in &rows {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(c.chars().count());
        }
    }
    let line = |r: &[String]| {
        let cells: Vec<String> = r
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if i == 7 {
                    c.clone()
                } else {
                    format!("{c:<width$}", width = w[i])
                }
            })
            .collect();
        println!("{}", cells.join("  "));
    };
    line(&head.map(String::from));
    for r in &rows {
        line(r);
    }
    println!();
    println!("APP is the packages and the unpacked trees on disk (a tree shared by two apps is counted in both); DATA is the settings, data and cache of the app; UPDATES is where the app gets new versions (the host that its author named), or `none`.");
    Ok(())
}

fn read_text(d: &Dir, name: &OsStr) -> Option<String> {
    let mut f = d.open_file(name).ok()?;
    let mut buf = Vec::new();
    (&mut f).take(1 << 20).read_to_end(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

/// Remove the launcher and the desktop entries panpak wrote for the app. Returns what was removed and what stayed.
fn entries_of(id: &str) -> Result<Vec<PathBuf>> {
    let mut out = vec![desktop_path(id)?, legacy_desktop_path(id)?];
    let dir = out[0]
        .parent()
        .context("no folder of entries")?
        .to_path_buf();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let space = name
            .to_str()
            .and_then(|n| n.strip_suffix(".desktop"))
            .and_then(|n| n.strip_prefix("panpak_"))
            .and_then(|n| n.split_once('.'))
            .and_then(|(tag, of)| Space::parse(&format!("{of}@{tag}")));
        if space.is_some_and(|s| s.id() == id) && !out.contains(&e.path()) {
            out.push(e.path());
        }
    }
    Ok(out)
}

fn remove_integration(id: &str, removed: &mut Vec<String>, kept: &mut Vec<String>) -> Result<()> {
    let launcher_path = dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(id);
    if let Ok(bin) = Dir::open_path(launcher_path.parent().context("no parent")?) {
        if let Ok(Some(st)) = bin.lstat(OsStr::new(id)) {
            let ours = st.kind == Kind::File
                && read_text(&bin, OsStr::new(id)).is_some_and(|t| launcher_is_ours(&t, id));
            if ours {
                bin.unlink(OsStr::new(id))
                    .with_context(|| format!("remove {}", launcher_path.display()))?;
                removed.push(format!("launcher {}", launcher_path.display()));
            } else {
                kept.push(format!(
                    "{} (not a launcher written by panpak, or a link: not touched)",
                    launcher_path.display()
                ));
            }
        }
    }
    // The icon of the app is a file of its tree (nothing is copied since the entry names it by path); what an earlier panpak copied to the user's hicolor
    // goes, when its bytes are an icon of a version the store still names (this runs before the store is touched).
    if let Ok(store) = crate::store_dir() {
        let (gone, left) = crate::icons::forget_legacy(&store, id)?;
        if !gone.is_empty() {
            if let [p] = gone.as_slice() {
                removed.push(format!("icon {}", p.display()));
            } else {
                removed.push(format!(
                    "icons: {} files, for example {}",
                    gone.len(),
                    gone[0].display()
                ));
            }
        }
        for p in left {
            kept.push(format!(
                "{} (not an icon that panpak made: not touched)",
                p.display()
            ));
        }
    }
    let mut touched = false;
    // One app of an id is installed at a time, so every entry with a name of the id is of this one, also when its key record does not say which name it had.
    let entries = entries_of(id)?;
    let names: Vec<String> = entries
        .iter()
        .filter_map(|p| p.file_name()?.to_str().map(String::from))
        .filter(|n| n.starts_with("panpak"))
        .collect();
    for path in entries {
        let Some(dir) = path.parent().and_then(|p| Dir::open_path(p).ok()) else {
            continue;
        };
        let name = path.file_name().context("no file name")?.to_os_string();
        if let Ok(Some(st)) = dir.lstat(&name) {
            let ours = st.kind == Kind::File
                && read_text(&dir, &name).is_some_and(|t| desktop_is_ours(&t, id, &launcher_path));
            if ours {
                dir.unlink(&name)
                    .with_context(|| format!("remove {}", path.display()))?;
                removed.push(format!("desktop entry {}", path.display()));
                touched = true;
            } else {
                kept.push(format!(
                    "{} (not written by panpak, or a link: not touched)",
                    path.display()
                ));
            }
        }
    }
    if touched {
        if let Some(d) = desktop_path(id)?.parent() {
            refresh_desktop_database(d);
        }
    }
    for name in &names {
        forget_in_mimeapps(name, removed, kept);
    }
    Ok(())
}

/// The user may have chosen the entry as the default app of a type (the desktop writes that in `mimeapps.list`). With the
/// entry gone that line would stay; it is taken out. Only the name of our entry is touched; a file that is not a plain
/// file of a size that makes sense is left alone.
fn forget_in_mimeapps(desktop_id: &str, removed: &mut Vec<String>, kept: &mut Vec<String>) {
    let Some(home) = dirs::home_dir() else { return };
    let config = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
    for path in [
        config.join("mimeapps.list"),
        home.join(".local/share/applications/mimeapps.list"),
    ] {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() || meta.len() > 1 << 20 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(new) = panpak_core::desktop::mimeapps_without(&text, desktop_id) else {
            continue;
        };
        use std::os::unix::fs::PermissionsExt;
        match panpak_core::desktop::write_file_atomic(
            &path,
            new.as_bytes(),
            meta.permissions().mode() & 0o777,
        ) {
            Ok(()) => removed.push(format!("{desktop_id} in {}", path.display())),
            Err(e) => kept.push(format!(
                "{} (could not take {desktop_id} out: {e})",
                path.display()
            )),
        }
    }
}

/// What `list` and `doctor` say of an installed app whose trust record is not whole, is not the one of the installed version (whose signed `[trust]` is `installed`, when it
/// could be read), is of a newer panpak, or could not be read now: only the first two ask for a removal.
pub fn key_problem(
    appdir: &std::path::Path,
    id: &str,
    installed: Option<&panpak_core::trust::Trust>,
) -> Option<String> {
    let way_out = || {
        format!(
            "remove the app with `panpak remove {id}`, {}",
            panpak_core::trust::REMOVE_AND_TRUST_AGAIN
        )
    };
    let e = match panpak_core::trust::read_pinned(appdir) {
        Ok(state) => {
            // Looked at twice: an update may have changed the key between the reading of the version and the one of the record.
            let same_now = || {
                let now = panpak_core::durable::resolve_link(&appdir.join("current")).ok()?;
                let now = panpak_core::record::open_verified(&now)
                    .ok()?
                    .manifest
                    .trust?;
                let state = panpak_core::trust::read(appdir)?;
                Some(panpak_core::trust::pins(&state, &now))
            };
            let other = !panpak_core::trust::pins(&state?, installed?) && same_now() == Some(false);
            return other.then(|| {
                format!(
                    "the record of its author's key names another key than the one of the installed version: {}",
                    way_out()
                )
            });
        }
        Err(e) => e,
    };
    Some(match panpak_core::code_of(&e, ErrorCode::E2000) {
        ErrorCode::E1004 => format!(
            "the record of its author's key is damaged or missing: {}",
            way_out()
        ),
        ErrorCode::E0002 => {
            "the record of its author's key was written by a newer Panpak: update Panpak".into()
        }
        _ => {
            let file = appdir.join(panpak_core::trust::FILE);
            let why = std::fs::read(&file).err();
            let why = why.map_or(String::new(), |e| format!(" ({}: {e})", file.display()));
            format!("the record of its author's key could not be read now{why}")
        }
    })
}

/// What `list` and `doctor` say of an installed app whose files are not in the store.
pub fn files_missing(id: &str, updates: bool) -> String {
    if updates {
        format!("its files are missing: run `panpak repair {id}`")
    } else {
        "its files are missing: install the app again".into()
    }
}

/// The roots of the trees that the packages in the store use, but for the packages `ours`. `None` when it cannot be known (the folder cannot be listed, or a name does not say
/// the root): then a tree may be in use by another app, and it stays for the collection. The names are enough: a package that this panpak cannot read uses its tree too.
fn roots_in_use(packages: &Option<Dir>, ours: &[String]) -> Option<HashSet<String>> {
    let mut set = HashSet::new();
    let Some(p) = packages else { return Some(set) };
    for n in p.list().ok()? {
        let n = n.to_str()?;
        let record = n.ends_with(".rec") || n.ends_with(".panpak") || is_record_tmp(n);
        if !record || ours.iter().any(|o| o == n) {
            continue;
        }
        set.insert(panpak_core::record::name_parts(n)?.1.to_string());
        if let Ok((ft, _)) = p
            .open_file(OsStr::new(n))
            .map_err(anyhow::Error::from)
            .and_then(|mut f| panpak_core::record::read_any_footer(&mut f))
        {
            set.insert(panpak_core::hex(&ft.root));
        }
    }
    Some(set)
}

/// Delete what the journal lists from the shared parts of the store.
fn finish_journal(ctx: &Ctx, j: &Journal, out: &mut Vec<String>) -> Result<()> {
    let mut failures: Vec<String> = Vec::new();
    if let Some(p) = &ctx.packages {
        for n in &j.packages {
            match p.lstat(OsStr::new(n)) {
                Ok(Some(st)) if st.kind != Kind::Dir => match p.unlink(OsStr::new(n)) {
                    Ok(()) => out.push(format!("package {}", said_name(n))),
                    Err(e) => failures.push(format!("{}: {e}", said_name(n))),
                },
                _ => {}
            }
        }
    }
    let used = roots_in_use(&ctx.packages, &[]);
    // What the person left in the background of an app with full access: its files stay until a collection finds them free.
    let running =
        store_dir().map_or_else(|_| HashSet::new(), |s| crate::gc::in_use(&s.join("trees")));
    for r in &j.roots {
        if running.contains(r) {
            out.push(format!(
                "tree {} stays (a program still runs from it; `panpak gc` takes it later)",
                &r[..12]
            ));
            continue;
        }
        let Some(used) = &used else {
            out.push(format!(
                "tree {} stays (another package may use it)",
                &r[..12]
            ));
            continue;
        };
        if used.contains(r) {
            out.push(format!("tree {} stays (another package uses it)", &r[..12]));
            continue;
        }
        let mut gone = false;
        for (dir, name) in [
            (&ctx.trees, r.clone()),
            (&ctx.trees, format!("{r}.readonly")),
            (&ctx.trees, format!("{r}.lock")),
            (&ctx.trees, format!("{r}.langs")),
            (&ctx.trees, format!("{r}.partial")),
            (&ctx.farms, r.clone()),
        ] {
            if let Some(d) = dir {
                match d.remove_all(OsStr::new(&name)) {
                    Ok(rm) => {
                        gone |= rm.entries > 0;
                        failures.extend(rm.failures);
                    }
                    Err(e) => failures.push(format!("{name}: {e}")),
                }
            }
        }
        if gone {
            out.push(format!("tree {}", &r[..12]));
        }
    }
    ensure_code!(
        failures.is_empty(),
        ErrorCode::E2003,
        "part of the removal of {} could not be finished: {}",
        j.app_id,
        failures.join("; ")
    );
    Ok(())
}

/// What a deletion of data left: the files that look like documents, and what could not be deleted.
struct DataLeft {
    documents: u64,
    documents_bytes: u64,
    problems: Vec<String>,
}

/// Deletes the data and the cache of `space`, as the person chose; the caller has the locks. The files that look like documents stay where they are, and so does the note on whose they are.
/// Every way to delete the data of an app that is removed comes here, a removal that was interrupted too.
fn delete_data(ctx: &Ctx, store: &Path, space: &Space, out: &mut Vec<String>) -> Result<DataLeft> {
    let dirs = panpak_core::app_dirs(space)?;
    let name = OsStr::new(space.name());
    let mut left = DataLeft {
        documents: 0,
        documents_bytes: 0,
        problems: Vec::new(),
    };
    for (label, base, path) in [
        ("data", &ctx.userdata, &dirs.root),
        ("cache", &ctx.cache, &dirs.cache),
    ] {
        let Some(base) = base else { continue };
        let shown = path.display();
        let done = match base.lstat(name) {
            Ok(None) => continue,
            Ok(Some(st)) if st.kind != Kind::Dir => {
                left.problems.push(format!(
                    "{shown} is a link or a file: not followed and not removed (remove it yourself)"
                ));
                continue;
            }
            Ok(Some(_)) if label == "data" => base.remove_all_but_documents(name),
            Ok(Some(_)) => base.remove_all(name),
            Err(e) => Err(e),
        };
        match done {
            Ok(r) => {
                left.documents += r.documents;
                left.documents_bytes += r.documents_bytes;
                if r.failed > 0 {
                    let why = r.failures.join("; ");
                    left.problems.push(format!("{shown}: {why}"));
                } else if r.documents > 0 {
                    out.push(format!(
                        "{label} in {shown}, but for the files that look like yours"
                    ));
                } else {
                    out.push(format!("{label} {shown}"));
                }
            }
            Err(e) => left.problems.push(format!("{shown}: {e}")),
        }
        test_kill(label);
    }
    if left.documents == 0 && left.problems.is_empty() {
        panpak_core::owners::after_data_deleted(store, space)?;
    }
    Ok(left)
}

/// The files that look like documents in the private home of an app, and what they take on the disk; `None` when they cannot be counted while a person waits.
pub fn documents_in(home: &Path) -> Option<(u64, u64)> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    match Dir::open_path(home) {
        Ok(d) => d.documents(5000, until),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some((0, 0)),
        Err(_) => None,
    }
}

fn documents_said(n: u64) -> String {
    if n == 1 {
        return tr(m::DOCUMENTS_STAYED_ONE).into_owned();
    }
    i18n::fill(&tr(m::DOCUMENTS_STAYED), &[("n", n.to_string())])
}

/// The key that the note on the data of `space` names; none when the note does not say it for sure.
fn owner_of(store: &Path, space: &Space) -> Option<String> {
    match panpak_core::owners::read(store, space.name()) {
        panpak_core::owners::Found::Owner(o) => Some(o.key),
        _ => None,
    }
}

/// One interrupted removal. False: something uses the app or its data now, so it is for a later command.
fn finish_one(
    ctx: &Ctx,
    entry: &Dir,
    app: Option<&Path>,
    j: &Journal,
    done: &mut Vec<String>,
) -> Result<bool> {
    let (store, id) = (store_dir()?, j.app_id.as_str());
    let Ok(_app) = panpak_core::applock::lock_for(&store, id, std::time::Duration::ZERO) else {
        return Ok(false);
    };
    if let Some(app) = app {
        // The key and the floor of the app go with its folder and its record: beside its data first. A panpak from before those files may have been stopped here.
        let _ = panpak_core::owners::before_removal(&store, id, app);
    }
    let back = panpak_core::owners::installed(&store, id);
    let mut todo = j.clone();
    if back {
        // The app was installed again and may use the same record. What nobody uses is for a collection.
        todo.packages.clear();
    }
    finish_journal(ctx, &todo, done)?;
    let Some(space) = &j.data else {
        return Ok(true);
    };
    // From here on only the data are left to do: an app that is installed later loses nothing to this journal.
    todo.packages.clear();
    todo.roots.clear();
    write_journal(entry, &todo)?;
    let _ = entry.remove_all(OsStr::new("app"));
    let used = || !matches!(entry.lstat(OsStr::new(DATA_USED)), Ok(None));
    let _copies = match back || used() {
        true => None,
        false => {
            test_start_between(entry);
            match lock_no_copies_of(space, "the deletion of its data") {
                Ok(l) => Some(l),
                Err(_) => return Ok(false),
            }
        }
    };
    // Looked at again with the lock: a start can have marked the data, used them and ended just before. From here on none can.
    if back || used() {
        let vals = [("id", id.to_string()), ("space", space.name().to_string())];
        eprintln!(
            "panpak: {}",
            i18n::fill(&tr(m::DATA_STAYS_USED_AGAIN), &vals)
        );
        return Ok(true);
    }
    let there = |base: &Option<Dir>| {
        let st = base.as_ref().map(|b| b.lstat(OsStr::new(space.name())));
        !matches!(st, None | Some(Ok(None)))
    };
    let tmp = || {
        // Its big temporary files, which are on the disk too.
        if let Some(Ok(Some(tmp))) =
            (ctx.cache.as_ref()).map(|c| c.open_dir_opt(OsStr::new(".tmp")))
        {
            let _ = tmp.remove_all(OsStr::new(space.name()));
        }
    };
    if !there(&ctx.userdata) && !there(&ctx.cache) {
        tmp();
        // It was stopped when they were gone.
        return Ok(true);
    }
    let owner = owner_of(&store, space);
    if owner.is_none() || owner != j.owner {
        eprintln!("panpak: the data of {id} stays: it is not certain whose it is. To see it: panpak data {id}");
        return Ok(true);
    }
    // What cannot be deleted is said once, and not tried again by every command.
    let left = delete_data(ctx, &store, space, &mut Vec::new())?;
    if left.documents > 0 {
        let said = documents_said(left.documents);
        eprintln!("panpak: {id}: {said} (panpak data {id})");
    }
    for p in left.problems {
        eprintln!("panpak: {p}");
    }
    tmp();
    Ok(true)
}

/// Writes the journal of a removal over the one that is there, if any.
fn write_journal(entry: &Dir, j: &Journal) -> Result<()> {
    let new = OsStr::new("journal.new");
    let _ = entry.unlink(new);
    let mut f = entry.create_file(new)?;
    f.write_all(j.render().as_bytes())?;
    f.sync_all()?;
    Ok(entry.rename_over(new, entry, OsStr::new(JOURNAL_FILE))?)
}

/// Finish the removals that were interrupted: every entry of `removing/` is worked through from its journal.
/// Problems are reported on stderr and never stop the command that called this.
fn recover_removals(ctx: &Ctx) {
    let Some(store) = &ctx.store else { return };
    let Ok(Some(removing)) = store.sub("removing") else {
        return;
    };
    for entry in removing.list().unwrap_or_default() {
        let dir = match removing.open_dir(&entry) {
            Ok(d) => d,
            Err(_) => {
                // Not a folder: a stray file or a link. Remove it itself.
                let _ = removing.remove_all(&entry);
                continue;
            }
        };
        // Another panpak is working on it.
        if !dir.try_lock().unwrap_or(false) {
            continue;
        }
        let has_app = dir.lstat(OsStr::new("app")).ok().flatten().is_some();
        let journal = read_text_bytes(&dir, JOURNAL_FILE).or_else(|| {
            if has_app {
                read_text_bytes(&dir, "journal.new")
            } else {
                None
            }
        });
        let mut done = Vec::new();
        let journal = journal.as_deref().map(Journal::parse);
        let app = (crate::store_dir().ok().filter(|_| has_app))
            .map(|s| s.join("removing").join(&entry).join("app"));
        let result = match journal {
            Some(Ok(j)) => match finish_one(ctx, &dir, app.as_deref(), &j, &mut done) {
                Ok(true) => Ok(Some(j.app_id)),
                Ok(false) => continue,
                Err(e) => Err(e),
            },
            Some(Err(e)) => Err(e),
            None => Ok(None),
        };
        match result {
            Ok(id) => {
                drop(dir);
                match removing.remove_all(&entry) {
                    Ok(r) if r.failed == 0 => {
                        if let Some(id) = id {
                            eprintln!("panpak: finished an interrupted removal of {id}");
                        }
                    }
                    Ok(r) => eprintln!(
                        "panpak: could not delete {:?} in removing/: {}",
                        entry,
                        r.failures.join("; ")
                    ),
                    Err(e) => eprintln!("panpak: could not delete {:?} in removing/: {e}", entry),
                }
            }
            Err(e) => eprintln!(
                "panpak: could not finish an interrupted removal ({}): {e:#}",
                clean(&entry.to_string_lossy())
            ),
        }
    }
}

fn read_text_bytes(d: &Dir, name: &str) -> Option<Vec<u8>> {
    let mut f = d.open_file(OsStr::new(name)).ok()?;
    let mut buf = Vec::new();
    (&mut f)
        .take(MAX_JOURNAL_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

/// Called before the commands that use the store: finish removals that were interrupted.
pub fn recover() {
    if let Ok(ctx) = Ctx::open() {
        recover_removals(&ctx);
    }
}

fn unique_entry(removing: &Dir, id: &str) -> Result<OsString> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    for n in 0..100u32 {
        let name = os(&format!("{id}.{:x}{:x}{n:x}", std::process::id(), nanos));
        if removing.lstat(&name)?.is_none() {
            return Ok(name);
        }
    }
    Err(coded(
        ErrorCode::E2003,
        "cannot find a free name in removing/",
    ))
}

/// Test builds only: kill this process at a named point, to test that an interrupted removal is finished later.
#[cfg(debug_assertions)]
fn test_kill(point: &str) {
    if std::env::var("PANPAK_TEST_KILL_AT").is_ok_and(|v| v == point) {
        // SAFETY: raising SIGKILL on ourselves.
        unsafe { libc::raise(libc::SIGKILL) };
    }
}
#[cfg(not(debug_assertions))]
fn test_kill(_point: &str) {}

/// Test builds only: a start that marks the data and ends between the two looks of `finish_one`.
#[cfg(debug_assertions)]
fn test_start_between(entry: &Dir) {
    if std::env::var_os("PANPAK_TEST_START_BETWEEN").is_some() {
        entry.create_file(OsStr::new(DATA_USED)).unwrap();
    }
}
#[cfg(not(debug_assertions))]
fn test_start_between(_entry: &Dir) {}

/// Test builds only: make the removal slow by waiting `PANPAK_TEST_PAUSE_MS` milliseconds once the lock is held.
#[cfg(debug_assertions)]
fn test_pause() {
    if let Some(ms) = std::env::var("PANPAK_TEST_PAUSE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}
#[cfg(not(debug_assertions))]
fn test_pause() {}

/// The name of the app for a person, or its id.
fn app_name(ctx: &Ctx, id: &str) -> String {
    ctx.facts(id).name.unwrap_or_else(|| id.to_string())
}

/// Whether this process must move into a scope of its own before it removes anything. It must unless it already is in one of ours (`panpak-remove-...`, which this
/// command made, or the one a `remove --ask` made before it started `remove`). Nothing is guessed about the name of the unit the desktop used: the menu action runs in
/// `app-gnome-panpak.<id>-N.scope` on GNOME and in `app-panpak.<id>@<uuid>.service` on KDE, and a terminal in `app-org.kde.konsole-N.scope`. The portals take a caller by
/// the name of its unit (for `panpak.<id>` when the menu entry `panpak.<id>.desktop` exists), and the document portal refuses "the app" to revoke its own documents
/// (`Not enough permissions`; seen with the action "Uninstall" on GNOME and on KDE).
pub fn needs_own_scope(cgroup: &str) -> bool {
    let Some(path) = cgroup.lines().find_map(|l| l.strip_prefix("0::")) else {
        return false;
    };
    !path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .starts_with("panpak-remove-")
}

/// Moves this process into a scope of its own (see `needs_own_scope`), asking the user's systemd on `$XDG_RUNTIME_DIR/bus` as the runtime does for an app
/// (`dbus::start_scope`). The name `panpak-remove-<id>-<pid>.scope` gives no identity to the portals. Without a user manager, or when it refuses, nothing changes and the
/// removal goes on (the portal may then refuse the revoke, and the error says what to do).
fn leave_app_scope(id: &str) {
    let Ok(cgroup) = std::fs::read_to_string("/proc/self/cgroup") else {
        return;
    };
    if !needs_own_scope(&cgroup) {
        return;
    }
    let Some(bus) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|r| PathBuf::from(r).join("bus"))
        .filter(|b| b.exists())
    else {
        return;
    };
    let moved = panpak_core::dbus::Connection::open(&bus, std::time::Duration::from_secs(10))
        .and_then(|mut c| {
            panpak_core::dbus::start_scope(
                &mut c,
                &format!("panpak-remove-{id}-{}.scope", std::process::id()),
                &format!("Panpak: removing {id}"),
                std::process::id(),
                Some("app.slice"),
                false,
            )
        });
    if let Err(e) = moved {
        eprintln!("panpak: could not leave the scope of {id}: {e:#}");
    }
}

/// The lock that the copies of an app hold while they run, taken exclusively: while it is ours no copy is running and none starts
/// (a start waits for it). For `repair` and the like, which replace the files of the app. `what` says what it was for, in the message.
pub fn lock_no_copies(id: &str, what: &str) -> Result<std::fs::File> {
    lock_no_copies_of(
        &panpak_core::owners::space_of_app(&crate::store_dir()?, id)?,
        what,
    )
}

/// `lock_no_copies` for the copies that use the data of `space`, whether the app is installed or not.
pub fn lock_no_copies_of(space: &Space, what: &str) -> Result<std::fs::File> {
    let id = space.id();
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return Err(coded(ErrorCode::E2002, format!("XDG_RUNTIME_DIR is not set: cannot tell whether a copy of {id} is running, so {what} was not done")));
    };
    let rt_panpak = Dir::open_path(&runtime)
        .and_then(|d| d.create_dir(OsStr::new("panpak")))
        .map_err(|e| {
            coded(
                ErrorCode::E2002,
                format!("cannot use {}: {e}", runtime.display()),
            )
        })?;
    let rt_name = panpak_core::stalelocks::app_runtime_name(space);
    let rt_app = rt_panpak.create_dir(OsStr::new(&rt_name)).map_err(|e| {
        coded(
            ErrorCode::E2002,
            format!("cannot use the runtime folder of {id}: {e}"),
        )
    })?;
    let running = || {
        coded(ErrorCode::E2002, format!("a copy of {id} is running: close it (all its windows and background processes) and run the command again; {what} was not done"))
    };
    match rt_app.lock_file(OsStr::new("lock")) {
        // A copy that a runtime before the short folder name started holds only the lock of that time.
        Ok(Some(f)) => match panpak_core::stalelocks::old_copy_alive(&runtime, space) {
            Ok(false) => Ok(f),
            Ok(true) => Err(running()),
            Err(e) => Err(coded(ErrorCode::E2002, format!("cannot take the lock of {id}: {e:#}"))),
        },
        Ok(None) => Err(coded(ErrorCode::E2002, format!("a copy of {id} is running: close it (all its windows and background processes) and run the command again; {what} was not done"))),
        Err(e) => Err(coded(ErrorCode::E2002, format!("cannot take the lock of {id}: {e}"))),
    }
}

/// `panpak remove [--purge-data] [--yes] <app-id>`.
pub fn cmd_remove(id: &str, purge: bool, yes: bool) -> Result<()> {
    remove_as_said(id, purge, yes, None).map(|_| ())
}

/// What a removal did with the data.
pub struct Done {
    /// They were deleted, but for `documents` files that look like the person's.
    pub deleted: bool,
    pub documents: u64,
}

/// What the question was about: the installed version, by the hash that its author signed, and the data. The same files of another author, or installed again on other data, are something else.
#[derive(Debug, Clone, PartialEq)]
pub struct Agreed {
    signed: Option<[u8; 32]>,
    space: Option<Space>,
}

/// As they are now. An app with no whole version has none, which is something to agree on too.
fn as_it_is(store: &Path, id: &str) -> Agreed {
    let current = store.join("apps").join(id).join("current");
    Agreed {
        signed: panpak_core::durable::resolve_link(&current)
            .ok()
            .and_then(|c| panpak_core::record::signed_hash_of(&c).ok()),
        space: crate::data_space(store, id, None).ok(),
    }
}

/// `agreed`: what the person said yes to. When it is no longer so, nothing is removed.
pub fn remove_as_said(id: &str, purge: bool, yes: bool, agreed: Option<&Agreed>) -> Result<Done> {
    let done;
    {
        // The store lock, shared, while the app is taken away (the collection that follows needs it free).
        let _store_lock = match dirs::data_dir()
            .map(|d| d.join("panpak"))
            .filter(|s| s.is_dir())
        {
            Some(store) => Some(panpak_core::applock::store_shared(
                &store,
                crate::patience(),
            )?),
            None => None,
        };
        done = cmd_remove_inner(id, purge, yes, agreed)?;
    }
    // The blobs that only this app linked are garbage now (the grace time keeps what was made a moment ago).
    if let Ok(store) = dirs::data_dir()
        .context("no data dir")
        .map(|d| d.join("panpak"))
    {
        if store.is_dir() {
            crate::gc::after(&store, &[]);
        }
    }
    Ok(done)
}

/// What the question of the removal says of an app.
pub struct Look {
    /// What goes with the data, without the files that look like documents; `None` when the app has none.
    pub bytes: Option<u64>,
    /// How many those files are; `None` when they could not be counted.
    pub documents: Option<u64>,
    /// It is certain whose the data are.
    pub certain: bool,
}

/// What the question will be about. Taken before anything of it is read, the name too: a change meanwhile makes the yes fall, not the other way round.
pub fn agreement(id: &str) -> Result<Agreed> {
    panpak_core::validate_app_id(id)?;
    Ok(as_it_is(&crate::store_dir()?, id))
}

/// Whether a copy of the app is open.
pub fn is_open(id: &str) -> Result<bool> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    match (runtime, crate::data_space(&crate::store_dir()?, id, None)) {
        (Some(rt), Ok(space)) => panpak_core::stalelocks::copies_alive(&rt, &space),
        _ => Ok(false),
    }
}

/// The folder with the documents of an app that is not installed: a removal left them, or the app was only opened from its file. An error for one that is installed or open, when nothing is there, and
/// when there is more than one place: nobody knows then which one is meant. No error names a folder.
pub fn left(id: &str) -> Result<PathBuf> {
    let store = crate::store_dir()?;
    ensure_code!(
        !panpak_core::owners::installed(&store, id),
        ErrorCode::E5001,
        "{id} is installed"
    );
    ensure_code!(
        is_open(id).is_ok_and(|open| !open),
        ErrorCode::E2002,
        "{id} is open, or nobody knows whether it is"
    );
    let space = crate::data_space(&store, id, None).map_err(|_| {
        coded(
            ErrorCode::E5002,
            format!("it is not known which data of {id} are meant"),
        )
    })?;
    let root = panpak_core::app_dirs(&space)?.root;
    // (`Dir` follows no link in its place.)
    ensure_code!(
        documents_in(&root).is_none_or(|d| d.0 > 0) && Dir::open_path(&root).is_ok(),
        ErrorCode::E2004,
        "{id} left no files"
    );
    Ok(root)
}

/// Opens a folder with a program of the desktop, which goes on by itself.
pub fn open_folder(mut with: std::process::Command, folder: &Path) -> Result<()> {
    use std::{os::unix::process::CommandExt, process::Stdio};
    with.arg(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("open the folder")?;
    Ok(())
}

pub fn look(id: &str) -> Result<Look> {
    let store = crate::store_dir()?;
    let facts = Ctx::open()?.facts(id);
    let has = facts.data_bytes.is_some() || facts.cache_bytes.is_some();
    let known = crate::data_space(&store, id, None);
    let (mut documents, mut stays) = (Some(0), 0);
    if let Ok(space) = &known {
        let of = documents_in(&panpak_core::app_dirs(space)?.root);
        (documents, stays) = (of.map(|d| d.0), of.map_or(0, |d| d.1));
    }
    let all = facts.data_bytes.unwrap_or(0) + facts.cache_bytes.unwrap_or(0);
    Ok(Look {
        bytes: has.then(|| all.saturating_sub(stays)),
        documents,
        certain: known.is_ok_and(|s| panpak_core::owners::not_certain(&store, &s).is_none()),
    })
}

fn cmd_remove_inner(id: &str, purge: bool, yes: bool, agreed: Option<&Agreed>) -> Result<Done> {
    panpak_core::validate_app_id(id)?;
    leave_app_scope(id);
    let ctx = Ctx::open()?;
    recover_removals(&ctx);

    // No copy of the app may be alive: take the lock the copies hold. It stays ours until the end.
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let Some(runtime) = runtime else {
        return Err(coded(ErrorCode::E2002, format!("XDG_RUNTIME_DIR is not set: cannot tell whether a copy of {id} is running, so nothing was removed")));
    };
    let rt_panpak = Dir::open_path(&runtime)
        .and_then(|d| d.create_dir(OsStr::new("panpak")))
        .map_err(|e| {
            coded(
                ErrorCode::E2002,
                format!("cannot use {}: {e}", runtime.display()),
            )
        })?;
    // The data that the app used, as its key record says, also after an install that was stopped. With none they are the only ones that are there; when there are more, the person has to say which
    // ones are to be deleted. When it is not known, or the record cannot be read, no copy may run on any data of the id, and what is done below for a space is done for a name that nothing has.
    let store_path = crate::store_dir()?;
    let more = || {
        coded(
            ErrorCode::E2004,
            format!("{id} is not installed, and there is data of it in more than one place: nothing was removed. To look at it: panpak data {id}. To delete some: panpak data clear --space <name> {id}"),
        )
    };
    let known = crate::data_space(&store_path, id, None);
    let several = known
        .as_ref()
        .is_err_and(|e| panpak_core::code_of(e, ErrorCode::E2000) == ErrorCode::E5002);
    if several && purge {
        return Err(more());
    }
    let mut held = Vec::new();
    let space = match &known {
        Ok(s) => s.clone(),
        Err(_) => {
            for h in panpak_core::owners::spaces(&store_path, id)? {
                held.push(lock_no_copies_of(&h.space, "the removal")?);
            }
            panpak_core::owners::random_name(id)?
        }
    };
    let rt_name = panpak_core::stalelocks::app_runtime_name(&space);
    let rt_app = rt_panpak.create_dir(OsStr::new(&rt_name)).map_err(|e| {
        coded(
            ErrorCode::E2002,
            format!("cannot use the runtime folder of {id}: {e}"),
        )
    })?;
    let lock = match rt_app.lock_file(OsStr::new("lock")) {
        Ok(f) => f,
        Err(e) => {
            return Err(coded(
                ErrorCode::E2002,
                format!("cannot take the lock of {id}: {e}"),
            ))
        }
    };
    // A copy that a runtime before the short folder name started holds only the lock of that time (`old_copy_alive`).
    let old = panpak_core::stalelocks::old_copy_alive(&runtime, &space).map_err(|e| {
        coded(
            ErrorCode::E2002,
            format!("cannot take the lock of {id}: {e:#}"),
        )
    })?;
    let _lock = match lock {
        Some(f) if !old => f,
        _ => {
            return Err(panpak_core::told(
                ErrorCode::E2002,
                i18n::fill(&tr(m::IS_OPEN), &[("name", app_name(&ctx, id))]),
            ))
        }
    };

    // And no other command of panpak is changing this app (the store may not exist: then there is nothing to change and nothing to lock).
    let _app_lock = match dirs::data_dir()
        .map(|d| d.join("panpak"))
        .filter(|d| d.is_dir())
    {
        Some(store) => Some(panpak_core::applock::lock_for(
            &store,
            id,
            crate::patience(),
        )?),
        None => None,
    };
    test_pause();
    // An install may have ended while the lock was waited for: this command would work on the data of the app before.
    ensure_code!(
        match (&known, crate::data_space(&store_path, id, None)) {
            (Ok(_), Ok(now)) => now == space,
            (Err(_), Err(_)) => true,
            _ => false,
        },
        ErrorCode::E2002,
        "{id} was changed by another command: nothing was removed. Run the command again"
    );
    if let Some(then) = agreed {
        if as_it_is(&store_path, id) != *then {
            return Err(panpak_core::told(
                ErrorCode::E2002,
                i18n::fill(&tr(m::REMOVE_CHANGED), &[("name", app_name(&ctx, id))]),
            ));
        }
    }
    let mut facts = ctx.facts(id);
    // What an install that did not end left goes too.
    facts.in_apps |= facts.unfinished;
    ensure_code!(
        several || facts.found_anything(),
        ErrorCode::E2004,
        "{id} is not installed: nothing to remove (it was removed already, or never installed). `panpak list` shows the installed apps"
    );
    let app_part = facts.in_apps
        || !facts.packages.is_empty()
        || facts.has_launcher
        || facts.has_desktop
        || facts.has_icon;
    if !app_part && several {
        return Err(more());
    }
    if !app_part && !purge {
        let left: Vec<String> = [
            (&facts.data_bytes, "settings and data"),
            (&facts.cache_bytes, "cache"),
        ]
        .into_iter()
        .filter_map(|(b, what)| b.map(|b| format!("{what} ({})", human(b))))
        .collect();
        return Err(coded(
            ErrorCode::E2004,
            format!("{id} is not installed: no app to remove, but its {} {} left; `panpak data clear {id}` deletes {}", left.join(" and "), if left.len() > 1 { "are" } else { "is" }, if left.len() > 1 { "them" } else { "it" }),
        ));
    }
    // What the removal will free, worked out before anything goes: the packages, the trees no other app's
    // package uses, and the data and cache if they are deleted too. The shared blobs stay and are not counted.
    let others = roots_in_use(&ctx.packages, &facts.packages);
    let mut freed = facts.package_bytes;
    let goes = |r: &&String| others.as_ref().is_some_and(|o| !o.contains(*r));
    for r in facts.roots.iter().filter(goes) {
        for t in [&ctx.trees, &ctx.farms].into_iter().flatten() {
            freed += t.disk_usage(OsStr::new(r)).unwrap_or(0);
        }
    }
    if purge {
        freed += facts.data_bytes.unwrap_or(0) + facts.cache_bytes.unwrap_or(0);
    }

    let dirs = panpak_core::app_dirs(&space)?;
    // Data that are not for sure of this app stay: the app goes, and the person is told how to look at them.
    let unsure = match &known {
        Err(e) => Some(format!("{e:#}")),
        Ok(_) if purge => panpak_core::owners::not_certain(&store_path, &space),
        Ok(_) => None,
    };
    let asked = purge;
    let purge = purge && unsure.is_none();
    if let (true, Some(why), false, true) =
        (asked, &unsure, facts.in_apps, facts.packages.is_empty())
    {
        return Err(coded(
            ErrorCode::E2013,
            format!("nothing is installed as {id}, and its data was not deleted: {why}. To look at it: panpak data {id}. To delete it all the same: panpak data clear --unknown-owner {id}"),
        ));
    }
    if let (true, Some(why)) = (asked, &unsure) {
        println!("The data of {id} stays: it is not certain that it is of this app ({why}). To see it: panpak data {id}");
        confirm(
            "Remove the app and leave the data?",
            false,
            yes,
            ErrorCode::E1003,
            "removal",
        )?;
    }
    if purge {
        println!("This deletes the settings, data and cache of {id}:");
        let documents = documents_in(&dirs.root);
        // The weight of what goes, not of what stays.
        let stays = documents.map_or(0, |d| d.1);
        let data = facts.data_bytes.map(|b| b.saturating_sub(stays));
        for (p, b, known) in [
            (&dirs.root, data, documents.is_some()),
            (&dirs.cache, facts.cache_bytes, true),
        ] {
            match b {
                Some(b) if known => println!("  {} ({})", p.display(), human(b)),
                // What stays was not counted: a number would be of that too.
                Some(_) => println!("  {}", p.display()),
                None => {}
            }
        }
        if facts.data_bytes.is_none() && facts.cache_bytes.is_none() {
            println!("  (there are none)");
        }
        match documents.map(|d| d.0) {
            Some(0) => {}
            Some(1) => println!("{}", tr(m::DOCUMENTS_STAY_ONE)),
            Some(n) => println!(
                "{}",
                i18n::fill(&tr(m::DOCUMENTS_STAY), &[("n", n.to_string())])
            ),
            None => println!("{}", tr(m::DOCUMENTS_STAY_MANY)),
        }
        confirm(
            "Delete them together with the app?",
            false,
            yes,
            ErrorCode::E1003,
            "deletion",
        )?;
    }

    let mut removed: Vec<String> = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    let mut problems: Vec<String> = Vec::new();

    // 0. The files the app was given through the file dialog: the first step, before anything is deleted, so that a failure stops the removal with
    // nothing changed and the command can be run again. The user's own files are never touched.
    match revoke_documents(&space, purge) {
        Ok(DocOutcome::Revoked(n)) if n > 0 => removed.push(format!(
            "{n} file grants of the document portal (your files are untouched)"
        )),
        Ok(DocOutcome::Revoked(_)) => {}
        Ok(DocOutcome::NoPortal(why)) => kept.push(format!(
            "file grants of the document portal: not checked ({why})"
        )),
        Err(e) => {
            let why = e
                .chain()
                .last()
                .map_or_else(|| e.to_string(), ToString::to_string);
            return Err(panpak_core::told(
                ErrorCode::E2002,
                i18n::fill(
                    &tr(m::CANNOT_TAKE_BACK),
                    &[("name", app_name(&ctx, id)), ("why", why)],
                ),
            ));
        }
    }

    // And what the desktop remembers that the person allowed it (notifications, camera, screen), also when the data stay. A desktop that cannot forget does not keep a person from removing an app: it is said. The next
    // owner of the name does not get them in any case (`owners::free_name`).
    if known.is_err() {
        kept.push("the files that it was given, and what your desktop remembers that it may do, if there is any: it is not certain that it is of this app".to_string());
    } else {
        match panpak_core::permstore::take_back(&space.desktop_id()) {
            Ok(true) => removed.push("what your desktop remembered that it may do".to_string()),
            Ok(false) => {}
            Err(e) => kept.push(format!(
                "what your desktop remembers that it may do: not all of it could be taken back ({e:#})"
            )),
        }
    }

    // The key of the app and the warnings of its author, which go with the store folder: beside the data first. Trouble does not keep a person from removing an app.
    if facts.in_apps {
        let appdir = store_path.join("apps").join(id);
        // The data are of the key that the app has at the end of a change that was stopped half way, not of the one that was replaced.
        let finished = crate::say_finished_key_change(id, &appdir);
        let noted = panpak_core::owners::before_removal(&store_path, id, &appdir);
        if let Err(e) = finished.and(noted) {
            if appdir.join("current").symlink_metadata().is_ok() {
                // The error of a damaged key record says how to remove the app, which is what is being done.
                let (why, then) = match panpak_core::code_of(&e, ErrorCode::E2000) {
                    ErrorCode::E1004 => (
                        "the record of its author's key, or of the installed version, is damaged"
                            .to_string(),
                        "installing the app again may ask",
                    ),
                    ErrorCode::E0002 => (
                        "a file about it was written by a newer Panpak".to_string(),
                        "update Panpak before you install the app again",
                    ),
                    _ => (format!("{e:#}"), "installing the app again may ask"),
                };
                kept.push(format!(
                    "Panpak could not write down everything about whose this data is ({why}): {then}"
                ));
            }
        }
    }

    // 1. What the desktop knows of the app.
    remove_integration(id, &mut removed, &mut kept)?;

    // 2. The folder of the app in the store, moved aside by one rename; the journal says what is left to do.
    let (mut pending, mut unfinished) = (None, false);
    let app_part = facts.in_apps || !facts.packages.is_empty();
    if let (Some(store), true) = (&ctx.store, app_part) {
        let removing = store.root.create_dir(OsStr::new("removing")).map_err(|e| {
            // A full disk is known by its own error.
            if e.kind() == std::io::ErrorKind::StorageFull {
                return anyhow::Error::new(e).context("cannot make removing/");
            }
            coded(ErrorCode::E2003, format!("cannot make removing/: {e}"))
        })?;
        let name = unique_entry(&removing, id)?;
        let entry = removing.create_dir(&name)?;
        entry.try_lock().ok();
        let journal = Journal {
            app_id: id.to_string(),
            packages: facts.packages.clone(),
            roots: facts.roots.clone(),
            data: purge.then(|| space.clone()),
            owner: owner_of(&store_path, &space).filter(|_| purge),
        };
        {
            let mut f = entry.create_file(OsStr::new("journal.new"))?;
            f.write_all(journal.render().as_bytes())?;
            f.sync_all()?;
        }
        test_kill("journal");
        if let Some(apps) = &ctx.apps {
            if apps.lstat(OsStr::new(id))?.is_some() {
                apps.rename_to(OsStr::new(id), &entry, OsStr::new("app"))
                    .map_err(|e| {
                        coded(
                            ErrorCode::E2003,
                            format!("cannot move the store folder of {id} aside: {e}"),
                        )
                    })?;
                removed.push(format!("store folder apps/{id}"));
            }
        }
        entry.rename_to(OsStr::new("journal.new"), &entry, OsStr::new(JOURNAL_FILE))?;
        // From here an interruption is finished by the next panpak command.
        test_kill("moved");
        let mut done = Vec::new();
        match finish_journal(&ctx, &journal, &mut done) {
            Ok(()) => removed.extend(done),
            Err(e) => {
                problems.push(format!("{e:#}"));
                unfinished = true;
            }
        }
        // It stays until the data are gone too.
        pending = Some((removing, entry, name, journal));
    }
    test_kill("app");

    // 3. Settings, data and cache: kept, or deleted on request.
    let stale_roots = panpak_core::stalelocks::roots_of(&dirs);
    let marker = panpak_core::stalelocks::in_use_marker(&dirs);
    let marker_name = marker.file_name().map(|n| n.to_os_string());
    let mut data_kept: Vec<String> = Vec::new();
    if !purge {
        for (label, path, bytes) in [
            ("data", &dirs.root, facts.data_bytes),
            ("cache", &dirs.cache, facts.cache_bytes),
        ] {
            if let Some(b) = bytes {
                data_kept.push(format!("{label}: {} ({})", path.display(), human(b)));
            }
        }
    }
    let mut documents = 0;
    if purge {
        match delete_data(&ctx, &store_path, &space, &mut removed) {
            Ok(left) => {
                documents = left.documents;
                freed = freed.saturating_sub(left.documents_bytes);
                problems.extend(left.problems);
            }
            Err(e) => problems.push(format!("{e:#}")),
        }
    }
    if let Some((removing, entry, name, mut journal)) = pending {
        test_kill("finished");
        if unfinished {
            // The next command does the rest of the app. The data were done now: what is there later is something else.
            (journal.data, journal.owner) = (None, None);
            if let Err(e) = write_journal(&entry, &journal) {
                problems.push(format!("{e:#}"));
            }
        } else {
            match removing.remove_all(&name) {
                Ok(r) if r.failed == 0 => {}
                Ok(r) => problems.extend(r.failures),
                Err(e) => problems.push(e.to_string()),
            }
        }
    }
    if let Some(m) = marker_name {
        if let Some(ud) = &ctx.userdata {
            if matches!(ud.lstat(&m), Ok(Some(_))) {
                // The last run did not end normally: its stale lock files are cleaned now, because the mark that
                // told the next start to search for them goes away with the app.
                if !purge {
                    let roots: Vec<&std::path::Path> =
                        stale_roots.iter().map(PathBuf::as_path).collect();
                    for g in panpak_core::stalelocks::remove(&roots) {
                        removed.push(format!("stale lock file {}", g.display()));
                    }
                }
                if let Err(e) = ud.unlink(&m) {
                    problems.push(format!("{}: {e}", marker.display()));
                } else {
                    removed.push("the \"in use\" mark".to_string());
                }
            }
        }
    }

    if purge && problems.is_empty() && panpak_core::owners::any_kept_holds(&store_path, id) {
        kept.push(tr(m::REMOVE_WARNING_KEPT).into_owned());
    }

    // 4. The folder of the app in the runtime folder (no copy is alive: we hold the lock).
    match rt_panpak.remove_all(OsStr::new(&rt_name)) {
        Ok(r) if r.failed == 0 => {}
        Ok(r) => problems.extend(r.failures),
        Err(e) => problems.push(e.to_string()),
    }
    // 5. Its shared /tmp and /dev/shm in the system's /dev/shm, which a copy that was killed did not empty: only below a top folder that
    // is ours and private, as the stub makes it.
    problems.extend(remove_in_system_shm(&space));
    // And the folder for large temporary files of the view (`AppDirs::view_tmp`, PANPAK-FORMAT.md §9.6 step 5), with what was moved aside for
    // it (`.left-<pid>-<id>`, §9.4): only temporary files, so they go with the app.
    if let Some(tmp) = ctx
        .cache
        .as_ref()
        .and_then(|c| c.open_dir_opt(OsStr::new(".tmp")).ok().flatten())
    {
        let left = tmp
            .list()
            .map(|l| {
                l.into_iter()
                    .filter(|e| panpak_core::safefs::is_left_of(e, OsStr::new(space.name())))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for name in std::iter::once(OsString::from(space.name())).chain(left) {
            if let Ok(Some(_)) = tmp.lstat(&name) {
                let shown = dirs.view_tmp.with_file_name(&name);
                match tmp.remove_all(&name) {
                    Ok(r) if r.failed == 0 => {}
                    Ok(r) => {
                        problems.push(format!("{}: {}", shown.display(), r.failures.join("; ")))
                    }
                    Err(e) => problems.push(format!("{}: {e}", shown.display())),
                }
            }
        }
    }

    let ver = facts
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|v| format!(" {}", clean(v)))
        .unwrap_or_default();
    println!("removed {id}{ver}: freed {}", human(freed));
    if removed.is_empty() {
        println!("  (nothing was left of the app itself)");
    }
    for r in &removed {
        println!("  {r}");
    }
    for k in &kept {
        println!("kept: {k}");
    }
    if documents > 0 {
        println!("kept: {}", documents_said(documents));
        println!("  {}", dirs.root.display());
    }
    if several {
        println!("kept: all the data of {id} (`panpak data {id}` lists it)");
    }
    if !data_kept.is_empty() {
        // With more than one space the id alone does not say which data they are.
        if panpak_core::owners::spaces(&store_path, id).is_ok_and(|all| all.len() < 2) {
            println!("kept (use `panpak data clear {id}` to delete):");
        } else {
            println!(
                "kept (use `panpak data clear --space {} {id}` to delete):",
                space.name()
            );
        }
        for d in &data_kept {
            println!("  {d}");
        }
    }
    println!("the runtime and the shared blobs stay.");
    ensure_code!(
        problems.is_empty(),
        ErrorCode::E2003,
        "the removal of {id} is not complete: {}",
        problems.join("; ")
    );
    Ok(Done {
        deleted: purge,
        documents,
    })
}

/// A dialog or notification tool of the system (`hostprog`, THREAT-MODEL.md §2.7): never `PATH`. A build for the tests may be given a
/// folder of fake tools instead, and then a tool that is not there is not used at all.
pub(crate) fn find_tool(name: &str) -> Option<PathBuf> {
    panpak_core::hostprog::find_only_fake_when_set(name)
}

/// Text for a dialog that reads markup: the characters that start markup are written as entities.
pub(crate) fn markup_safe(s: &str) -> String {
    clean(s)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A string in the text form of GVariant (what `gdbus call` reads): single quotes, with `\` and `'` escaped.
fn gvariant_str(s: &str) -> String {
    gvariant_lines(&[s])
}

fn gvariant_lines(lines: &[&str]) -> String {
    let line = |s: &&str| clean(s).replace('\\', "\\\\").replace('\'', "\\'");
    let lines: Vec<String> = lines.iter().map(line).collect();
    format!("'{}'", lines.join("\\n"))
}

/// Show a desktop notification with `notify-send` or `gdbus`, if there is one. Returns whether one was sent.
pub(crate) fn notify(summary: &str, body: &str) -> bool {
    notify_lines(summary, &[body])
}

/// The same with a body of more lines: only these are line breaks, never one that is in a name.
pub(crate) fn notify_lines(summary: &str, body: &[&str]) -> bool {
    use std::process::{Command, Stdio};
    let quiet = |c: &mut Command| {
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if let Some(t) = find_tool("notify-send") {
        return quiet(Command::new(t).args([
            "--app-name=Panpak",
            "--",
            &clean(summary),
            &body.iter().map(|l| clean(l)).collect::<Vec<_>>().join("\n"),
        ]));
    }
    if let Some(t) = find_tool("gdbus") {
        return quiet(Command::new(t).args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            "org.freedesktop.Notifications.Notify",
            "Panpak",
            "uint32 0",
            "",
            &gvariant_str(summary),
            &gvariant_lines(body),
            "[]",
            "{}",
            "int32 10000",
        ]));
    }
    false
}

/// `panpak remove --ask <app-id>`: the menu action "Uninstall". Asks in a dialog (zenity or kdialog), removes the app
/// (not its data) when the answer is yes, and tells the result in a notification. With no dialog tool it removes nothing
/// and only explains, by notification, the command to run in a terminal.
/// What happened to the grants of the document portal.
enum DocOutcome {
    Revoked(usize),
    /// There is no session bus or no document portal here, so there is nothing that can be revoked (and nothing is said to exist).
    NoPortal(String),
}

/// Take away every permission the app holds in the document portal (with `purge`, delete the documents nobody else holds).
fn revoke_documents(space: &Space, purge: bool) -> Result<DocOutcome> {
    let app = space.desktop_id();
    let Ok(mut conn) = panpak_core::dbus::Connection::session(std::time::Duration::from_secs(10))
    else {
        return Ok(DocOutcome::NoPortal("no session bus".into()));
    };
    match panpak_core::docshare::revoke_app(&mut conn, &app, purge) {
        Ok(n) => Ok(DocOutcome::Revoked(n)),
        Err(e) => {
            let missing = e.chain().any(|c| {
                c.downcast_ref::<panpak_core::dbus::DbusError>()
                    .is_some_and(|d| {
                        d.name.ends_with("ServiceUnknown") || d.name.ends_with("NameHasNoOwner")
                    })
            });
            if missing {
                Ok(DocOutcome::NoPortal("no document portal".into()))
            } else {
                Err(e)
            }
        }
    }
}

pub fn cmd_remove_ask(id: &str) -> Result<()> {
    panpak_core::validate_app_id(id)?;
    leave_app_scope(id);
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "panpak".into());
    let ctx = Ctx::open()?;
    let facts = ctx.facts(id);
    let name = facts.name.clone().unwrap_or_else(|| id.to_string());
    // What stays: the settings and data, and the cache; a person is told the size, the places are in the output of `panpak remove`.
    let kept_bytes = facts.data_bytes.unwrap_or(0) + facts.cache_bytes.unwrap_or(0);
    let has_kept = facts.data_bytes.is_some() || facts.cache_bytes.is_some();
    let how = format!("{exe} remove {id}");
    let tell_terminal = || {
        let body = i18n::fill(
            &tr(m::NO_DIALOG_TOOL),
            &[("name", name.clone()), ("command", how.clone())],
        );
        if !notify(&tr(m::NOTHING_REMOVED_TITLE), &body) {
            eprintln!("panpak: {body}");
        }
    };
    ensure_code!(
        facts.in_apps || !facts.packages.is_empty(),
        ErrorCode::E2004,
        "{id} is not installed"
    );
    let kept_text = if has_kept {
        i18n::fill(&tr(m::REMOVE_KEPT), &[("size", human(kept_bytes))])
    } else {
        tr(m::REMOVE_NO_DATA).into_owned()
    };
    let text = format!(
        "{}\n\n{}\n\n{}",
        i18n::fill(&tr(m::REMOVE_ASK), &[("name", name.clone())]),
        tr(m::REMOVE_WHAT),
        kept_text
    );
    let remove = i18n::fill(&tr(m::REMOVE_OK_LABEL), &[("name", name.clone())]);
    match crate::dialog::ask(id, &remove, &text, &remove, &tr(m::REMOVE_CANCEL_LABEL)) {
        crate::dialog::Answer::NoTool => {
            tell_terminal();
            return Err(coded(ErrorCode::E5004, format!("no dialog tool to ask for a confirmation: nothing was removed; run `{how}` in a terminal")));
        }
        crate::dialog::Answer::No => {
            // No: nothing is removed, and nothing more to say.
            println!("cancelled: nothing was removed");
            return Ok(());
        }
        crate::dialog::Answer::Unanswered => {
            // No answer is no: the question is not kept, and nothing is removed.
            println!("no answer: nothing was removed");
            return Ok(());
        }
        crate::dialog::Answer::Yes => {}
    }
    match cmd_remove(id, false, true) {
        Ok(()) => {
            let body = i18n::fill(
                &tr(if has_kept {
                    m::REMOVED_KEPT
                } else {
                    m::REMOVED
                }),
                &[("name", name.clone())],
            );
            notify(&tr(m::REMOVED_TITLE), &body);
            Ok(())
        }
        Err(e) => {
            notify(&tr(m::NOT_REMOVED_TITLE), &format!("{e:#}"));
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_is_to_one_signed_version_and_one_set_of_data() {
        let of = |signed, space: &str| Agreed {
            signed,
            space: Space::parse(space),
        };
        let then = of(Some([1; 32]), "org.example.app");
        assert_eq!(then, of(Some([1; 32]), "org.example.app"));
        assert_ne!(then, of(Some([2; 32]), "org.example.app"));
        assert_ne!(then, of(Some([1; 32]), "org.example.app@00000000000000aa"));
        assert_ne!(then, of(None, "org.example.app"));
        assert_ne!(then, of(Some([1; 32]), ""));
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_str("a\"b\\c\n\u{1}"), "\"a\\\"b\\\\c\\n\\u0001\"");
        assert_eq!(json_str("é"), "\"é\"");
    }

    #[test]
    fn dialog_and_notification_text_is_made_safe() {
        assert_eq!(
            markup_safe("A <b>&x</b>\u{1b}"),
            "A &lt;b&gt;&amp;x&lt;/b&gt;?"
        );
        assert_eq!(gvariant_str("it's \\ ok"), "'it\\'s \\\\ ok'");
        assert_eq!(gvariant_lines(&["a\nb", "c"]), "'a?b\\nc'");
    }

    #[test]
    fn remove_goes_into_a_scope_of_its_own_unless_it_is_in_one() {
        let cg = |leaf: &str| {
            format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{leaf}\n")
        };
        // The units seen on real desktops: the menu action on GNOME (a scope) and on KDE (a service), a copy of the app that Panpak started, a terminal, a session.
        for leaf in [
            "app-gnome-panpak.org.gnome.TextEditor-8341.scope",
            "app-panpak.org.gnome.TextEditor-ba7f942d.scope",
            "app-panpak.org.gnome.TextEditor@6cb9759d62334922820cd3ecfc7e2840.service",
            "app-gnome-panpak.org.x.my\\x2dapp-12.scope",
            "app-org.kde.konsole-6136.scope",
            "app-org.gnome.Ptyxis-spawn-1.scope",
            "session-39.scope",
            "dbus-:1.2-org.example@0.service",
        ] {
            assert!(needs_own_scope(&cg(leaf)), "{leaf}");
        }
        // Already in one of ours.
        assert!(!needs_own_scope(&cg(
            "panpak-remove-org.gnome.TextEditor-77.scope"
        )));
        // No control group of version 2: nothing to decide.
        assert!(!needs_own_scope("1:name=systemd:/x\n") && !needs_own_scope(""));
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1023), "1023 B");
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(human(5 * 1024 * 1024), "5.0 MiB");
    }

    #[test]
    fn control_characters_do_not_reach_the_terminal() {
        assert_eq!(clean("a\u{1b}[31mb"), "a?[31mb");
    }
}
