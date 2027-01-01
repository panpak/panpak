// SPDX-License-Identifier: MIT OR Apache-2.0
//! `panpak gc`: what no record reaches is taken out of the store. PANPAK-FORMAT.md section 6.8.
//!
//! Liveness comes from the records, never from counts: the records that `current`, `previous`, `pending` or `last_good` of an app name are alive; their roots keep the
//! trees and the farms (a farm lives while any record with its root lives); a blob that no tree links is dead. The order is the order of the dependencies, so
//! that a stop in the middle leaves things that the next run finishes and never a link that names nothing: records, trees, farms, blobs, then what is only a cache.
//! No clock decides anything about work in progress: every command that makes or changes what an app is made of holds the store lock shared for as long as it
//! works, and a collection takes it exclusive without waiting, so it never sees work that is half done (when it cannot, it is left for the next time).
//! A record that this panpak cannot open (made with a newer one, damaged, a read that failed) is not a record that nothing uses: when it is kept, what has the root of its name
//! is kept too, and when its name does not say the root nothing is collected at all. The same for a link of an app that this panpak does not know: a newer one may keep a version by it.
//! Time is used only for what costs space and nothing else: the ABI cache (30 days) and the folders of abandoned downloads (7 days).
use super::*;
use crate::unfinished::is_folder;
use panpak_core::record::{self, Look};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime};

/// A download folder that was not used for this long is abandoned.
const STAGING_DAYS: u64 = 7;
/// An entry of the ABI cache that was not rewritten for this long is rebuilt at the next start (it is only a cache).
const CACHE_DAYS: u64 = 30;

#[derive(Default, Debug)]
pub struct Report {
    /// (what, name) of each thing taken out (or that would be).
    pub items: Vec<(&'static str, String)>,
    pub bytes: u64,
    /// A command was working on the store: nothing was done.
    pub deferred: bool,
    /// What was kept because it could not be read: (what, why). An app, a record or "everything".
    pub kept_whole: Vec<(String, String)>,
}

impl Report {
    fn add(&mut self, what: &'static str, name: impl Into<String>, bytes: u64) {
        self.items.push((what, name.into()));
        self.bytes += bytes;
    }
    pub fn count(&self, what: &str) -> usize {
        self.items.iter().filter(|(w, _)| *w == what).count()
    }
}

pub struct Options {
    pub dry_run: bool,
}

fn age(m: &fs::Metadata) -> Duration {
    m.modified()
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .unwrap_or_default()
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The root and the kind of a name in `trees/`: `<root>`, `<root>.readonly`, `.lock`, `.langs`, `.partial`, `.damaged<pid>`. Anything else is not ours.
pub fn tree_entry(name: &str) -> Option<(&str, &str)> {
    if name.len() < 64 || !is_hex(&name[..64], 64) {
        return None;
    }
    let (root, rest) = name.split_at(64);
    let ok = matches!(rest, "" | ".readonly" | ".lock" | ".langs" | ".partial")
        || rest
            .strip_prefix(".damaged")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
    ok.then_some((root, rest))
}

/// `<hash>-<raw size>`: a blob of `blobs/`.
pub fn is_blob_name(name: &str) -> bool {
    name.len() > 65
        && is_hex(&name[..64], 64)
        && name.as_bytes()[64] == b'-'
        && name[65..].bytes().all(|b| b.is_ascii_digit())
}

/// The roots of the trees that a program of this person uses now: its files in memory (the program and its libraries), its command line (a script) and its
/// working folder. Of a program that does not let itself be read (an agent of keys, for example) only the command line is known.
pub fn in_use(trees: &Path) -> HashSet<String> {
    use std::io::Read;
    let real = fs::canonicalize(trees).unwrap_or_else(|_| trees.to_path_buf());
    // A command line has the path as it was written, also through a link.
    let prefixes = [
        format!("{}/", real.display()),
        format!("{}/", trees.display()),
    ];
    let mut out = HashSet::new();
    let mut look = |text: &str| {
        for prefix in &prefixes {
            for (i, _) in text.match_indices(prefix) {
                if let Some(root) = text.get(i + prefix.len()..i + prefix.len() + 64) {
                    if is_hex(root, 64) {
                        out.insert(root.to_string());
                    }
                }
            }
        }
    };
    let bounded = |p: PathBuf| {
        let mut b = Vec::new();
        let read = File::open(p).and_then(|f| f.take(16 << 20).read_to_end(&mut b));
        read.map(|_| String::from_utf8_lossy(&b).into_owned())
    };
    for p in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let dir = p.path();
        // SAFETY: getuid has no failure and no argument.
        let mine = p
            .metadata()
            .is_ok_and(|m| m.uid() == unsafe { libc::getuid() });
        if !mine
            || !p
                .file_name()
                .as_encoded_bytes()
                .iter()
                .all(u8::is_ascii_digit)
        {
            continue;
        }
        // A script is only in the command line: what runs is its interpreter.
        for f in ["maps", "cmdline"] {
            look(&bounded(dir.join(f)).unwrap_or_default());
        }
        if let Ok(cwd) = fs::read_link(dir.join("cwd")) {
            look(&format!("{}/", cwd.display()));
        }
    }
    out
}

/// Is the free space of the store low: under 2 GiB or under 5 percent?
fn low_on_space(store: &Path) -> bool {
    use std::ffi::CString;
    // Only in a test build: a store that is short of space, without filling a disk.
    #[cfg(debug_assertions)]
    if std::env::var_os("PANPAK_TEST_LOW_SPACE").is_some() {
        return true;
    }
    let Ok(c) = CString::new(store.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    // SAFETY: statvfs(2) fills the struct that is passed, and nothing else.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut st) != 0 {
            return false;
        }
        let (free, total) = (
            st.f_bavail as u64 * st.f_frsize as u64,
            st.f_blocks as u64 * st.f_frsize as u64,
        );
        free < (2u64 << 30) || free < total / 20
    }
}

fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe {
        libc::kill(pid, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

fn dir_size(p: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            if m.is_dir() {
                stack.push(e.path());
            } else if m.nlink() == 1 {
                total += m.len();
            }
        }
    }
    total
}

struct Rec {
    path: PathBuf,
    /// Whose record it is; `None` when neither the record nor its name says it.
    id: Option<String>,
    /// The roots of the files that it keeps: its own, or the ones that it may have when it cannot be opened. `None` when they are not known.
    roots: Option<Vec<String>>,
    /// Why this panpak cannot open it.
    unread: Option<String>,
    /// Kept also when no link names it: nobody knows here who uses it (made with a newer panpak), or what it is (a read that failed).
    stays: bool,
    bytes: u64,
}

/// The names in a folder of the store; none when there is no such folder. An error when it cannot be read whole.
fn names_in(dir: &Path) -> Result<Vec<std::ffi::OsString>> {
    let list = || -> std::io::Result<Vec<_>> {
        fs::read_dir(dir)?
            .map(|e| e.map(|e| e.file_name()))
            .collect()
    };
    match list() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        r => r.with_context(|| format!("list {}", dir.display())),
    }
}

/// The links of an app that this panpak reads: the ones to its versions, and the one to its icon.
const KNOWN_LINKS: [&str; 5] = [
    "current",
    "previous",
    panpak_core::pending::LINK,
    panpak_core::starts::LAST_GOOD,
    "icon.png",
];

/// The links in the folder of an app that lead to a record and that this panpak does not know, with the record: a newer panpak keeps a version by them. A link that goes through
/// another link is followed. An error when the folder is not there (only its name was listed: a link to a disk that is not mounted) or cannot be listed whole, or when a link
/// cannot be followed. What a stop left of a link that this panpak was replacing (`<name>.tmp<pid>`) is not one.
fn other_links(appdir: &Path, packages: &Path) -> Result<Vec<(std::ffi::OsString, PathBuf)>> {
    let mut out = Vec::new();
    fs::read_dir(appdir).map_err(|e| anyhow::anyhow!("its folder cannot be read: {e}"))?;
    for name in names_in(appdir)? {
        let known = name.to_str().is_some_and(|n| {
            let base = match n.rsplit_once(".tmp") {
                Some((b, pid)) if !pid.is_empty() && pid.bytes().all(|c| c.is_ascii_digit()) => b,
                _ => n,
            };
            KNOWN_LINKS.contains(&base)
        });
        if known {
            continue;
        }
        let shown = name.to_string_lossy().into_owned();
        let lost = |why: String| {
            anyhow::anyhow!(
                "this Panpak does not know the link {shown} and cannot follow it: {why}"
            )
        };
        let mut at = appdir.join(&name);
        // The kernel follows 40 links; a store has no reason for more than a few.
        for step in 0..=8 {
            match fs::symlink_metadata(&at) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(lost(e.to_string())),
                Ok(m) if !m.file_type().is_symlink() => break,
                Ok(_) if step == 8 => return Err(lost("too many links".into())),
                Ok(_) => {}
            }
            let to = fs::read_link(&at).map_err(|e| lost(e.to_string()))?;
            if to.is_absolute() {
                return Err(lost("it is absolute".into()));
            }
            at = panpak_core::durable::resolve_link(&at).map_err(|e| lost(e.to_string()))?;
        }
        if at.parent() == Some(packages) {
            out.push((name, at));
        } else if at.starts_with(packages) {
            return Err(lost("it does not name a record".into()));
        }
    }
    Ok(out)
}

/// The report of a collection that took nothing, and why.
fn nothing_collected(mut rep: Report, why: String) -> Report {
    rep.kept_whole.push(("everything".into(), why));
    rep
}

/// Why this panpak does not open a record, after "its record".
fn why_unread(l: &Look) -> String {
    match l {
        Look::Readable(_) => "is readable".into(),
        Look::Missing => "is missing".into(),
        Look::Newer(_) => "was made with a newer Panpak: update Panpak".into(),
        Look::Damaged(e) => format!("is damaged ({})", panpak_core::err_text(e)),
        Look::NotRead(e) => format!("could not be read now ({})", panpak_core::err_text(e)),
    }
}

