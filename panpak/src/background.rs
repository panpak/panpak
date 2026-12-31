// SPDX-License-Identifier: MIT OR Apache-2.0
//! The background job of one app (`panpak background <app id>`): PANPAK-FORMAT.md section 6.7.
//!
//! The stub starts it, detached and at the lowest priority, at the start of an app whose `update-state` says it is due. It does two things and neither
//! changes what the app runs: it stages a new version when the update URL has one (6.6: the version is applied at a start when no copy runs), and it reads
//! a part of the installed files, by the budget of the day, to find damage that a disk or a memory left without anyone noticing.
use super::*;
use panpak_core::bgstate::{self, BgState};

/// The most time one run spends reading files.
const VERIFY_SECONDS: u64 = 20;

/// Put the job behind everything the user is doing: the lowest CPU and I/O priority.
fn lower_priority() {
    // SAFETY: plain system calls with integer arguments; a failure only means the job keeps its priority.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 19);
        // ioprio_set(IOPRIO_WHO_PROCESS, this process, class IDLE).
        libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13);
    }
}

/// What the read of a part of the files found.
pub struct Slice {
    pub next_cursor: u64,
    pub bytes: u64,
    pub bad: Vec<PathBuf>,
    /// The end of the list was passed: a whole round is done.
    pub wrapped: bool,
}

/// Check the files of `entries` from `cursor` on against the signed index, until `budget` bytes have been read or `until` has passed.
/// At least one entry is checked per call, so that a budget smaller than a file still goes forward.
pub fn verify_slice(
    tree: &Path,
    chunks: &[panpak_core::Chunk],
    entries: &[panpak_core::Entry],
    cursor: u64,
    budget: u64,
    until: std::time::Instant,
) -> Result<Slice> {
    // Opened once for the slice; `PANPAK-E2010` stops the check instead of calling every file bad.
    let tree_fs = panpak_core::treefs::Tree::open(tree)?;
    let langs = tree_langs(tree);
    let start = if (cursor as usize) < entries.len() {
        cursor as usize
    } else {
        0
    };
    let (mut i, mut bytes, mut bad) = (start, 0u64, Vec::new());
    while i < entries.len() {
        let e = &entries[i];
        if let panpak_core::Kind::File { chunks: ids } = &e.kind {
            bytes += ids
                .iter()
                .map(|&c| chunks[c as usize].raw as u64)
                .sum::<u64>();
        }
        bad.extend(
            verify_entries(
                tree,
                &tree_fs,
                &langs,
                chunks,
                std::slice::from_ref(e),
                true,
            )
            .0,
        );
        i += 1;
        if i > start && (bytes >= budget || std::time::Instant::now() >= until) {
            break;
        }
    }
    let wrapped = i >= entries.len();
    Ok(Slice {
        next_cursor: if wrapped { 0 } else { i as u64 },
        bytes,
        bad,
        wrapped,
    })
}

