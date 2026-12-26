// SPDX-License-Identifier: MIT OR Apache-2.0
//! Who the data of an app belong to: a small file beside the private folders, outside every view. PANPAK-FORMAT.md section 6.11.
//!
//! The pin of an installed app is in the store (`apps/<id>/trust`) and goes with the app; the data stay. What says whose they are, and which versions the
//! author warned about, is kept here: `userdata/.owners/<space>`, one file for each set of private folders (a *space*). The first owner of an id has the
//! space `<id>`. A name with `@` (`<id>@<16 hex digits>`, drawn at random, never made from the key) is reserved for a second owner of the same id.
//!
//! The file ends with a hash of what is above it. A file that does not pass (cut short, edited, copied from another space) means "the owner is not known":
//! never "there is no owner", never a floor of 0, and nothing is deleted because of it.
use crate::{trust, Manifest};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs,
    io::Read,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// The folder of the files, and the one of the floors that outlive the data, both in the folder of the private homes. No app id starts with a dot.
pub const OWNERS: &str = ".owners";
pub const FLOORS: &str = ".floors";
const FORMAT: u64 = 1;
const MAX: u64 = 64 * 1024;
const HEAD: &str = "# Kept by panpak: who the data of this app belong to. Do not edit.\n";

/// The owner of a space.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Owner {
    pub space: String,
    pub id: String,
    /// Made by `panpak convert` on some computer: its key says who converted it, not who made the app.
    pub converted: bool,
    pub key: String,
    pub recovery: String,
    /// The keys before `key`, the oldest first. None of them is the owner any more; the floor holds for packages signed by them too.
    pub earlier: Vec<String>,
    pub floor: u64,
    /// The version whose revision is the floor, when it is known.
    pub floor_version: Option<String>,
    /// The floor that the person set aside (`panpak allow-unsafe-versions`): a floor up to this one does not hold.
    pub waived_floor: u64,
    pub seen_revision: u64,
    /// The signed hash of the package, for a converted app.
    pub package: Option<String>,
    extra: Vec<String>,
}

/// What is found for a space.
#[derive(Debug)]
pub enum Found {
    Owner(Box<Owner>),
    /// No file.
    None,
    /// A file that does not pass the check: the owner is not known.
    Broken,
    /// Written by a newer panpak: not used and not changed.
    Newer,
    /// The file or its folder cannot be read (rights, an error of the disk, a link in the way): not used and not changed.
    Unreadable(String),
}

/// The floor that holds: none when the person set this one, or a higher one, aside.
pub fn effective(floor: u64, waived: u64) -> u64 {
    if floor <= waived {
        0
    } else {
        floor
    }
}

fn seal(body: &str) -> String {
    format!("blake3:{}", blake3::hash(body.as_bytes()).to_hex())
}

fn one_line(v: &str) -> bool {
    !v.is_empty() && !v.chars().any(char::is_control)
}

impl Owner {
    pub fn render(&self) -> String {
        let mut o = String::from(HEAD);
        let mut line = |k: &str, v: &str| o.push_str(&format!("{k}={v}\n"));
        line("format", &FORMAT.to_string());
        line("space", &self.space);
        line("id", &self.id);
        line("kind", if self.converted { "converted" } else { "built" });
        line("key", &self.key);
        line("recovery", &self.recovery);
        for k in &self.earlier {
            line("earlier", k);
        }
        line("floor", &self.floor.to_string());
        if let Some(v) = self.floor_version.as_deref().filter(|v| one_line(v)) {
            line("floor_version", v);
        }
        if self.waived_floor > 0 {
            line("waived_floor", &self.waived_floor.to_string());
        }
        line("seen_revision", &self.seen_revision.to_string());
        if let Some(p) = &self.package {
            line("package", p);
        }
        for e in &self.extra {
            o.push_str(e);
            o.push('\n');
        }
        let check = seal(&o);
        o.push_str(&format!("check={check}\n"));
        o
    }

    /// The owner in `text`, which was read from the file named `space` and is not of a newer format. `Err(true)`: of a newer panpak; `Err(false)`: broken.
    fn parse(text: &str, space: &str) -> std::result::Result<Owner, bool> {
        let at = text.rfind("check=").ok_or(false)?;
        let (body, last) = text.split_at(at);
        if last != format!("check={}\n", seal(body)) || !(body.is_empty() || body.ends_with('\n')) {
            return Err(false);
        }
        let mut o = Owner::default();
        let num = |v: &str| v.parse::<u64>().map_err(|_| false);
        for l in body.lines().filter(|l| !l.starts_with('#')) {
            let (k, v) = l.split_once('=').ok_or(false)?;
            match k {
                "format" => {}
                "space" => o.space = v.into(),
                "id" => o.id = v.into(),
                "kind" => o.converted = v == "converted",
                "key" => o.key = v.into(),
                "recovery" => o.recovery = v.into(),
                "earlier" => o.earlier.push(v.into()),
                "floor" => o.floor = num(v)?,
                "floor_version" => o.floor_version = Some(v.into()),
                "waived_floor" => o.waived_floor = num(v)?,
                "seen_revision" => o.seen_revision = num(v)?,
                "package" => o.package = Some(v.into()),
                _ => o.extra.push(l.into()),
            }
        }
        // Sealed and whole, with a key of a type that comes later: of a newer panpak, not damaged.
        let later = |r: Result<()>| r.is_err_and(|e| trust::is_newer(&e));
        if later(crate::parse_pubkey(&o.key).map(|_| ()))
            || later(trust::parse_commitment(&o.recovery).map(|_| ()))
        {
            return Err(true);
        }
        let whole = o.space == space
            && id_of_space(space) == Some(o.id.as_str())
            && crate::parse_pubkey(&o.key).is_ok()
            && !o.recovery.is_empty();
        whole.then_some(o).ok_or(false)
    }

    /// The owner that the pin of an installed app describes, with the keys before it that its package carries.
    fn of_installed(
        space: &str,
        st: &trust::State,
        man: &Manifest,
        package: &str,
    ) -> Option<Owner> {
        let pin = st.pin()?;
        let converted = man.origin.is_some();
        let mut o = Owner {
            space: space.into(),
            id: man.app.id.clone(),
            converted,
            key: pin.root.clone(),
            recovery: pin.recovery,
            package: converted.then(|| package.to_string()),
            ..Owner::default()
        };
        for k in signed_past(man, false) {
            o.note_earlier(&k);
        }
        o.take_floor(st);
        Some(o)
    }

    fn note_earlier(&mut self, key: &str) {
        if key != self.key && !self.earlier.iter().any(|k| k == key) {
            self.earlier.push(key.to_string());
        }
    }

    fn take_floor(&mut self, st: &trust::State) {
        self.floor = st.floor;
        self.floor_version = st.floor_version.clone();
        self.waived_floor = st.waived_floor;
        self.seen_revision = st.seen_revision;
    }