/// Run the collection. `held` are the ids whose app lock the caller already holds (an apply, a removal). Locks of the other apps are taken without waiting
/// for long; an app that is busy, or that has a copy running, keeps everything it has.
pub fn run(store: &Path, opts: &Options, held: &[&str]) -> Result<Report> {
    if !opts.dry_run {
        remove::recover();
    }
    let mut rep = Report::default();
    // Exclusive, without waiting: a command at work holds it shared.
    let Some(_store_lock) = panpak_core::applock::store_exclusive_try(store)? else {
        rep.deferred = true;
        return Ok(rep);
    };
    let apps_dir = store.join("apps");
    let packages = store.join("packages");
    // A folder that cannot be listed whole is not an empty one: without the names nothing can be told dead.
    let (app_names, package_names) = match (names_in(&apps_dir), names_in(&packages)) {
        (Ok(a), Ok(p)) => (a, p),
        (Err(e), _) | (_, Err(e)) => return Ok(nothing_collected(rep, panpak_core::err_text(&e))),
    };
    if !package_names.is_empty() && matches!(apps_dir.try_exists(), Ok(false)) {
        let why = "the folder apps is missing, and there are records of apps";
        return Ok(nothing_collected(rep, why.into()));
    }
    let mut ids: Vec<String> = app_names
        .iter()
        .filter_map(|n| n.to_str())
        .filter(|n| panpak_core::validate_app_id(n).is_ok())
        .map(String::from)
        .collect();
    // A folder of `apps/` that is not the folder of an app (its name is not an app id) holds links that nobody reads: the records it names cannot be told from the
    // ones nothing names, so every record is kept.
    let strange: Vec<String> = app_names
        .iter()
        .map(|n| {
            n.to_str()
                .unwrap_or("(a name that is not text)")
                .to_string()
        })
        .filter(|n| panpak_core::validate_app_id(n).is_err())
        .collect();
    // The locks: each app, so that its links are read as one. An app that cannot be locked, or has a copy running, is kept whole.
    let mut locks = Vec::new();
    let mut busy: HashSet<String> = HashSet::new();
    for id in &ids {
        // An app whose lock the caller holds (it is applying a version of it, so no copy runs either) needs neither.
        if held.contains(&id.as_str()) {
            continue;
        }
        match panpak_core::applock::lock_for(store, id, Duration::from_millis(500)) {
            Ok(l) => locks.push(l),
            Err(_) => {
                busy.insert(id.clone());
                continue;
            }
        }
        match remove::lock_no_copies(id, "the collection") {
            Ok(l) => drop(l),
            Err(_) => {
                busy.insert(id.clone());
            }
        }
    }
    // Behind a link in the place of the folder of an app nothing is of the store: it is read, so that the records it names stay, and never changed.
    for id in ids.iter().filter(|id| !is_folder(&apps_dir.join(id))) {
        busy.insert(id.clone());
        rep.kept_whole
            .push((id.clone(), "its folder is not a folder of the store".into()));
    }
    // A first install that did not end: no app, and nothing of it is kept.
    ids.retain(|id| {
        let appdir = apps_dir.join(id);
        if opts.dry_run || busy.contains(id) {
            return true;
        }
        if !crate::unfinished::is(&appdir) {
            let _ = crate::unfinished::forget_old_mark(&appdir);
            return true;
        }
        match crate::unfinished::take_away(store, &appdir) {
            Ok(()) => false,
            Err(e) => {
                busy.insert(id.clone());
                rep.kept_whole.push((id.clone(), panpak_core::err_text(&e)));
                true
            }
        }
    });
    // The records.
    let mut recs: Vec<Rec> = Vec::new();
    let mut tmps: Vec<(PathBuf, u64)> = Vec::new();
    for file_name in package_names {
        let name = file_name.to_string_lossy().into_owned();
        let path = packages.join(&file_name);
        let m = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Ok(nothing_collected(
                    rep,
                    format!("read {}: {e}", path.display()),
                ))
            }
        };
        if !m.file_type().is_file() {
            continue;
        }
        if name.contains(".rec.tmp") {
            let pid = name
                .rsplit(".tmp")
                .next()
                .and_then(|p| p.parse::<i32>().ok());
            if !pid.is_some_and(pid_alive) {
                tmps.push((path, m.len()));
            }
            continue;
        }
        // A `.panpak` here is a package that a store from before step 8a kept: kept only while a link names it, like a record.
        if !name.ends_with(".rec") && !name.ends_with(".panpak") {
            continue;
        }
        let found = record::look(&path);
        let stays = name.ends_with(".rec") && matches!(found, Look::Newer(_) | Look::NotRead(_));
        let (id, roots, unread) = match found {
            Look::Readable(o) => (
                Some(o.manifest.app.id.clone()),
                Some(vec![panpak_core::hex(&o.footer.root)]),
                None,
            ),
            // Not readable by this panpak: its name says whose it is and which files it has.
            not => (
                record::name_parts(&name).map(|(id, _)| id.to_string()),
                record::possible_roots(&path),
                Some(why_unread(&not)),
            ),
        };
        recs.push(Rec {
            path,
            id,
            roots,
            unread,
            stays,
            bytes: m.len(),
        });
    }
    let by_path: HashMap<PathBuf, usize> = recs
        .iter()
        .enumerate()
        .map(|(i, r)| (r.path.clone(), i))
        .collect();
    let mut keep = vec![false; recs.len()];
    let mut linked_roots: HashSet<String> = HashSet::new();
    // The links `previous` and `last_good` that are not kept (dropped by the rules below, or naming a record that is gone): taken out before the records, so that
    // no link is left that names nothing (PANPAK-FORMAT.md section 6.8).
    let mut unlink: Vec<(String, PathBuf)> = Vec::new();
    let pressure = low_on_space(store);
    for id in &ids {
        let appdir = apps_dir.join(id);
        let current_rec = panpak_core::durable::resolve_link(&appdir.join("current")).ok();
        let good_rec = panpak_core::starts::last_good(&appdir);
        let floor = panpak_core::release::seen_floor(&appdir);
        // Kept versions (PANPAK-FORMAT.md section 6.10): the installed version, the staged one, and the last version that worked. The previous one stays until
        // the installed version has worked (it is then the one to go back to), and always when the person asked (`panpak keep-previous`). With little free space
        // the version that worked goes first; the last good version is not kept when it is below the floor of its author, since a rollback does not go there.
        let proven_now = good_rec.is_some() && good_rec == current_rec;
        let below_floor = |link: &Path| {
            panpak_core::durable::resolve_link(link)
                .ok()
                .and_then(|t| panpak_core::record::open_verified(&t).ok())
                .and_then(|o| o.manifest.release)
                .is_some_and(|r| r.revision < floor)
        };
        // The links that this panpak does not know keep what they name, as `current` does.
        let others = other_links(&appdir, &packages).unwrap_or_else(|e| {
            busy.insert(id.clone());
            rep.kept_whole.push((id.clone(), panpak_core::err_text(&e)));
            Vec::new()
        });
        let versions = KNOWN_LINKS.iter().filter(|l| **l != "icon.png");
        let versions = versions.map(|l| (std::ffi::OsString::from(l), None));
        for (name, followed) in versions.chain(others.into_iter().map(|(n, t)| (n, Some(t)))) {
            let path = appdir.join(&name);
            let link = &*name.to_string_lossy();
            let dropped = match link {
                "previous" => {
                    // A previous version below the floor of its author is not kept (PANPAK-FORMAT.md section 6.10); the file `withdrawn` says why it is gone, so that
                    // `panpak rollback` can tell the person that and not that a file is missing.
                    let withdrawn = below_floor(&path);
                    if !opts.dry_run && is_folder(&appdir) {
                        let mark = appdir.join(panpak_core::starts::WITHDRAWN);
                        if withdrawn {
                            let _ = panpak_core::durable::write_file(
                                &mark,
                                format!("floor={floor}\n").as_bytes(),
                                0o644,
                            );
                        } else if panpak_core::durable::resolve_link(&path)
                            .is_ok_and(|t| t.is_file())
                        {
                            // Only a previous version that is there (a later update made it) ends the note: with no previous version, the note still says why.
                            let _ = fs::remove_file(&mark);
                        }
                    }
                    withdrawn || (proven_now && !panpak_core::starts::keeps_previous(&appdir))
                }
                panpak_core::starts::LAST_GOOD => {
                    (pressure && good_rec != current_rec) || below_floor(&path)
                }
                _ => false,
            };
            if dropped {
                if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                    unlink.push((id.clone(), path));
                }
                continue;
            }
            // No such link is no link; one that is there and cannot be read (an absolute link of an earlier store, a file in its place, a read error) is not "no link":
            // what it might name is kept, with the rest of the app.
            let t = match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    busy.insert(id.clone());
                    rep.kept_whole
                        .push((id.clone(), format!("the link {link} cannot be read: {e}")));
                    continue;
                }
                Ok(_) => {
                    match followed.map_or_else(|| panpak_core::durable::resolve_link(&path), Ok) {
                        Ok(t) => t,
                        Err(e) => {
                            busy.insert(id.clone());
                            rep.kept_whole
                                .push((id.clone(), format!("the link {link} cannot be read: {e}")));
                            continue;
                        }
                    }
                }
            };
            // A previous or last good version whose record is gone (left by a collection of an earlier panpak) is nothing to go back to: its link goes.
            if matches!(link, "previous" | panpak_core::starts::LAST_GOOD)
                && fs::symlink_metadata(&t).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                unlink.push((id.clone(), path));
                continue;
            }
            let Some(name) = t.file_name() else { continue };
            if let Some(&i) = by_path.get(&packages.join(name)) {
                keep[i] = true;
            } else if let Some((_, root)) = name.to_str().and_then(record::name_parts) {
                // The record is gone (or is not a file): its files may be all that is left of the version.
                linked_roots.insert(root.to_string());
                rep.kept_whole.push((
                    id.clone(),
                    format!("the record that {link} names is missing"),
                ));
            } else {
                return Ok(nothing_collected(
                    rep,
                    format!("the link {link} of {id} names {}, which is not there and does not say which files it has", name.to_string_lossy()),
                ));
            }
        }
    }
    for (i, r) in recs.iter().enumerate() {
        // A record that says nowhere whose it is may be of an app that is kept whole.
        let of_busy = match &r.id {
            Some(id) => busy.contains(id),
            None => !busy.is_empty(),
        };
        if of_busy || !strange.is_empty() {
            keep[i] = true;
        }
    }
    // A record of a newer panpak, or one that the system did not give now, stays without a link too; not when a link that this panpak knows named it and is taken out by
    // the rules above: then it is known who used it, and that it is not needed.
    let let_go: HashSet<usize> = unlink
        .iter()
        .filter_map(|(_, p)| panpak_core::durable::resolve_link(p).ok())
        .filter_map(|t| t.file_name().map(|n| packages.join(n)))
        .filter_map(|r| by_path.get(&r).copied())
        .collect();
    let mut no_link = vec![false; recs.len()];
    for (i, r) in recs.iter().enumerate() {
        if r.stays && !keep[i] && !let_go.contains(&i) {
            keep[i] = true;
            no_link[i] = true;
        }
    }
    if !strange.is_empty() {
        rep.kept_whole.push((
            "every record".into(),
            format!("apps/{} is not the folder of an app", strange[0]),
        ));
    }
    for (i, r) in recs.iter().enumerate().filter(|(i, _)| keep[*i]) {
        let Some(why) = &r.unread else { continue };
        let name = r.path.file_name().unwrap_or_default().to_string_lossy();
        if r.roots.is_none() {
            return Ok(nothing_collected(
                rep,
                format!("the record {name} {why}, and its name does not say which files it has"),
            ));
        }
        rep.kept_whole.push(if no_link[i] {
            (name.to_string(), format!("no link names it, and it {why}"))
        } else {
            (
                r.id.clone().unwrap_or_else(|| name.to_string()),
                format!("its record {why}"),
            )
        });
    }
    // 0. the links that are not kept, of the apps that are not busy (an app that is busy, or a store with a strange folder in `apps/`, keeps everything). A link goes
    // only with what it names: a record that another link keeps (a last good version that is also the previous one) keeps its link too, since the question of
    // PANPAK-FORMAT.md section 6.10 reads it, and nothing would be freed. A link that cannot be taken out keeps its record, so that no link names nothing.
    let mut synced: HashSet<PathBuf> = HashSet::new();
    for (id, path) in &unlink {
        if busy.contains(id) || !strange.is_empty() {
            continue;
        }
        let named = panpak_core::durable::resolve_link(path)
            .ok()
            .and_then(|t| t.file_name().map(|n| packages.join(n)))
            .and_then(|r| by_path.get(&r).copied());
        if named.is_some_and(|i| keep[i]) {
            continue;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if opts.dry_run {
            rep.add("link", format!("{id}/{name}"), 0);
        } else if fs::remove_file(path).is_ok() {
            rep.add("link", format!("{id}/{name}"), 0);
            if let Some(dir) = path.parent() {
                synced.insert(dir.to_path_buf());
            }
        } else if let Some(i) = named {
            if recs[i].roots.is_none() {
                let why = format!("the link {id}/{name} could not be taken out, and its record does not say which files it has");
                return Ok(nothing_collected(rep, why));
            }
            keep[i] = true;
        }
    }
    for dir in &synced {
        let _ = panpak_core::durable::fsync_dir(dir);
    }
    panpak_core::failpoint!("gc.links_removed");
    let mut roots: HashSet<String> = recs
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .flat_map(|(r, _)| r.roots.iter().flatten().cloned())
        .chain(linked_roots)
        .collect();

    // 1. records
    for (r, k) in recs.iter().zip(&keep) {
        if !*k {
            rep.add(
                "record",
                r.path.file_name().unwrap_or_default().to_string_lossy(),
                r.bytes,
            );
            if !opts.dry_run {
                let _ = fs::remove_file(&r.path);
            }
        }
    }
    for (p, len) in &tmps {
        rep.add(
            "record",
            p.file_name().unwrap_or_default().to_string_lossy(),
            *len,
        );
        if !opts.dry_run {
            let _ = fs::remove_file(p);
        }
    }
    if !opts.dry_run {
        let _ = panpak_core::durable::fsync_dir(&packages);
    }
    panpak_core::failpoint!("gc.records_removed");

    // 2. trees
    let trees = store.join("trees");
    // A program that outlived its app (what the person left in the background of a terminal with full access) still uses the files of its version.
    if names_in(&trees).is_ok_and(|names| {
        names.iter().any(|n| {
            n.to_str()
                .and_then(tree_entry)
                .is_some_and(|(r, kind)| kind.is_empty() && !roots.contains(r))
        })
    }) {
        roots.extend(in_use(&trees));
    }
    if let Ok(rd) = fs::read_dir(&trees) {
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        for name in names {
            let Some((root, kind)) = tree_entry(&name) else {
                continue;
            };
            let path = trees.join(&name);
            let Ok(m) = fs::symlink_metadata(&path) else {
                continue;
            };
            let alive = roots.contains(root);
            // Leftovers of an interrupted make or repair go even when the tree is alive; the tree itself and its marks only when it is not.
            let leftover = kind == ".partial" || kind.starts_with(".damaged");
            if alive && !leftover {
                continue;
            }
            // The lock that whoever makes the tree holds: busy means somebody is at it.
            let lock_path = trees.join(format!("{root}.lock"));
            let guard = fs::OpenOptions::new().write(true).open(&lock_path).ok();
            if let Some(g) = &guard {
                // SAFETY: flock on a descriptor that `g` owns.
                if unsafe {
                    libc::flock(
                        std::os::unix::io::AsRawFd::as_raw_fd(g),
                        libc::LOCK_EX | libc::LOCK_NB,
                    )
                } != 0
                {
                    continue;
                }
            }
            let bytes = if m.is_dir() { dir_size(&path) } else { m.len() };
            // The marks of a tree (`.readonly`, `.lock`, `.langs`) go with it and are not counted again.
            if matches!(kind, "" | ".partial") || kind.starts_with(".damaged") {
                rep.add("tree", name.clone(), bytes);
            }
            if !opts.dry_run {
                if m.is_dir() {
                    let _ = remove_store_tree(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        if !opts.dry_run {
            let _ = panpak_core::durable::fsync_dir(&trees);
        }
    }
    panpak_core::failpoint!("gc.trees_removed");

    // 3. farms: a farm lives while any record with its root lives.
    let farms = store.join("farms");
    if let Ok(rd) = fs::read_dir(&farms) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(m) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            if !is_hex(&name, 64) || !m.is_dir() || roots.contains(&name) {
                continue;
            }
            rep.add("farm", name, 0);
            if !opts.dry_run {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    panpak_core::failpoint!("gc.farms_removed");

    // 3b. the records of the environment of a start script (`captured/<root>.toml`, PANPAK-FORMAT.md §7.5): they live with their root, as the farms.
    let captured = store.join("captured");
    if let Ok(rd) = fs::read_dir(&captured) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(root) = name.strip_suffix(".toml") else {
                continue;
            };
            let Ok(m) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            if !is_hex(root, 64) || !m.is_file() || roots.contains(root) {
                continue;
            }
            rep.add("record of a start script", name.clone(), m.len());
            if !opts.dry_run {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    // 3c. the compiled Python files of a tree (`pyc/<root>/`, its lock, its list of first files and its count of failures, PANPAK-FORMAT.md §7.6): they
    // live with their root.
    let pyc = store.join("pyc");
    if let Ok(rd) = fs::read_dir(&pyc) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let root = [".lock", ".first", ".first.tmp", ".fails"]
                .iter()
                .find_map(|s| name.strip_suffix(s))
                .unwrap_or(&name)
                .to_string();
            let Ok(m) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            if !is_hex(&root, 64) || roots.contains(root.as_str()) || m.file_type().is_symlink() {
                continue;
            }
            rep.add(
                "compiled Python files",
                name.clone(),
                if m.is_dir() {
                    dir_size(&e.path())
                } else {
                    m.len()
                },
            );
            if !opts.dry_run {
                let _ = if m.is_dir() {
                    fs::remove_dir_all(e.path())
                } else {
                    fs::remove_file(e.path())
                };
            }
        }
    }

    // 4. blobs: a blob that no tree links.
    let blobs = store.join("blobs");
    if let Ok(rd) = fs::read_dir(&blobs) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(m) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            if m.file_type().is_file() && is_blob_name(&name) && m.nlink() == 1 {
                rep.add("blob", name, m.len());
                if !opts.dry_run {
                    let _ = fs::remove_file(e.path());
                }
            } else if m.is_dir() {
                // `.work-<pid>-<time>`: the work folder of a start that died.
                let pid = name
                    .strip_prefix(".work-")
                    .and_then(|r| r.split('-').next())
                    .and_then(|p| p.parse::<i32>().ok());
                if pid.is_some_and(|p| !pid_alive(p)) {
                    rep.add("work", name, dir_size(&e.path()));
                    if !opts.dry_run {
                        let _ = fs::remove_dir_all(e.path());
                    }
                }
            }
        }
        if !opts.dry_run {
            let _ = panpak_core::durable::fsync_dir(&blobs);
        }
    }
    panpak_core::failpoint!("gc.blobs_removed");

    // 5. what is only a cache or a leftover: the ABI cache, the download folders, the runtimes nobody names.
    cache_step(store, opts, &mut rep);
    staging_step(store, opts, &ids, &busy, &mut rep);
    runtimes_step(store, opts, &ids, &mut rep);
    drop(locks);
    Ok(rep)
}

fn cache_step(store: &Path, opts: &Options, rep: &mut Report) {
    let dir = store.join("abi-cache");
    let Ok(rd) = fs::read_dir(&dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(m) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !m.file_type().is_file() || !name.ends_with(".toml") {
            continue;
        }
        // The entry names the farm that it was made for (in its stamps): when that farm is gone the entry is of no use; an old entry goes too.
        let text = fs::read_to_string(e.path()).unwrap_or_default();
        let farm_gone = text.match_indices("/farms/").any(|(i, _)| {
            let root: String = text[i + 7..].chars().take(64).collect();
            is_hex(&root, 64) && !store.join("farms").join(&root).exists()
        });
        if farm_gone || age(&m) > Duration::from_secs(CACHE_DAYS * 86400) {
            rep.add("cache", name, m.len());
            if !opts.dry_run {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

fn staging_step(
    store: &Path,
    opts: &Options,
    ids: &[String],
    busy: &HashSet<String>,
    rep: &mut Report,
) {
    let dir = store.join("staging");
    let Ok(rd) = fs::read_dir(&dir) else { return };
    for e in rd.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let Ok(m) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !m.is_dir() || busy.contains(&id) || panpak_core::validate_app_id(&id).is_err() {
            continue;
        }
        let installed = ids.contains(&id);
        // An app that is not installed has no download in progress (the store lock says so): its folders go at once.
        let limit = if installed {
            Duration::from_secs(STAGING_DAYS * 86400)
        } else {
            Duration::ZERO
        };
        // One folder per version being downloaded: it is in use while something in it is written (the newest entry decides).
        for c in fs::read_dir(e.path()).into_iter().flatten().flatten() {
            let Ok(cm) = fs::symlink_metadata(c.path()) else {
                continue;
            };
            if !cm.is_dir() {
                continue;
            }
            let newest = fs::read_dir(c.path())
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|x| fs::symlink_metadata(x.path()).ok())
                .map(|x| age(&x))
                .min()
                .unwrap_or_else(|| age(&cm));
            if newest >= limit {
                rep.add(
                    "staging",
                    format!("{id}/{}", c.file_name().to_string_lossy()),
                    dir_size(&c.path()),
                );
                if !opts.dry_run {
                    let _ = fs::remove_dir_all(c.path());
                }
            }
        }
        if !opts.dry_run {
            // Empty now: the folder of the app goes too (remove_dir only takes an empty one).
            let _ = fs::remove_dir(e.path());
        }
    }
}

fn runtimes_step(store: &Path, opts: &Options, ids: &[String], rep: &mut Report) {
    let dir = store.join("runtimes");
    let Ok(rd) = fs::read_dir(&dir) else { return };
    // What names a runtime: the stable link of the store, and the launchers and entries of installed apps (older ones name `runtimes/<n>/` directly).
    let mut named: HashSet<String> = HashSet::new();
    if let Ok(t) = fs::read_link(dsk::stable_stub(store)) {
        let s = t.to_string_lossy().into_owned();
        if let Some(i) = s.find("runtimes/") {
            named.insert(s[i + 9..].split('/').next().unwrap_or_default().to_string());
        }
    }
    // The best runtime is the one the next install names, whatever links say. One with a higher number did not answer, and may be of a newer panpak: it is not known
    // to be useless, and with none that answers no runtime is.
    let Ok((best, _)) = best_runtime(store) else {
        return;
    };
    named.insert(best.to_string());
    let mut files: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        for id in ids {
            files.push(home.join(".local/bin").join(id));
        }
    }
    if let Some(data) = dirs::data_dir() {
        for id in ids {
            files.push(data.join("applications").join(format!("{id}.desktop")));
        }
    }
    for f in files {
        let text = match fs::read(f) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            // It may name any of them.
            Err(_) => return,
        };
        for (i, _) in text.match_indices("runtimes/") {
            named.insert(
                text[i + 9..]
                    .split('/')
                    .next()
                    .unwrap_or_default()
                    .to_string(),
            );
        }
    }
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(m) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !m.is_dir()
            || named.contains(&name)
            || name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_digit())
            || name.parse::<u32>().map_or(true, |n| n > best)
        {
            continue;
        }
        rep.add("runtime", name, dir_size(&e.path()));
        if !opts.dry_run {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// `panpak gc [--dry-run]`.
pub fn cmd_gc(dry_run: bool) -> Result<()> {
    let store = store_dir()?;
    let there = store.is_dir();
    let mut rep = if there {
        run(&store, &Options { dry_run }, &[])?
    } else {
        Report::default()
    };
    // The work folders of conversions are in the cache: a person who only converts has no store.
    let left = work_folders(&mut rep, dry_run);
    ensure_code!(
        there || !rep.items.is_empty() || !left.is_empty(),
        ErrorCode::E2004,
        "there is no store yet: nothing to collect"
    );
    print_report(&rep, dry_run);
    for p in left {
        println!("left: {}: a conversion that did not end, or that is still running; if none is running, you can delete it", p.display());
    }
    Ok(())
}

/// Take away the work folders of `convert` and `floor-check` whose process is gone. Returns the ones that nothing tells about: an earlier panpak did not hold its folders, and
/// some network folders have no locks.
fn work_folders(rep: &mut Report, dry_run: bool) -> Vec<PathBuf> {
    let Some(base) = dirs::cache_dir().map(|c| treewriter::work_path(&c)) else {
        return Vec::new();
    };
    let sizes: HashMap<PathBuf, u64> = outfile::HeldDir::abandoned(&base, true)
        .into_iter()
        .map(|p| (p.clone(), dir_size(&p)))
        .collect();
    let gone = if dry_run {
        sizes.keys().cloned().collect()
    } else {
        outfile::HeldDir::abandoned(&base, false)
    };
    for p in gone {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        rep.add(UNFINISHED, name, sizes.get(&p).copied().unwrap_or(0));
    }
    let untold = ["unpack-", "floor-check-", outfile::NOT_HELD];
    names_in(&base)
        .unwrap_or_default()
        .iter()
        .filter(|n| {
            n.to_str()
                .is_some_and(|n| untold.iter().any(|u| n.starts_with(u)))
        })
        .map(|n| base.join(n))
        .collect()
}

const UNFINISHED: &str = "unfinished conversion";

fn print_report(rep: &Report, dry_run: bool) {
    let verb = if dry_run { "would remove" } else { "removed" };
    if rep.deferred {
        println!("another panpak command is working on the store (install, update, repair or remove): the collection was left for the next time");
        if rep.items.is_empty() {
            return;
        }
    }
    for (what, why) in &rep.kept_whole {
        println!("kept whole: {what}: {why}");
    }
    if rep.items.is_empty() {
        println!("nothing to collect");
        return;
    }
    for what in [
        "link", "record", "tree", "farm", "blob", "work", "cache", "staging", "runtime", UNFINISHED,
    ] {
        let n = rep.count(what);
        if n > 0 {
            println!("{verb} {n} {what}(s)");
        }
    }
    if dry_run {
        println!("(the blobs that only the trees above link are counted by the real run: they are linked until the trees go)");
    }
    println!(
        "{} {}",
        if dry_run {
            "would free about"
        } else {
            "freed about"
        },
        humansize(rep.bytes)
    );
}

/// After a step that changes what is alive (apply, remove): collect quietly. The caller has let go of its store lock. A failure never fails the step, and a store
/// that is busy says so and waits for the next time.
pub fn after(store: &Path, held: &[&str]) {
    if let Some(c) = dirs::cache_dir() {
        for p in outfile::HeldDir::abandoned(&treewriter::work_path(&c), false) {
            eprintln!(
                "panpak: removed {}, left by a conversion that did not end",
                p.display()
            );
        }
    }
    match run(store, &Options { dry_run: false }, held) {
        Ok(rep) if rep.deferred => eprintln!("panpak: the collection of the store was left for the next time: another command is working on it"),
        Ok(rep) => {
            for (what, why) in &rep.kept_whole {
                eprintln!("panpak: the collection kept {what} whole: {why}");
            }
        }
        Err(e) => eprintln!("panpak: the collection of the store did not run: {}", panpak_core::err_text(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_the_store_are_told_apart() {
        let r = "ab".repeat(32);
        assert_eq!(tree_entry(&r), Some((r.as_str(), "")));
        assert_eq!(
            tree_entry(&format!("{r}.langs")).map(|t| t.1),
            Some(".langs")
        );
        assert_eq!(
            tree_entry(&format!("{r}.partial")),
            Some((r.as_str(), ".partial"))
        );
        assert_eq!(
            tree_entry(&format!("{r}.damaged123")).map(|t| t.1),
            Some(".damaged123")
        );
        assert!(
            tree_entry(&format!("{r}.damaged")).is_none()
                && tree_entry(&format!("{r}.x")).is_none()
                && tree_entry("abc").is_none()
        );
        assert!(
            tree_entry(&format!("{}.readonly", "AB".repeat(32))).is_none(),
            "upper case is not ours"
        );
        assert!(
            is_blob_name(&format!("{r}-1234"))
                && !is_blob_name(&format!("{r}-"))
                && !is_blob_name(&format!("{r}-12a"))
                && !is_blob_name(".work-1-2")
        );
    }

    #[test]
    fn a_report_counts_by_kind() {
        let mut r = Report::default();
        r.add("tree", "a", 5);
        r.add("blob", "b", 7);
        r.add("blob", "c", 1);
        assert_eq!((r.count("blob"), r.count("tree"), r.bytes), (2, 1, 13));
    }
}