/// A notice of the job for the person.
struct Notice {
    /// For the portal: a later notice with the same id replaces it.
    id: String,
    title: String,
    body: String,
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// A security update that the next start applies.
fn security_ready(app_id: &str, name: &str, version: &str) -> Notice {
    let what = match clean(version) {
        v if v.is_empty() => "The new version".to_string(),
        v => format!("Version {v}"),
    };
    Notice {
        id: format!("panpak-update-{app_id}"),
        title: format!("{}: a security update is ready", clean(name)),
        body: format!("{what} is ready and is applied the next time {} is started. Close it and open it again to be protected now.", clean(name)),
    }
}

/// The same for a security update that waits for an answer of the person (it asks for a new permission), and how to give it.
fn security_waits(app_id: &str, name: &str) -> Notice {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    let vals = [("name", clean(name)), ("id", app_id.to_string())];
    Notice {
        id: format!("panpak-update-{app_id}"),
        title: fill(&tr(m::SECURITY_WAITS), &vals),
        body: fill(&tr(m::SECURITY_WAITS_HOW), &vals),
    }
}

/// An update that needs a newer panpak: its own id (it does not replace the notice of a security update), in the person's language.
fn needs_newer(app_id: &str, name: &str, version: &str, installed: &str) -> Notice {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    let version = if panpak_core::made_form(version) {
        ""
    } else {
        version
    };
    let vals = vec![
        ("name", clean(name)),
        ("version", clean(version)),
        ("installed", clean(installed)),
        ("how", tr(m::how_to_update()).into_owned()),
    ];
    Notice {
        id: format!("panpak-needs-newer-{app_id}"),
        title: fill(&tr(m::for_version(m::NEEDS_NEWER_TITLE, version)), &vals),
        body: fill(&tr(m::for_version(m::NEEDS_NEWER_BODY, installed)), &vals),
    }
}

impl Notice {
    /// The arguments of `org.freedesktop.portal.Notification.AddNotification (s id, a{sv} notification)`.
    fn portal_args(&self) -> Vec<panpak_core::dbus::Value> {
        use panpak_core::dbus::Value;
        let entries = [("title", &self.title), ("body", &self.body)]
            .into_iter()
            .map(|(k, v)| {
                Value::Entry(
                    Box::new(Value::str(k)),
                    Box::new(Value::variant(Value::str(v))),
                )
            })
            .collect();
        vec![Value::str(&self.id), Value::Array("{sv}".into(), entries)]
    }