    /// The warnings of this owner for a package of `man`, which continues it: none across the recovery key (`trust::follow_steps`).
    pub fn warnings_for(&self, man: &Manifest) -> Option<&Owner> {
        (self.is_owner(man) && !self.recovered_by(man)).then_some(self)
    }

    /// Whether `key` signed packages of this owner, now or before.
    pub fn knows(&self, key: &str) -> bool {
        self.key == key || self.earlier.iter().any(|k| k == key)
    }

    /// Whether the package of `man` is of this owner: the same key and commitment, or a succession that starts from them. Only forward: a key that was replaced is
    /// not the owner.
    pub fn is_owner(&self, man: &Manifest) -> bool {
        let Some(t) = &man.trust else { return false };
        let pin = trust::Pin {
            root: self.key.clone(),
            recovery: self.recovery.clone(),
        };
        self.id == man.app.id && trust::follow(&self.id, &pin, t).is_ok()
    }

    /// Whether the package of `man` continues this owner through the recovery key.
    fn recovered_by(&self, man: &Manifest) -> bool {
        let pin = trust::Pin {
            root: self.key.clone(),
            recovery: self.recovery.clone(),
        };
        man.trust
            .as_ref()
            .and_then(|t| trust::follow_steps(&self.id, &pin, t).ok())
            .is_some_and(|(_, recovered)| recovered)
    }

    /// The floor for a package signed by `key`: that of the owner for each of its keys, nothing for another author.
    pub fn floor_for(&self, key: &str) -> u64 {
        if self.knows(key) {
            effective(self.floor, self.waived_floor)
        } else {
            0
        }
    }
}

/// The keys that the package of `man` proves as its past: each one signed a step (`from`) and the whole chain from it to the key of the package is signed. A key that a
/// step only names (`to`) proves nothing: a package that names the key of somebody else there, and leaves it again with the recovery key, would put its floor
/// on the packages of that author. With `binding`, only the keys whose warnings bind this package: none that lies behind a step of the recovery key.
fn signed_past(man: &Manifest, binding: bool) -> Vec<String> {
    let Some(t) = &man.trust else {
        return Vec::new();
    };
    t.chain
        .iter()
        .filter(|s| s.by == "root")
        .filter(|s| {
            let from = trust::Pin {
                root: s.from.clone(),
                recovery: s.recovery.clone(),
            };
            trust::follow_steps(&man.app.id, &from, t)
                .is_ok_and(|(_, recovered)| !(binding && recovered))
        })
        .map(|s| s.from.clone())
        .collect()
}

/// The id of a space name: `<id>`, or `<id>@<16 hex digits>`.
pub fn id_of_space(space: &str) -> Option<&str> {
    let id = match space.split_once('@') {
        Some((id, n)) => {
            let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
            if n.len() != 16 || !n.bytes().all(hex) {
                return None;
            }
            id
        }
        None => space,
    };
    crate::validate_app_id(id).is_ok().then_some(id)
}

/// The folder of the private homes (`$XDG_DATA_HOME/panpak/userdata`), from the folder of the store.
pub fn userdata(store: &Path) -> PathBuf {
    store.join("userdata")
}

/// A folder of ours below the private homes: a real folder (a link is not followed) of this account.
fn own_dir(dir: &Path, make: bool) -> std::io::Result<bool> {
    match fs::symlink_metadata(dir) {
        // SAFETY: geteuid(2) cannot fail.
        Ok(m) if m.is_dir() && m.uid() == unsafe { libc::geteuid() } => Ok(true),
        Ok(_) => Err(std::io::Error::other("it is not a folder of this account")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && make => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The text of a small regular file, never through a link. `None`: no such file.
fn small_file(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let f = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    if f.metadata()?.is_file() {
        f.take(MAX + 1).read_to_end(&mut out)?;
    }
    Ok(Some(out))
}

/// What is known of the owner of `space`.
pub fn read(store: &Path, space: &str) -> Found {
    let dir = userdata(store).join(OWNERS);
    if id_of_space(space).is_none() {
        return Found::None;
    }
    match own_dir(&dir, false) {
        Ok(true) => {}
        Ok(false) => return Found::None,
        Err(e) => return Found::Unreadable(format!("{}: {e}", dir.display())),
    }
    let path = dir.join(space);
    match small_file(&path) {
        Ok(None) => Found::None,
        Err(e) => Found::Unreadable(format!("{}: {e}", path.display())),
        // The format first: a newer one may be sealed in another way, be longer, or not be text.
        Ok(Some(b)) if trust::format_of(&b, FORMAT) == trust::FormatLine::Newer => Found::Newer,
        Ok(Some(b)) if b.len() as u64 > MAX => Found::Broken,
        Ok(Some(b)) => match std::str::from_utf8(&b).map(|t| Owner::parse(t, space)) {
            Ok(Ok(o)) => Found::Owner(Box::new(o)),
            Ok(Err(true)) => Found::Newer,
            _ => Found::Broken,
        },
    }
}

/// Write the file of `o.space`, whole and at once.
pub fn write(store: &Path, o: &Owner) -> Result<()> {
    let dir = userdata(store).join(OWNERS);
    own_dir(&dir, true).with_context(|| format!("{}", dir.display()))?;
    crate::durable::write_file(&dir.join(&o.space), o.render().as_bytes(), 0o600)
}

/// Take the file of `space` away (its data were deleted), and the damaged one that was put aside: it names the app too. A file of a newer panpak stays, and so does
/// one that cannot be read, which may be one: that is an error.
pub fn forget(store: &Path, space: &str) -> Result<()> {
    if id_of_space(space).is_none() {
        return Ok(());
    }
    match read(store, space) {
        Found::Newer => return Ok(()),
        Found::Unreadable(why) => {
            bail!("the file that says whose the data of {space} were cannot be read, and it was left as it is ({why})")
        }
        _ => {}
    }
    let dir = userdata(store).join(OWNERS);
    for p in [dir.join(space), aside(&dir, space)] {
        match fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("forget the owner of {space}"))
            }
            _ => {}
        }
    }
    Ok(())
}

/// Where a file that is not to be trusted is kept, never read again. The name is never that of a space.
fn aside(dir: &Path, space: &str) -> PathBuf {
    dir.join(format!("{space}@unreadable"))
}

fn put_aside(store: &Path, space: &str) -> Result<()> {
    let dir = userdata(store).join(OWNERS);
    fs::rename(dir.join(space), aside(&dir, space))
        .with_context(|| format!("put the owner of {space} aside"))
}

/// Which file it is: a file that is written again is another one, since every write makes a new file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Which(u64, u64, i64, i64);