    /// Show it: by the notification service of the desktop, and by the portal where there is no service (`dialog`, the same order as for a question: the portal says `ok` to a
    /// process in no scope of an app and shows nothing). False when nobody could see it.
    fn show(&self) -> bool {
        if let Some(shown) = crate::dialog::tell(&self.title, &self.body) {
            return shown;
        }
        if !crate::dialog::portal_knows_us() {
            return false;
        }
        let Ok(mut conn) =
            panpak_core::dbus::Connection::session(std::time::Duration::from_secs(3))
        else {
            return false;
        };
        conn.call(
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Notification",
            "AddNotification",
            self.portal_args(),
            vec![],
        )
        .is_ok()
    }
}

/// The name and the version of the installed version of an app (`current`), without control characters.
pub fn installed_name_version(appdir: &Path) -> Option<(String, String)> {
    let rec = panpak_core::durable::resolve_link(&appdir.join("current")).ok()?;
    let o = panpak_core::record::open_verified(&rec).ok()?;
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    Some((
        clean(&o.manifest.app.name),
        clean(panpak_core::version_said(&o.manifest)),
    ))
}

/// Whether a copy of the app is open. The lock is held only for the question.
fn copy_runs(app_id: &str) -> bool {
    remove::lock_no_copies(app_id, "the check").is_err()
}

/// How a check for an update ended.
enum Checked {
    Well,
    NeedsNewer {
        told: bool,
    },
    /// `again`: nothing was downloaded for nothing (no network, for example), so it costs little to try again soon.
    Failed {
        again: bool,
        full: bool,
    },
}

/// This process downloaded a new version whole.
static DOWNLOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn downloaded() {
    DOWNLOADED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The check of an app: what is new is staged, never applied here. When the next one is due is the caller's.
fn check(app_id: &str, appdir: &Path, st: &mut BgState, now: u64, allow_insecure: bool) -> Checked {
    match cmd_update(
        app_id,
        false,
        false,
        panpak_core::release::Allow::default(),
        allow_insecure,
        30,
        true,
        false,
    ) {
        Ok(_) => {
            st.last_check = now;
            st.clear_needs();
            Checked::Well
        }
        // An update that this panpak cannot read is not a failure (only the end, the manifest and the signature are read). The person is told once per version.
        Err(e) if panpak_core::needs_newer(&e).is_some() => {
            let n = panpak_core::needs_newer(&e).expect("checked");
            st.last_check = now;
            st.set_needs(n);
            // A notice that nobody could see is tried again by the job of the next day.
            if st.needs_notified != st.needs_version
                && installed_name_version(appdir).is_some_and(|(name, installed)| {
                    needs_newer(app_id, &name, &st.needs_version, &installed).show()
                })
            {
                st.needs_notified = st.needs_version.clone();
            }
            eprintln!("panpak: {}", panpak_core::err_text(&e));
            Checked::NeedsNewer {
                told: st.needs_notified == st.needs_version,
            }
        }
        Err(e) => {
            // Only a note: the rest of the job does not wait for it.
            if panpak_core::refusal(&e).is_some() {
                let _ = bgstate::note(appdir, Some(&e), now);
            }
            eprintln!(
                "panpak: the check for an update of {app_id} failed: {}",
                panpak_core::err_text(&e)
            );
            let full = panpak_core::is_storage_full(&e);
            let whole = DOWNLOADED.load(std::sync::atomic::Ordering::Relaxed);
            Checked::Failed {
                again: !(full || whole),
                full,
            }
        }
    }
}

/// A security update that is not applied, because the app runs or because it asks for a new permission and waits for the person: one notice per version.
fn tell_security(app_id: &str, appdir: &Path, st: &mut BgState) {
    if let (Some(staged), Some(state)) = (
        panpak_core::pending::staged_record(appdir),
        panpak_core::pending::read_state(appdir),
    ) {
        // One that the person found by hand, with the automatic updates off, does not enter at the next start: they know that it is there.
        let by_hand = state.by_hand && !state.waits() && !panpak_core::config::load().updates;
        if state.security && !by_hand {
            if let Ok(o) = panpak_core::record::open_verified(&staged) {
                let root12: String = panpak_core::hex(&o.footer.root).chars().take(12).collect();
                let name = &o.manifest.app.name;
                // A version that the author has withdrawn meanwhile is never applied.
                let revision = o.manifest.release.as_ref().map_or(0, |r| r.revision);
                let withdrawn = panpak_core::trust::read_known(appdir)
                    .ok()
                    .flatten()
                    .is_some_and(|s| revision < s.floor_in_force());
                if !withdrawn
                    && st.notified != root12
                    && (state.waits() || copy_runs(app_id))
                    // One that could not be shown is tried again by the next job: nothing else tells the person of an update that waits.
                    && if state.waits() {
                        security_waits(app_id, name)
                    } else {
                        security_ready(app_id, name, panpak_core::version_said(&o.manifest))
                    }
                    .show()
                {
                    st.notified = root12;
                }
            }
        }
    }
}

/// The disk is full, so the version that fixes the app cannot come in.
fn tell_full(app_id: &str, appdir: &Path) -> bool {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    let Some((name, version)) = installed_name_version(appdir) else {
        return false;
    };
    let text = tr(m::for_version(m::FAILED_SPACE, &version));
    Notice {
        id: format!("panpak-update-{app_id}"),
        title: name,
        body: fill(&text, &[("now", version)]),
    }
    .show()
}

fn has_address(appdir: &Path) -> bool {
    fs::read_to_string(appdir.join("update.url")).is_ok_and(|u| !u.trim().is_empty())
}

/// At a start of an app in protected mode: look for the version that ends it, at most every `PROTECTED_EVERY` seconds whatever comes of it. The daily job keeps its own times.
fn search_protected(app_id: &str, store: &Path, appdir: &Path, allow_insecure: bool) -> Result<()> {
    if !panpak_core::config::load().updates || !has_address(appdir) {
        return Ok(());
    }
    // Another job of the app is at work: it looks for the update too.
    let Some(_job) = job_lock(store, app_id)? else {
        return Ok(());
    };
    let now = bgstate::now();
    let mut st = bgstate::read(appdir);
    if !st.may_search(now) {
        return Ok(());
    }
    let due = st.due_at(now);
    // Before the network: a search that fails, or is stopped, counts too.
    st.protected_next = now + bgstate::PROTECTED_EVERY;
    if let Err(e) = bgstate::write(appdir, &st) {
        // So full that not even this can be kept: said at every start, unless the file already says that it was.
        if panpak_core::is_storage_full(&e) && !st.protected_full {
            tell_full(app_id, appdir);
        }
        return Err(e);
    }
    let ended = check(app_id, appdir, &mut st, now, allow_insecure);
    let full = matches!(ended, Checked::Failed { full: true, .. });
    if matches!(ended, Checked::Failed { again: false, .. }) {
        st.protected_next = bgstate::now() + bgstate::PROTECTED_AGAIN;
    }
    // What came of it is given back: else the disk stays full. Not while another command works on the app: a repair downloads there too.
    let alone = panpak_core::applock::lock_for(store, app_id, std::time::Duration::ZERO);
    if full && alone.is_ok() {
        let _ = fs::remove_dir_all(store.join("staging").join(app_id));
    }
    drop(alone);
    // Said once, until a search ends in another way: only the person can make room.
    st.protected_full = full && (st.protected_full || tell_full(app_id, appdir));
    tell_security(app_id, appdir, &mut st);
    bgstate::write_search(appdir, st, due.then_some(now))
}

/// `panpak background [--force] [--after-start] [--allow-insecure-http] <app id>`.
pub fn cmd_background(
    app_id: &str,
    force: bool,
    after_start: bool,
    at_exit: bool,
    allow_insecure: bool,
) -> Result<()> {
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    if fs::symlink_metadata(&appdir).is_err() {
        bail_code!(ErrorCode::E2004, "{app_id} is not installed");
    }
    lower_priority();
    if at_exit {
        // The last copy has just ended: what it left undone, in this order. The staged update is applied (nothing is asked: a version with new permissions waits for the user), then
        // the files found damaged are repaired (this may use the network), then the rest of the job as usual.
        if let Err(e) = cmd_apply(
            app_id,
            false,
            false,
            true,
            panpak_core::release::Allow::default(),
        ) {
            eprintln!(
                "panpak: {app_id}: the staged update was not applied: {}",
                panpak_core::err_text(&e)
            );
        }
        cmd_repair_if_damaged(app_id, allow_insecure)?;
        gc::after(&store, &[]);
    }
    if after_start && panpak_core::release::is_marked_protected(&appdir) {
        if let Err(e) = search_protected(app_id, &store, &appdir, allow_insecure) {
            eprintln!("panpak: {app_id}: {}", panpak_core::err_text(&e));
        }
        if !force && !bgstate::due(&appdir, bgstate::now()) {
            return Ok(());
        }
    }
    if after_start {
        // The start of the app comes first: nothing of this competes with it. (The app may be gone when the wait ends: then there is nothing to do.)
        std::thread::sleep(std::time::Duration::from_secs(20));
        if fs::symlink_metadata(&appdir).is_err() {
            return Ok(());
        }
    }
    // One job per app: a second one that finds the first at work has nothing to do.
    let Some(_job) = job_lock(&store, app_id)? else {
        return Ok(());
    };
    let now = bgstate::now();
    if !force && !bgstate::due(&appdir, now) {
        return Ok(());
    }
    let config = panpak_core::config::load();
    let mut st = bgstate::read(&appdir);

    // 1. The update: staged, never applied here.
    let has_url = has_address(&appdir);
    if config.updates && has_url {
        let ended = check(app_id, &appdir, &mut st, now, allow_insecure);
        (st.failures, st.next_check) = match ended {
            Checked::Well => (0, now + bgstate::DAY),
            // Nothing is tried again until the panpak changes, or for a week (a day while the person was not told).
            Checked::NeedsNewer { told: true } => (0, now + bgstate::WEEK),
            Checked::NeedsNewer { told: false } => (0, now + bgstate::DAY),
            Checked::Failed { .. } => (st.failures + 1, now + bgstate::backoff(st.failures + 1)),
        };
    } else {
        st.next_check = now + bgstate::DAY;
    }

    // 2. A security update that is not applied.
    tell_security(app_id, &appdir, &mut st);

    // 3. A language of the person that the tree of the installed version left out (PANPAK-FORMAT.md §7.8): its translations are downloaded by the
    // repair, from the address of the app, when no copy runs.
    if config.updates && has_url && languages_missing(&store, &appdir) {
        try_repair(app_id, allow_insecure);
    }

    // 4. The rotating verification of the installed files.
    if config.verify_mb > 0 {
        verify_step(
            app_id,
            &store,
            &appdir,
            &config,
            &mut st,
            now,
            allow_insecure,
        );
    }
    bgstate::write_job(&appdir, &st)
}

/// The same lock for an update that a person asked for: a job at work downloads the same version into the same folder and writes the same notes, so it ends first.
/// `None` where no job was ever at work: a command that is refused leaves no file behind.
pub(crate) fn wait_job(store: &Path, app_id: &str) -> Result<Option<File>> {
    panpak_core::validate_app_id(app_id)?;
    if fs::symlink_metadata(job_path(store, app_id)).is_err() {
        return Ok(None);
    }
    // A search of the window has the other apps after this one, and can be stopped: it waits as a command does.
    let wait = if crate::frontend::checking() {
        panpak_core::applock::WAIT
    } else {
        crate::patience()
    };
    let person = !crate::frontend::checking() && !crate::json::operation();
    wait_moving(store, app_id, wait, STILL, person)
}

/// How long a download that was seen to go on may show nothing new: more than the longest pause that a server can ask for, and than the making of the files of a big app on a slow disk.
const STILL: std::time::Duration = std::time::Duration::from_secs(360);

/// Waits for the job for `wait`. A person at the terminal (`person`) reads once that its download goes on, and from then on the wait lasts for as long as it does, and `still` more. Whoever waits
/// can be stopped: the job is on its own.
fn wait_moving(
    store: &Path,
    app_id: &str,
    wait: std::time::Duration,
    still: std::time::Duration,
    person: bool,
) -> Result<Option<File>> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    let words = |text| {
        let app = installed_name_version(&store.join("apps").join(app_id));
        let name = app.map_or_else(|| app_id.to_string(), |(n, _)| n);
        fill(&tr(text), &[("name", name)])
    };
    let (mut moved, mut left, mut seen) = (std::time::Instant::now(), wait, None);
    for turn in 0u64.. {
        crate::json::stop_if_asked()?;
        if let Some(l) = job_lock(store, app_id)? {
            return Ok(Some(l));
        }
        if person && turn % 5 == 0 {
            let now = pieces_here(&store.join("staging").join(app_id));
            // Fewer pieces are of a download that ended.
            if seen.replace(now).is_some_and(|before| before < now) {
                moved = std::time::Instant::now();
                if left != still {
                    left = still;
                    eprintln!("{}", words(m::ALREADY_DOWNLOADING));
                }
            }
        }
        if moved.elapsed() >= left {
            // It is not known what the job does: this is true of all of it.
            return Err(panpak_core::told(ErrorCode::E2008, words(m::FAILED_BUSY)));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    unreachable!("it ends inside")
}

/// How many pieces of a version are in the folder of its download, the patches among them (a folder in that of the version).
fn pieces_here(staging: &Path) -> usize {
    let entries = |p: &Path| fs::read_dir(p).into_iter().flatten().flatten();
    let of =
        |v: fs::DirEntry| entries(&v.path()).count() + entries(&v.path().join("patches")).count();
    entries(staging).map(of).sum()
}

fn job_path(store: &Path, app_id: &str) -> std::path::PathBuf {
    store.join("locks").join(format!("{app_id}.bg"))
}

/// The lock of the job of one app: `<store>/locks/<id>.bg`, taken without waiting. `None` when another job holds it.
pub(crate) fn job_lock(store: &Path, app_id: &str) -> Result<Option<File>> {
    use std::os::unix::io::AsRawFd;
    fs::create_dir_all(store.join("locks"))?;
    let f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(job_path(store, app_id))?;
    // SAFETY: flock on a descriptor that `f` owns.
    let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    Ok((r == 0).then_some(f))
}

fn verify_step(
    app_id: &str,
    store: &Path,
    appdir: &Path,
    config: &panpak_core::config::Config,
    st: &mut BgState,
    now: u64,
    allow_insecure: bool,
) {
    let today = now / bgstate::DAY;
    if st.verify_day != today {
        st.verify_day = today;
        st.verified_bytes = 0;
    }
    let budget = (config.verify_mb << 20).saturating_sub(st.verified_bytes);
    if budget == 0 {
        return;
    }
    // The app lock keeps a removal or an update from moving the files while they are read.
    let Ok(_app) = panpak_core::applock::lock_for(store, app_id, std::time::Duration::from_secs(2))
    else {
        return;
    };
    let Ok(rec_path) = panpak_core::durable::resolve_link(&appdir.join("current")) else {
        return;
    };
    let Ok(rec) = panpak_core::record::open_verified(&rec_path) else {
        return;
    };
    let tree = store.join("trees").join(panpak_core::hex(&rec.footer.root));
    let Ok((chunks, entries)) = panpak_core::parse_index(&rec.raw_index) else {
        return;
    };
    if !tree.join(".complete").exists() {
        return;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(VERIFY_SECONDS);
    let slice = match verify_slice(&tree, &chunks, &entries, st.cursor, budget, until) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("panpak: {app_id}: {}", panpak_core::err_text(&e));
            return;
        }
    };
    st.cursor = slice.next_cursor;
    st.verified_bytes += slice.bytes;
    if slice.wrapped {
        st.last_round = now;
    }
    if slice.bad.is_empty() {
        return;
    }
    st.damaged = st.damaged.saturating_add(slice.bad.len() as u32);
    st.damaged_first = slice.bad[0].display().to_string();
    eprintln!(
        "panpak: {app_id}: {} file(s) do not match the signed index, for example {}",
        slice.bad.len(),
        st.damaged_first
    );
    drop(_app);
    // Made right now when no copy of the app runs; otherwise at a start with none (the stub asks for it), or by `panpak repair`.
    if try_repair(app_id, allow_insecure) {
        st.damaged = 0;
        st.damaged_first.clear();
    }
}

/// Repair the installed version if no copy runs. True when it was repaired.
fn try_repair(app_id: &str, allow_insecure: bool) -> bool {
    match remove::lock_no_copies(app_id, "the repair") {
        Ok(l) => drop(l),
        Err(_) => return false,
    }
    match cmd_repair(app_id, None, allow_insecure, 30) {
        Ok(()) => true,
        Err(e) => {
            eprintln!(
                "panpak: {app_id} could not be repaired now: {}",
                panpak_core::err_text(&e)
            );
            false
        }
    }
}

/// Whether the person uses a language whose translations the tree of the installed version does not have.
fn languages_missing(store: &Path, appdir: &Path) -> bool {
    let Ok(rec) = panpak_core::durable::resolve_link(&appdir.join("current")) else {
        return false;
    };
    let Ok(o) = panpak_core::record::open_verified(&rec) else {
        return false;
    };
    let Ok((_, entries)) = panpak_core::parse_index(&o.raw_index) else {
        return false;
    };
    // Only the groups that the package has: a language that it does not translate is never missing.
    let present = panpak_core::langs::groups_in(entries.iter().map(|e| {
        (
            e.path.as_path(),
            matches!(e.kind, panpak_core::Kind::File { .. }),
        )
    }));
    let had = panpak_core::langs::read_tree_langs(
        &store.join("trees"),
        &panpak_core::hex(&o.footer.root),
    );
    had.lacks_any(&panpak_core::langs::current_user_langs(), &present)
}

/// The repair of files that the job found damaged, when no copy of the app runs (nothing is asked). The stub does not run it at a start: the start waits for nothing.
pub fn cmd_repair_if_damaged(app_id: &str, allow_insecure: bool) -> Result<()> {
    panpak_core::validate_app_id(app_id)?;
    let appdir = store_dir()?.join("apps").join(app_id);
    if bgstate::read(&appdir).damaged == 0 {
        return Ok(());
    }
    if try_repair(app_id, allow_insecure) {
        crate::clear_damaged(&appdir);
        eprintln!("panpak: {app_id}: the files that did not match were made right");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_goes_on_while_the_download_moves() {
        use panpak_core::{i18n, messages as m};
        let store = std::env::temp_dir().join(format!("panpak-wait-{}", std::process::id()));
        let id = "org.example.app";
        let pieces = store.join("staging").join(id).join("a");
        std::fs::create_dir_all(pieces.join("patches")).unwrap();
        let _job = job_lock(&store, id).unwrap().unwrap();
        let secs = std::time::Duration::from_secs;
        let busy = i18n::fill(&i18n::tr(m::FAILED_BUSY), &[("name", id.to_string())]);
        // Two seconds are over long before the last piece comes. The first ones are patches.
        let began = std::time::Instant::now();
        let ended = std::thread::scope(|s| {
            s.spawn(|| {
                for n in 0..8 {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    let to = if n < 4 {
                        pieces.join("patches")
                    } else {
                        pieces.clone()
                    };
                    std::fs::write(to.join(n.to_string()), "x").unwrap();
                }
            });
            wait_moving(&store, id, secs(2), secs(3), true)
        });
        let e = ended.unwrap_err();
        assert!(began.elapsed() > secs(6), "it gave up while pieces came");
        assert_eq!(panpak_core::code_of(&e, ErrorCode::E2000), ErrorCode::E2008);
        assert!(format!("{e:#}").contains(&busy), "{e:#}");
        // Nothing comes, or it is a front end that waits: the time is the short one, whatever is in the folder.
        for person in [true, false] {
            let began = std::time::Instant::now();
            assert!(wait_moving(&store, id, secs(1), secs(60), person).is_err());
            assert!(began.elapsed() < secs(20));
        }
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn the_notice_has_the_shape_the_portal_wants() {
        use panpak_core::dbus::Value;
        let a = security_ready("org.example.app", "A\nname", "1.2").portal_args();
        let sig: String = a.iter().map(Value::signature).collect();
        assert_eq!(sig, "sa{sv}");
        assert_eq!(a[0], Value::str("panpak-update-org.example.app"));
        let Value::Array(_, entries) = &a[1] else {
            panic!()
        };
        let text = format!("{entries:?}");
        assert!(
            text.contains("Aname: a security update is ready")
                && text.contains("Version 1.2 is ready")
                && !text.contains('\n'),
            "{text}"
        );
    }

    #[test]
    fn the_notice_of_a_security_update_that_waits_says_how_to_answer() {
        use panpak_core::dbus::Value;
        let a = security_waits("org.example.app", "A\nname").portal_args();
        let sig: String = a.iter().map(Value::signature).collect();
        assert_eq!(sig, "sa{sv}");
        assert_eq!(a[0], Value::str("panpak-update-org.example.app"));
        let Value::Array(_, entries) = &a[1] else {
            panic!()
        };
        let text = format!("{entries:?}");
        assert!(
            entries.len() == 2
                && text.contains("Aname")
                && text.contains("panpak update org.example.app"),
            "{text}"
        );
    }

    #[test]
    fn the_notice_of_an_update_that_needs_a_newer_panpak_says_what_to_do() {
        use panpak_core::dbus::Value;
        let a = needs_newer("org.example.app", "A\nname", "2.0", "1.9").portal_args();
        let sig: String = a.iter().map(Value::signature).collect();
        assert_eq!(sig, "sa{sv}");
        assert_eq!(
            a[0],
            Value::str("panpak-needs-newer-org.example.app"),
            "its own id: it does not replace the notice of a security update"
        );
        let Value::Array(_, entries) = &a[1] else {
            panic!()
        };
        let text = format!("{entries:?}");
        // The language of the test environment may be any: the English text is checked when the catalog is the English one.
        if panpak_core::i18n::tr(panpak_core::messages::NEEDS_NEWER_TITLE)
            == panpak_core::messages::NEEDS_NEWER_TITLE
        {
            assert!(
                text.contains("Aname 2.0 needs a newer Panpak")
                    && text.contains("Aname keeps working at version 1.9. To get the new version, update Panpak: follow the instructions at panpak.org/update.")
                    && !text.contains('\n'),
                "{text}"
            );
        }
    }
}