/// The file of a newer panpak that keeps every package of `id` out: only while no app is installed.
pub fn newer_in_the_way(store: &Path, id: &str) -> Option<Which> {
    if installed(store, id) || !matches!(read(store, id), Found::Newer) {
        return None;
    }
    let m = fs::symlink_metadata(userdata(store).join(OWNERS).join(id)).ok()?;
    Some(Which(m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}

/// Whether an app with the id is installed. What cannot be looked at counts as installed.
pub fn installed(store: &Path, id: &str) -> bool {
    !matches!(
        fs::symlink_metadata(store.join("apps").join(id).join("current")),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory)
    )
}

/// Put the file of a newer panpak aside, after a person said so for `told`, the file that `newer_in_the_way` found: nobody knows whose the data are then. It is kept as
/// it is (it may be a good one), under a name that nothing writes over or takes away. Returns where it is.
pub fn put_newer_aside(store: &Path, id: &str, told: Which) -> Result<PathBuf> {
    ensure!(
        newer_in_the_way(store, id) == Some(told),
        "the file that says whose the data of {id} are changed meanwhile: it was left as it is"
    );
    let dir = userdata(store).join(OWNERS);
    for n in 1.. {
        let to = dir.join(format!("{id}@newer-{n}"));
        // A link, then the removal of the old name: `rename` would write over a file that is there.
        match fs::hard_link(dir.join(id), &to) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            r => {
                r.and_then(|()| fs::remove_file(dir.join(id)))
                    .with_context(|| format!("put the owner of {id} aside"))?;
                return Ok(to);
            }
        }
    }
    unreachable!("a free number was found")
}

/// What `sync` came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Synced {
    /// The file says what the pin of the installed app says, and the app names its space.
    Done,
    /// The file is of another owner and the installed app does not continue it: nothing was changed.
    OfAnother,
}

/// Make the file of the owner say what the installed app says (its pin, the floor, the revisions), and make the app name its space: the migration of an app that was
/// installed before these files existed, and what every change of the key or of the floor does after. No file of the app is read, moved or changed. The caller holds
/// the lock of the app. Every step can be done again: the line of the app is written last.
pub fn sync(store: &Path, app_id: &str) -> Result<Synced> {
    let appdir = store.join("apps").join(app_id);
    // A file that is damaged or not given now is not one that says less: its floor or its key would be written beside the data as if the app said so.
    let st = trust::read_known(&appdir)?.context("the app has no trust record")?;
    let current = crate::durable::resolve_link(&appdir.join("current"))?;
    let opened = crate::record::open_verified(&current)?;
    let man = &opened.manifest;
    let space = st.space.clone().unwrap_or_else(|| app_id.to_string());
    // The line has no checksum, and it is the name of a file here.
    ensure!(
        id_of_space(&space) == Some(app_id),
        "the record of the app names data of another app"
    );
    let package = crate::record::signed_hash_of(&current).map(|h| crate::hex(&h))?;
    let mut new = Owner::of_installed(&space, &st, man, &package).context("the app has no pin")?;
    let have = match read(store, &space) {
        Found::Owner(o) => Some(*o),
        Found::None => None,
        Found::Broken => {
            // The file that follows is made from the installed app.
            put_aside(store, &space)?;
            None
        }
        Found::Newer => {
            return Err(crate::coded(
                crate::ErrorCode::E0002,
                "the file of the owner was written by a newer panpak",
            ))
        }
        Found::Unreadable(why) => bail!("the file of the owner cannot be read: {why}"),
    };
    if let Some(old) = &have {
        let same = old.key == new.key && old.recovery == new.recovery;
        // The pin moved since: the installed package carries the chain that says so. While a key is being replaced the pin is still the old one.
        if !same && !(old.is_owner(man) && trust::is_pinned_key(&appdir, man)) {
            return Ok(Synced::OfAnother);
        }
        for k in old.earlier.iter().chain([&old.key]) {
            new.note_earlier(k);
        }
        new.extra = old.extra.clone();
        // What the file knows and the app does not (a store that came back from a backup) stays, but not across the recovery key (`trust::follow_steps`).
        let recovered = old.recovered_by(man);
        if !recovered {
            new.seen_revision = new.seen_revision.max(old.seen_revision);
        }
        if old.floor > new.floor && !recovered {
            new.floor = old.floor;
            new.floor_version = old.floor_version.clone();
            new.waived_floor = old.waived_floor;
        }
    }
    if have.as_ref() != Some(&new) {
        write(store, &new)?;
        crate::failpoint!("owners.written");
    }
    if st.space.as_deref() != Some(space.as_str())
        || (st.floor, st.seen_revision) != (new.floor, new.seen_revision)
    {
        trust::modify(&appdir, |s| {
            s.space = Some(space.clone());
            s.seen_revision = new.seen_revision;
            if s.floor < new.floor {
                s.floor = new.floor;
                s.floor_version = new.floor_version.clone();
                s.waived_floor = new.waived_floor;
            }
        })?;
        crate::failpoint!("owners.named");
    }
    Ok(Synced::Done)
}

/// Whether `sync` has something to do for an installed app: the app does not name its space, or the file does not say what the app says.
pub fn needs_sync(store: &Path, app_id: &str) -> bool {
    let Ok(Some(st)) = trust::read_known(&store.join("apps").join(app_id)) else {
        return false;
    };
    let Some(space) = &st.space else { return true };
    match read(store, space) {
        Found::Owner(o) => {
            st.pin()
                .is_some_and(|p| (p.root, p.recovery) != (o.key.clone(), o.recovery.clone()))
                || (o.floor, o.waived_floor, o.seen_revision)
                    != (st.floor, st.waived_floor, st.seen_revision)
        }
        Found::None | Found::Broken => true,
        Found::Newer | Found::Unreadable(_) => false,
    }
}

/// What the pin of an app would say from its installed version alone.
fn said_by(man: &crate::Manifest) -> trust::State {
    let mut s = trust::State::default();
    if let Some(t) = &man.trust {
        s.roots = t.root.first().cloned().into_iter().collect();
        s.recovery = Some(t.recovery.clone());
    }
    if let Some(r) = &man.release {
        (s.floor, s.seen_revision) = (r.floor, r.revision);
        s.floor_version = (r.floor > 0 && r.floor == r.revision).then(|| man.app.version.clone());
    }
    s
}

/// Before the folder of an installed app goes away (`appdir`, where it is now): what only the store knows is kept beside the data. Trouble is returned after
/// everything that could be done was done, and never stops a removal.
pub fn before_removal(store: &Path, app_id: &str, appdir: &Path) -> Result<()> {
    // The folder may have been moved aside by a removal that was stopped: the record is known by its name.
    let installed = (|| {
        let link = crate::durable::resolve_link(&appdir.join("current")).ok()?;
        let current = store.join("packages").join(link.file_name()?);
        let man = crate::record::open_verified(&current).ok()?.manifest;
        let package = crate::record::signed_hash_of(&current).ok()?;
        (man.app.id == app_id).then(|| (man, crate::hex(&package)))
    })();
    // Without a key record that is whole, what the installed version says of itself: it was signed by the key that was pinned. Nothing of the record itself is copied.
    let known = trust::read_known(appdir).and_then(|s| {
        s.filter(|s| s.pin().is_some())
            .context("the app has no whole record of the author's key")
    });
    let (st, trouble) = match (known, &installed) {
        (Ok(st), _) => (st, None),
        (Err(e), Some((man, _))) => (said_by(man), Some(e)),
        (Err(e), None) => return Err(e),
    };
    let mine = installed
        .as_ref()
        .and_then(|(man, package)| Owner::of_installed(app_id, &st, man, package));
    // The record of an app whose removal was stopped may be gone: its trust record is enough for the key and the floor.
    let mine = match (mine, st.pin()) {
        (Some(o), _) => o,
        (None, Some(pin)) => {
            let mut o = Owner {
                space: app_id.into(),
                id: app_id.into(),
                key: pin.root,
                recovery: pin.recovery,
                ..Owner::default()
            };
            o.take_floor(&st);
            o
        }
        (None, None) => bail!("the app has no pin"),
    };
    // The floor holds for the installed package also when the data are of another owner.
    let floor = keep_floor(store, &mine);
    let here = appdir == store.join("apps").join(app_id);
    let synced = match trouble {
        Some(e) => Err(e),
        None if here => sync(store, app_id).map(|_| ()),
        None => Ok(()),
    };
    // Whatever went wrong above: a file of a key that this app does not have (`sync` followed the chain, when there is one) must not stay. An older panpak put the app where
    // the data of another one were, and it has used them: from here on they are of neither for sure, and an install asks.
    let mut others = Ok(false);
    match read(store, app_id) {
        Found::Owner(o) if o.key != mine.key => {
            others = keep_floor(store, &o);
            put_aside(store, app_id)?;
        }
        // `sync` writes it, but not for a version that cannot be read: the key and the floor are known all the same.
        Found::None if !here || synced.is_err() => write(store, &mine)?,
        _ => {}
    }
    synced.and(floor).and(others).map(|_| ())
}

/// After the data of `app_id` were deleted: with no app installed, nobody owns anything any more.
pub fn after_data_deleted(store: &Path, app_id: &str) -> Result<()> {
    if installed(store, app_id) {
        return Ok(());
    }
    hand_over(store, app_id)?;
    forget(store, app_id)
}

/// What stands between an installed app and the file of the owner of its data, for `doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The file is there and the app names it, or there is nothing to say.
    Good,
    /// Not written yet, with how often it was tried.
    Waiting(u64),
    /// The data are of another owner (an older panpak installed the app where they were).
    OfAnother,
    Damaged,
    /// Written by a newer panpak: this one neither uses nor changes it.
    Newer,
    /// The file or the folder cannot be read or written, or the disk is full.
    Blocked(String),
}

pub fn state(store: &Path, app_id: &str) -> State {
    // The trouble of the key record is said by itself (`list`, `doctor`).
    let Ok(Some(st)) = trust::read_known(&store.join("apps").join(app_id)) else {
        return State::Good;
    };
    let space = st.space.as_deref().unwrap_or(app_id);
    let blocked = || no_room(&userdata(store)).map(State::Blocked);
    match read(store, space) {
        Found::Broken => State::Damaged,
        Found::Unreadable(why) => State::Blocked(why),
        Found::Newer => State::Newer,
        Found::Owner(_) if !needs_sync(store, app_id) => State::Good,
        Found::Owner(o)
            if st.space.is_none()
                && st
                    .pin()
                    .is_some_and(|p| p.root != o.key || p.recovery != o.recovery) =>
        {
            blocked().unwrap_or(State::OfAnother)
        }
        // Of a version that cannot be read (damaged, of a newer panpak) that is what is said, by itself: nothing can be written before it is put right.
        _ if !readable(store, app_id) => State::Good,
        _ => blocked().unwrap_or_else(|| State::Waiting(failures(store, app_id))),
    }
}

fn readable(store: &Path, app_id: &str) -> bool {
    crate::durable::resolve_link(&store.join("apps").join(app_id).join("current"))
        .is_ok_and(|r| matches!(crate::record::look(&r), crate::record::Look::Readable(_)))
}

/// Why nothing can be written in `dir`, or in the folder of the files of the owners in it. Nothing is written to find out.
fn no_room(dir: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    for d in [dir.to_path_buf(), dir.join(OWNERS)] {
        let Ok(c) = std::ffi::CString::new(d.as_os_str().as_bytes()) else {
            continue;
        };
        // SAFETY: access(2) and statvfs(3) read a path that ends in NUL and write in `v`, which is of this frame.
        unsafe {
            if libc::access(c.as_ptr(), libc::F_OK) != 0 {
                continue;
            }
            if libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) != 0 {
                return Some(format!(
                    "{}: {}",
                    d.display(),
                    std::io::Error::last_os_error()
                ));
            }
            let mut v: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(c.as_ptr(), &mut v) == 0 && v.f_bavail == 0 {
                return Some(std::io::Error::from_raw_os_error(libc::ENOSPC).to_string());
            }
        }
    }
    None
}

/// How often the file of an app could not be written, in the folder of the app (`owner-failed`): `doctor` speaks from the second time on, and a start stops trying
/// after `TRIES` (a command that changes the installation goes on).
const FAILED: &str = "owner-failed";
pub const TRIES: u64 = 5;

pub fn failures(store: &Path, app_id: &str) -> u64 {
    fs::read_to_string(store.join("apps").join(app_id).join(FAILED))
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0)
}

/// `sync` for the end of a command or of a start: never an error for the caller. The lock of the app is not waited for; what did not end well is counted.
pub fn sync_quietly(store: &Path, app_id: &str) {
    let Ok(_lock) = crate::applock::lock_for(store, app_id, std::time::Duration::ZERO) else {
        return;
    };
    let appdir = store.join("apps").join(app_id);
    if !appdir.join(trust::FILE).exists() {
        return;
    }
    let count = appdir.join(FAILED);
    let done = sync(store, app_id);
    if matches!(done, Ok(Synced::Done)) {
        let _ = fs::remove_file(count);
        return;
    }
    if crate::debug_enabled() {
        eprintln!("panpak: the owner of the data of {app_id}: {done:?}");
    }
    if !readable(store, app_id) {
        return;
    }
    let n = failures(store, app_id) + 1;
    let _ = crate::durable::write_file(&count, format!("{n}\n").as_bytes(), 0o600);
}

/// Whether a private home holds a file (the empty folders that a start makes do not count). An error while looking counts as "yes".
pub fn has_files(root: &Path) -> bool {
    fn look(d: &Path, left: &mut u32) -> std::io::Result<bool> {
        for e in fs::read_dir(d)? {
            let e = e?;
            if *left == 0 || !e.file_type()?.is_dir() {
                return Ok(true);
            }
            *left -= 1;
            if look(&e.path(), left)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    match look(root, &mut 2000) {
        Ok(v) => v,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// The floors that outlive the data

/// The file of the floors of an id: named by a hash, so that a list of the folder does not name the apps that were removed (a known id can be looked up).
fn floors_file(store: &Path, id: &str) -> PathBuf {
    let h = blake3::derive_key(
        "panpak 2026-12-22 floors: the file of an app id",
        id.as_bytes(),
    );
    userdata(store).join(FLOORS).join(crate::hex(&h[..16]))
}

fn floor_line(id: &str, key: &str) -> String {
    let h = blake3::derive_key(
        "panpak 2026-12-22 floors: an app id and a key",
        format!("{id}\0{key}").as_bytes(),
    );
    crate::hex(&h[..16])
}

/// A warning that was kept: the floor of a key of an id, and the floor that the person set aside. In the file, `<hash>=<floor>,<floor set aside>`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    pub floor: u64,
    pub waived: u64,
}

/// The lines of the file, sealed like the file of an owner. A file that does not pass is an error, never "no floor".
fn floors(store: &Path, id: &str) -> Result<Vec<(String, Kept)>> {
    let path = floors_file(store, id);
    let Some(b) = small_file(&path).with_context(|| format!("read {}", path.display()))? else {
        return Ok(Vec::new());
    };
    let broken = || {
        crate::coded(
            crate::ErrorCode::E4003,
            format!("Panpak kept a warning of the author about versions of {id}, and the file is damaged: which versions is not known. To install any version: panpak allow-unsafe-versions {id}"),
        )
    };
    if trust::format_of(&b, FORMAT) == trust::FormatLine::Newer {
        return Err(crate::coded(
            crate::ErrorCode::E0002,
            format!("the warnings of the author about versions of {id} were kept by a newer Panpak: update Panpak"),
        ));
    }
    let text = String::from_utf8(b).map_err(|_| broken())?;
    let (body, last) = text.split_at(text.rfind("check=").ok_or_else(broken)?);
    if last != format!("check={}\n", seal(body)) {
        return Err(broken());
    }
    body.lines()
        .filter(|l| !l.starts_with("format="))
        .map(|l| {
            let (h, v) = l.split_once('=')?;
            let (floor, waived) = v.split_once(',')?;
            Some((
                h.to_string(),
                Kept {
                    floor: floor.parse().ok()?,
                    waived: waived.parse().ok()?,
                },
            ))
        })
        .collect::<Option<_>>()
        .ok_or_else(broken)
}

fn write_floors(store: &Path, id: &str, lines: &[(String, Kept)]) -> Result<()> {
    let path = floors_file(store, id);
    let dir = path.parent().context("no folder")?;
    own_dir(dir, true).with_context(|| format!("{}", dir.display()))?;
    let mut text = format!("format={FORMAT}\n");
    for (h, k) in lines {
        text.push_str(&format!("{h}={},{}\n", k.floor, k.waived));
    }
    text.push_str(&format!("check={}\n", seal(&text)));
    crate::durable::write_file(&path, text.as_bytes(), 0o600)
}

/// Keep the floor of an app that is removed, for each key of its owner: with its data deleted this is all that is left, and with the data kept it is a second
/// copy for the day when the file of the owner is damaged. Nothing is written for an app whose author never gave a floor, which is almost every app.
pub fn keep_floor(store: &Path, o: &Owner) -> Result<bool> {
    if o.floor == 0 {
        return Ok(false);
    }
    // A damaged file stays as it is: what it held is not known, and a new one would say that nothing else was held.
    let mut lines = floors(store, &o.id)?;
    for k in o.earlier.iter().chain([&o.key]) {
        let h = floor_line(&o.id, k);
        let new = Kept {
            floor: o.floor,
            waived: o.waived_floor,
        };
        match lines.iter_mut().find(|(x, _)| *x == h) {
            // A lower floor than the one that was kept says nothing new; the same one comes with the last word of the person.
            Some((_, v)) if o.floor >= v.floor => *v = new,
            Some(_) => {}
            None => lines.push((h, new)),
        }
    }
    write_floors(store, &o.id, &lines)?;
    Ok(true)
}

/// The warning that was kept for `id` and `key` when the app was removed.
pub fn kept(store: &Path, id: &str, key: &str) -> Result<Kept> {
    let h = floor_line(id, key);
    Ok(floors(store, id)?
        .into_iter()
        .find(|(x, _)| *x == h)
        .map(|(_, v)| v)
        .unwrap_or_default())
}

/// Whether a kept warning holds for `id`, under any key. One that cannot be read counts.
pub fn any_kept_holds(store: &Path, id: &str) -> bool {
    floors(store, id).map_or(true, |l| {
        l.iter().any(|(_, k)| effective(k.floor, k.waived) > 0)
    })
}

/// Whether `waive_kept` can do its work: asked before anything else is changed for the same word of the person.
pub fn can_waive_kept(store: &Path, id: &str) -> Result<()> {
    match floors(store, id) {
        Err(e) if crate::code_of(&e, crate::ErrorCode::E2000) != crate::ErrorCode::E4003 => Err(e),
        _ => Ok(()),
    }
}

/// Set aside every warning that was kept for `id`, as it is now. A file that was read and is damaged goes: which warning it held is not known, and the person was told so.
pub fn waive_kept(store: &Path, id: &str) -> Result<()> {
    match floors(store, id) {
        Ok(l) if l.is_empty() => Ok(()),
        Ok(mut l) => {
            for (_, k) in &mut l {
                k.waived = k.floor;
            }
            write_floors(store, id, &l)
        }
        Err(e) if crate::code_of(&e, crate::ErrorCode::E2000) == crate::ErrorCode::E4003 => {
            fs::remove_file(floors_file(store, id)).context("forget the damaged warning")
        }
        // Not read now, or of a newer panpak: not damaged.
        Err(e) => Err(e),
    }
}

/// The floor for the package of `man` when its app is not installed: of the owner of the data, when the package is signed by one of its keys or continues it, or
/// kept at a removal for its key or for one of its past.
pub fn floor_without_app(store: &Path, man: &Manifest) -> Result<u64> {
    floor_from(store, man, read(store, &man.app.id))
}

fn floor_from(store: &Path, man: &Manifest, found: Found) -> Result<u64> {
    let key = man.trust.as_ref().and_then(|t| t.root.first());
    let key = key.map_or("", |k| k.trim());
    let floor = match found {
        Found::Owner(o) => match o.warnings_for(man) {
            Some(o) => effective(o.floor, o.waived_floor),
            None => o.floor_for(key),
        },
        _ => 0,
    };
    let k = kept_for(store, man)?;
    Ok(floor.max(effective(k.floor, k.waived)))
}

/// The floor for a package file started by itself. A file of the owner that is damaged, cannot be read or is of a newer panpak may hold a warning of the author: an
/// error, never "no floor".
pub fn floor_for_a_file(store: &Path, man: &Manifest) -> Result<u64> {
    let found = read(store, &man.app.id);
    ensure!(
        matches!(found, Found::Owner(_) | Found::None),
        "whose the data are is not known"
    );
    floor_from(store, man, found)
}

/// The highest warning that was kept at a removal for the key of the package of `man` or for one of its past.
pub fn kept_for(store: &Path, man: &Manifest) -> Result<Kept> {
    let key = man.trust.as_ref().and_then(|t| t.root.first());
    let mut out = Kept::default();
    for k in signed_past(man, true).iter().chain(key) {
        let k = kept(store, &man.app.id, k.trim())?;
        if k.floor > out.floor {
            out = k;
        }
    }
    Ok(out)
}

/// What a package finds when it enters where no app is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Data {
    /// No data of this id.
    None,
    /// The data are of the owner of the package.
    Same,
    /// There are data, and nothing says that they are of this package: a person decides.
    Unproven,
}

/// Why nobody knows now whose the data of `id` are: the file cannot be read, or is of a newer panpak.
pub fn not_known_now(id: &str, found: &Found) -> Option<anyhow::Error> {
    let why = match found {
        Found::Newer => format!("the data of {id} were last used by a newer Panpak, or the file that says so is damaged: update Panpak, then install the app again. If Panpak is up to date already: `panpak data clear {id}` asks, deletes the data and puts the file aside. Nothing was changed"),
        Found::Unreadable(why) => format!("Panpak cannot read whose data {id} left on this computer ({why}). Nothing was changed"),
        _ => return None,
    };
    Some(crate::coded(crate::ErrorCode::E2013, why))
}

/// Whose data a package of `man` would open. An error when that cannot be known now, also with no data there: the file would stay, and name the owner before over the data
/// that this package writes.
pub fn data_for(store: &Path, man: &Manifest) -> Result<Data> {
    let id = &man.app.id;
    // The home and the cache: both would be opened.
    let data = has_files(&userdata(store).join(id))
        || crate::app_dirs(id).is_ok_and(|d| has_files(&d.cache));
    let found = read(store, id);
    if let Some(e) = not_known_now(id, &found) {
        return Err(e);
    }
    Ok(match found {
        _ if !data => Data::None,
        Found::Owner(o) if o.is_owner(man) => Data::Same,
        _ => Data::Unproven,
    })
}

/// The package of `man` becomes the owner of the data (there were none, or the person gave them to it): the file of the owner before goes, its floor is kept.
pub fn hand_over(store: &Path, id: &str) -> Result<()> {
    if let Found::Owner(o) = read(store, id) {
        keep_floor(store, &o)?;
        forget(store, id)?;
    }
    Ok(())
}

/// The first start of a package file of an app that is not installed: with no data and no file of an owner, the package is the owner of what it will write.
pub fn first_use(store: &Path, man: &Manifest, package: &str) -> Result<()> {
    let id = &man.app.id;
    // Under the lock of the app, so that an install that is giving the data to its package is not crossed. It is not waited for: with no file an install asks.
    let Ok(_lock) = crate::applock::lock_for(store, id, std::time::Duration::ZERO) else {
        return Ok(());
    };
    if store.join("apps").join(id).join(trust::FILE).exists()
        || !matches!(read(store, id), Found::None)
        || data_for(store, man)? != Data::None
    {
        return Ok(());
    }
    let t = trust::require(man)?;
    let mut st = trust::State::default();
    st.roots = t.root.clone();
    st.recovery = Some(t.recovery.clone());
    if let Some(r) = &man.release {
        (st.floor, st.seen_revision) = (r.floor, r.revision);
    }
    match Owner::of_installed(id, &st, man, package) {
        Some(o) => write(store, &o),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "org.example.owned";

    fn store(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-owners-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(userdata(&d).join(ID).join(".config")).unwrap();
        d
    }

    fn key(n: u8) -> String {
        let k = ed25519_dalek::SigningKey::from_bytes(&[n; 32]);
        format!("ed25519:{}", crate::hex(k.verifying_key().as_bytes()))
    }

    fn owner(n: u8) -> Owner {
        Owner {
            space: ID.into(),
            id: ID.into(),
            key: key(n),
            recovery: format!("blake3:{}", "ab".repeat(32)),
            ..Owner::default()
        }
    }

    fn file(s: &Path) -> PathBuf {
        userdata(s).join(OWNERS).join(ID)
    }

    #[test]
    fn what_is_written_is_read_back_and_unknown_lines_stay() {
        let s = store("round");
        let mut o = owner(1);
        o.earlier = vec![key(2), key(3)];
        (o.floor, o.waived_floor, o.seen_revision) = (12, 4, 14);
        o.floor_version = Some("3.7.5".into());
        o.package = Some("cd".repeat(32));
        o.converted = true;
        o.extra = vec!["later=1".into()];
        write(&s, &o).unwrap();
        let Found::Owner(got) = read(&s, ID) else {
            panic!("not read")
        };
        assert_eq!(*got, o);
        assert_eq!(fs::metadata(file(&s)).unwrap().mode() & 0o777, 0o600);
        // A second space of the same id has a file of its own.
        let mut second = owner(4);
        second.space = format!("{ID}@0123456789abcdef");
        write(&s, &second).unwrap();
        assert!(matches!(read(&s, &second.space), Found::Owner(o) if o.key == key(4)));
        assert!(matches!(read(&s, ID), Found::Owner(o) if o.key == key(1)));
        fs::remove_dir_all(&s).unwrap();
    }

    #[test]
    fn a_file_that_was_cut_changed_copied_or_replaced_is_never_an_owner() {
        let s = store("broken");
        let good = {
            let mut o = owner(1);
            o.floor = 9;
            o.render()
        };
        write(&s, &owner(1)).unwrap();
        let mut cases: Vec<Vec<u8>> = (0..good.len())
            .map(|n| good.as_bytes()[..n].to_vec())
            .collect();
        cases.push(good.replace("floor=9", "floor=0").into_bytes());
        cases.push(good.replace(&key(1), &key(2)).into_bytes());
        cases.push(format!("{good}floor=0\n").into_bytes());
        cases.push(format!("{good}{good}").into_bytes());
        cases.push(vec![0; 4096]);
        cases.push(vec![b'a'; MAX as usize + 10]);
        // The file of another space, whole.
        let mut other = owner(1);
        other.space = format!("{ID}@0123456789abcdef");
        cases.push(other.render().into_bytes());
        for c in cases {
            fs::write(file(&s), &c).unwrap();
            assert!(
                matches!(read(&s, ID), Found::Broken),
                "taken for good: {:?}",
                String::from_utf8_lossy(&c[..c.len().min(300)])
            );
        }
        // A key or a commitment of a later type, in a file that is whole.
        for (k, r) in [
            (key(1).replace("ed25519", "ed448"), owner(1).recovery),
            (key(1), owner(1).recovery.replace("blake3", "blake4")),
        ] {
            let mut o = owner(1);
            (o.key, o.recovery) = (k, r);
            fs::write(file(&s), o.render()).unwrap();
            assert!(matches!(read(&s, ID), Found::Newer));
        }
        // A newer format may be sealed in another way, be longer, or not be text.
        let newer = good.replace("format=1", "format=2").into_bytes();
        let far = good.replace("format=1", "format=99999999999999999999999");
        let mut binary = newer.clone();
        binary.extend([0xff, 0xfe]);
        let mut long = newer.clone();
        long.resize(MAX as usize + 10, b'a');
        for c in [far.into_bytes(), binary, long, newer] {
            fs::write(file(&s), c).unwrap();
            assert!(matches!(read(&s, ID), Found::Newer));
        }
        // A link is not followed, wherever it points.
        let real = s.join("elsewhere");
        fs::write(&real, &good).unwrap();
        fs::remove_file(file(&s)).unwrap();
        std::os::unix::fs::symlink(&real, file(&s)).unwrap();
        assert!(matches!(read(&s, ID), Found::Unreadable(_)));
        fs::remove_file(file(&s)).unwrap();
        fs::create_dir(file(&s)).unwrap();
        assert!(!matches!(read(&s, ID), Found::Owner(_) | Found::None));
        fs::remove_dir(file(&s)).unwrap();
        assert!(matches!(read(&s, ID), Found::None));
        fs::remove_dir(userdata(&s).join(OWNERS)).unwrap();
        std::os::unix::fs::symlink(&s, userdata(&s).join(OWNERS)).unwrap();
        assert!(matches!(read(&s, ID), Found::Unreadable(_)));
        fs::remove_dir_all(&s).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_deleted_and_only_the_one_that_was_shown_is_put_aside() {
        let s = store("kept-whole");
        let newer = owner(1).render().replace("format=1", "format=2");
        write(&s, &owner(1)).unwrap();
        // A link in the place of the file, and one in the place of the folder: neither is followed, and nothing is deleted.
        let real = s.join("elsewhere");
        fs::write(&real, &newer).unwrap();
        fs::remove_file(file(&s)).unwrap();
        std::os::unix::fs::symlink(&real, file(&s)).unwrap();
        assert!(after_data_deleted(&s, ID).is_err());
        assert!(fs::symlink_metadata(file(&s)).is_ok() && real.exists());
        let dir = userdata(&s).join(OWNERS);
        let away = s.join("away");
        fs::remove_file(file(&s)).unwrap();
        fs::rename(&dir, &away).unwrap();
        fs::write(away.join(ID), &newer).unwrap();
        std::os::unix::fs::symlink(&away, &dir).unwrap();
        assert!(after_data_deleted(&s, ID).is_err() && away.join(ID).exists());
        assert_eq!(newer_in_the_way(&s, ID), None);
        fs::remove_file(&dir).unwrap();
        fs::rename(&away, &dir).unwrap();
        // The same bytes written again are another file: the person was not told about it.
        let told = newer_in_the_way(&s, ID).unwrap();
        crate::durable::write_file(&file(&s), newer.as_bytes(), 0o600).unwrap();
        assert!(put_newer_aside(&s, ID, told).is_err() && file(&s).exists());
        after_data_deleted(&s, ID).unwrap();
        assert_eq!(fs::read_to_string(file(&s)).unwrap(), newer);
        // With an app installed, or with a folder of the app that says nothing, the file is not in the way of anything.
        let app = s.join("apps").join(ID);
        fs::create_dir_all(&app).unwrap();
        std::os::unix::fs::symlink("../../packages/gone.rec", app.join("current")).unwrap();
        assert_eq!(newer_in_the_way(&s, ID), None);
        fs::remove_file(app.join("current")).unwrap();
        let told = newer_in_the_way(&s, ID).unwrap();
        let to = put_newer_aside(&s, ID, told).unwrap();
        assert_eq!(fs::read_to_string(to).unwrap(), newer);
        assert!(matches!(read(&s, ID), Found::None));
        fs::remove_dir_all(&s).unwrap();
    }

    #[test]
    fn the_name_of_a_space_is_an_id_or_an_id_and_sixteen_hex_digits() {
        assert_eq!(id_of_space(ID), Some(ID));
        assert_eq!(id_of_space(&format!("{ID}@0123456789abcdef")), Some(ID));
        for bad in [
            "",
            "one",
            "../x.y",
            ".owners",
            "org.example.owned@",
            "org.example.owned@0123456789abcde",
            "org.example.owned@0123456789ABCDEF",
            "org.example.owned@0123456789abcdef@0123456789abcdef",
            "@0123456789abcdef",
        ] {
            assert_eq!(id_of_space(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_floor_outlives_the_data_for_every_key_of_the_owner_and_for_no_other() {
        let s = store("floors");
        let mut o = owner(1);
        o.earlier = vec![key(2)];
        assert!(!keep_floor(&s, &o).unwrap(), "no floor, nothing kept");
        assert!(!userdata(&s).join(FLOORS).exists());
        o.floor = 7;
        assert!(keep_floor(&s, &o).unwrap());
        let floor = |s: &Path, k: u8| {
            let k = kept(s, ID, &key(k)).unwrap();
            effective(k.floor, k.waived)
        };
        assert_eq!((floor(&s, 1), floor(&s, 2), floor(&s, 3)), (7, 7, 0));
        assert_eq!(
            kept(&s, "org.example.other", &key(1)).unwrap(),
            Kept::default()
        );
        // It only grows. One that was set aside is kept as such, so that seeing it again is not news.
        o.floor = 5;
        keep_floor(&s, &o).unwrap();
        assert_eq!(floor(&s, 1), 7);
        waive_kept(&s, ID).unwrap();
        assert_eq!((floor(&s, 1), floor(&s, 2)), (0, 0));
        assert_eq!(
            kept(&s, ID, &key(1)).unwrap(),
            Kept {
                floor: 7,
                waived: 7
            }
        );
        assert!(!any_kept_holds(&s, ID));
        o.floor = 9;
        keep_floor(&s, &o).unwrap();
        assert_eq!(floor(&s, 1), 9);
        // Neither the id nor a key can be read in the folder.
        let f = floors_file(&s, ID);
        let text = fs::read_to_string(&f).unwrap();
        assert!(!text.contains("example") && !text.contains(&key(1)[8..24]));
        assert!(!f.to_string_lossy().contains("owned/"));
        // One of a newer panpak is neither used nor taken away.
        let newer = text.replace("format=1", "format=2");
        fs::write(&f, &newer).unwrap();
        let e = kept(&s, ID, &key(1)).unwrap_err();
        assert_eq!(
            crate::code_of(&e, crate::ErrorCode::E2000),
            crate::ErrorCode::E0002
        );
        assert!(waive_kept(&s, ID).is_err() && keep_floor(&s, &o).is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), newer);
        // A damaged file is an error that names the way out, never "no floor".
        fs::write(&f, text.replace("=9,", "=1,")).unwrap();
        let e = kept(&s, ID, &key(1)).unwrap_err();
        assert!(e.to_string().contains("allow-unsafe-versions"), "{e}");
        assert!(any_kept_holds(&s, ID));
        waive_kept(&s, ID).unwrap();
        assert_eq!(floor(&s, 1), 0);
        fs::remove_dir_all(&s).unwrap();
    }

    #[test]
    fn a_floor_that_was_set_aside_holds_again_when_it_is_higher() {
        assert_eq!(effective(5, 0), 5);
        assert_eq!(effective(5, 5), 0);
        assert_eq!(effective(5, 9), 0);
        assert_eq!(effective(6, 5), 6);
    }

    #[test]
    fn the_empty_folders_of_a_start_are_no_data() {
        let s = store("files");
        let root = userdata(&s).join(ID);
        assert!(!has_files(&root));
        assert!(!has_files(&s.join("nothing")));
        fs::write(root.join(".config/a"), "x").unwrap();
        assert!(has_files(&root));
        fs::remove_dir_all(&s).unwrap();
    }

    #[test]
    fn a_succession_carries_the_data_forward_only_and_the_recovery_key_drops_the_floor() {
        use ed25519_dalek::{Signer, SigningKey};
        let sk = |n: u8| SigningKey::from_bytes(&[n; 32]);
        let rec = |n: u8| trust::commitment_of(&sk(n).verifying_key());
        let step = |by: &str, signer: u8, to: u8, new_rec: u8| {
            let msg = trust::succession_message(
                ID,
                by == "recovery",
                &sk(signer).verifying_key(),
                &sk(to).verifying_key(),
                blake3::hash(sk(new_rec).verifying_key().as_bytes()).as_bytes(),
            );
            trust::Step {
                by: by.into(),
                from: key(signer),
                to: key(to),
                recovery: rec(new_rec),
                sig: crate::hex(&sk(signer).sign(&msg).to_bytes()),
            }
        };
        let man = |root: u8, r: u8, chain: Vec<trust::Step>| {
            let mut m: Manifest = toml::from_str(&format!(
                "[app]\nid=\"{ID}\"\nname=\"T\"\nversion=\"1\"\nentry=\"x\"\n"
            ))
            .unwrap();
            m.trust = Some(trust::Trust {
                root: vec![key(root)],
                threshold: 1,
                recovery: rec(r),
                domain: None,
                chain,
            });
            m
        };
        // The author: key 1, recovery key 9. A thief of key 1 makes key 2 the root; the author takes the app back with key 9: key 3, recovery key 8.
        let mut o = owner(1);
        o.recovery = rec(9);
        let stolen = man(2, 9, vec![step("root", 1, 2, 9)]);
        let back = man(3, 8, vec![step("root", 1, 2, 9), step("recovery", 9, 3, 8)]);
        assert!(o.is_owner(&man(1, 9, vec![])) && o.is_owner(&stolen) && o.is_owner(&back));
        assert!(!o.recovered_by(&stolen) && o.recovered_by(&back));
        assert!(
            !o.is_owner(&man(4, 9, vec![])),
            "another key with no succession"
        );
        let mut other = man(1, 9, vec![]);
        other.app.id = "org.example.other".into();
        assert!(!o.is_owner(&other), "another id");
        // Once the data are of key 3, neither the key of the author before it nor that of the thief has them.
        let mut st = trust::State::default();
        st.roots = vec![key(3)];
        st.recovery = Some(rec(8));
        st.floor = 4;
        let now = Owner::of_installed(ID, &st, &back, "").unwrap();
        assert!(!now.is_owner(&man(1, 9, vec![])) && !now.is_owner(&stolen));
        assert_eq!(now.earlier, [key(1)], "key 2 signed nothing itself");
        assert_eq!((now.floor_for(&key(1)), now.floor_for(&key(5))), (4, 0));
        // A package that names the key of somebody else as its own past, with a signature that is not of that key, does not get it.
        let mut forged = step("root", 1, 5, 9);
        forged.sig = step("root", 6, 5, 9).sig;
        st.roots = vec![key(5)];
        st.recovery = Some(rec(9));
        let liar = Owner::of_installed(ID, &st, &man(5, 9, vec![forged]), "").unwrap();
        assert!(liar.earlier.is_empty(), "{:?}", liar.earlier);
        // Nor does one that hands itself to that key, which signed nothing, and leaves it again with the recovery key: the chain is in order, the claim is not.
        let detour = man(5, 8, vec![step("root", 6, 1, 9), step("recovery", 9, 5, 8)]);
        st.recovery = Some(rec(8));
        let liar = Owner::of_installed(ID, &st, &detour, "").unwrap();
        assert_eq!(liar.earlier, [key(6)]);
        assert!(!liar.knows(&key(1)) && liar.floor_for(&key(1)) == 0);
        // What binds a package of its own past stops at the recovery key.
        assert_eq!(signed_past(&stolen, true), [key(1)]);
        assert!(signed_past(&back, true).is_empty() && signed_past(&back, false) == [key(1)]);
    }

    #[test]
    fn the_file_of_another_owner_never_outlives_the_removal_of_the_app_that_used_its_data() {
        // An app of key 2 over data of key 1, as an older panpak leaves it, removed while something else is wrong: its record is gone, the kept warnings are damaged, or the
        // removal was stopped and its folder waits in removing/.
        for (name, at, damaged) in [
            ("plain", "apps/org.example.owned", false),
            ("damaged", "apps/org.example.owned", true),
            ("stopped", "removing/org.example.owned.1/app", false),
            ("stopped-damaged", "removing/org.example.owned.1/app", true),
        ] {
            let s = store(name);
            let mut o = owner(1);
            o.floor = 5;
            write(&s, &o).unwrap();
            if damaged {
                keep_floor(&s, &o).unwrap();
                fs::write(floors_file(&s, ID), "x").unwrap();
            }
            let appdir = s.join(at);
            fs::create_dir_all(&appdir).unwrap();
            trust::modify(&appdir, |t| {
                t.roots = vec![key(2)];
                t.recovery = Some(owner(1).recovery);
                t.floor = 3;
            })
            .unwrap();
            let _ = before_removal(&s, ID, &appdir);
            assert!(
                matches!(read(&s, ID), Found::None),
                "{name}: the data are still said to be of key 1"
            );
            if damaged {
                assert!(kept(&s, ID, &key(1)).is_err(), "{name}: written over");
            } else {
                assert_eq!(kept(&s, ID, &key(1)).unwrap().floor, 5, "{name}");
                assert_eq!(kept(&s, ID, &key(2)).unwrap().floor, 3, "{name}");
            }
            // The app whose data they are keeps its file.
            write(&s, &o).unwrap();
            trust::modify(&appdir, |t| t.roots = vec![key(1)]).unwrap();
            let _ = before_removal(&s, ID, &appdir);
            assert!(
                matches!(read(&s, ID), Found::Owner(o) if o.key == key(1)),
                "{name}"
            );
            fs::remove_dir_all(&s).unwrap();
        }
    }
}
