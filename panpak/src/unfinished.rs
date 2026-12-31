// SPDX-License-Identifier: MIT OR Apache-2.0
//! A first install that does not end leaves no app. The folder of the app is made with the file `unfinished` in it, which goes when the version is in its place
//! (`current`). The file without a version: an install that was refused, or stopped half way. It is no app for `list`, and the collection takes it away. What the author
//! said of the versions with a serious problem is kept, as when an app is removed with its data (PANPAK-FORMAT.md §6.11).
use anyhow::{ensure, Result};
use panpak_core::{ensure_code, owners, space::Space, ErrorCode};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// It has a line `space=<name>` for each place that the install made for the data, else it is empty.
const MARK: &str = "unfinished";

fn there(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Whether `p` itself is a folder, and not a link to one: nothing is written or deleted through a link, because what it leads to is not of the store.
pub fn is_folder(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// An install goes only into a folder of the store.
pub fn refuse_link(appdir: &Path) -> Result<()> {
    ensure_code!(
        !there(appdir) || is_folder(appdir),
        ErrorCode::E2000,
        "{} is not a folder (a link is not followed): nothing was installed. Put the folder itself there and install again",
        appdir.display()
    );
    Ok(())
}

/// Whether the folder of an app is of a first install that did not end: it has the file, or nothing else yet. With a link in it, whatever its name, there is or was an app: a
/// later Panpak may keep a version by one. A folder that cannot be read is none of these.
pub fn is(appdir: &Path) -> bool {
    if !is_folder(appdir) {
        return false;
    }
    let Ok(folder) = fs::read_dir(appdir) else {
        return false;
    };
    let (mut marked, mut other) = (false, false);
    for e in folder {
        let Ok((name, kind)) = e.and_then(|e| Ok((e.file_name(), e.file_type()?))) else {
            return false;
        };
        // (What a stop left of `current` while it was made, `durable::replace_symlink`, leads nowhere yet.)
        let half_made = name.to_string_lossy().starts_with("current.tmp");
        if name == "current" || kind.is_symlink() && !half_made {
            return false;
        }
        marked |= name == MARK && kind.is_file();
        // A stop while the file is written leaves its temporary name (`durable::write_file`).
        other |= !(kind.is_file() && name.to_string_lossy().starts_with(MARK));
    }
    marked || !other
}

/// Takes away a mark that a stop left beside an installed version: later it would say of a damaged app that it never was one. The caller holds the lock of the app.
pub fn forget_old_mark(appdir: &Path) -> Result<()> {
    let mark = appdir.join(MARK);
    let file = fs::symlink_metadata(&mark).is_ok_and(|m| m.is_file());
    if file && is_folder(appdir) && !is(appdir) {
        fs::remove_file(mark)?;
        panpak_core::durable::fsync_dir(appdir)?;
    }
    Ok(())
}

/// A first install at work: dropped before `done`, it takes away what it made. The caller holds the lock of the app.
pub struct Install {
    store: PathBuf,
    appdir: PathBuf,
    /// The record of the package, when this install wrote it.
    pub record: Option<PathBuf>,
}

impl Install {
    /// Makes the folder of the app. `None` when it is there already: what is in it is of an installed app, whole or not.
    pub fn begin(store: &Path, appdir: &Path) -> Result<Option<Install>> {
        refuse_link(appdir)?;
        let new = !there(appdir);
        fs::create_dir_all(appdir)?;
        if !new && !is(appdir) {
            forget_old_mark(appdir)?;
            return Ok(None);
        }
        let install = Install {
            store: store.into(),
            appdir: appdir.into(),
            record: None,
        };
        if !there(&appdir.join(MARK)) {
            panpak_core::durable::write_file(&appdir.join(MARK), b"", 0o644)?;
        }
        Ok(Some(install))
    }

    /// The install made this place for the data of the app, which has none yet.
    pub fn made(&self, space: &Space) -> Result<()> {
        let mark = self.appdir.join(MARK);
        // An install before this one, stopped too, may have made another one.
        let mut text = fs::read_to_string(&mark).unwrap_or_default();
        text.push_str(&format!("space={}\n", space.name()));
        panpak_core::durable::write_file(&mark, text.as_bytes(), 0o644)
    }

    /// The version is in its place.
    pub fn done(self) -> Result<()> {
        forget_old_mark(&self.appdir)
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        if !is(&self.appdir) {
            return;
        }
        if let Some(r) = &self.record {
            let _ = fs::remove_file(r);
        }
        if let Err(e) = take_away(&self.store, &self.appdir) {
            eprintln!(
                "panpak: {} was left there: {}",
                self.appdir.display(),
                panpak_core::err_text(&e)
            );
        }
    }
}

/// Takes away the folder of a first install that did not end, and the note on whose the data would have been. Data that are there stay, with their note. The caller holds the
/// lock of the app.
pub fn take_away(store: &Path, appdir: &Path) -> Result<()> {
    // Looked at here too, whatever the caller saw.
    ensure!(
        is(appdir),
        "{} is not of an install that did not end",
        appdir.display()
    );
    let id = appdir.file_name().unwrap_or_default().to_string_lossy();
    // With the key pinned, the floor of the author is known: it is kept first, and when it cannot be the folder stays.
    owners::before_unfinished(store, &id, appdir)?;
    let mut made = Vec::new();
    let text = fs::read_to_string(appdir.join(MARK)).unwrap_or_default();
    for name in text.lines().filter_map(|l| l.strip_prefix("space=")) {
        made.push(Space::named(name)?);
    }
    // The mark last: a stop in the middle leaves a folder that is still known for what it is.
    for e in fs::read_dir(appdir)? {
        let e = e?;
        if e.file_name() == MARK {
            continue;
        }
        if e.file_type()?.is_dir() {
            fs::remove_dir_all(e.path())?;
        } else {
            fs::remove_file(e.path())?;
        }
    }
    if there(&appdir.join(MARK)) {
        fs::remove_file(appdir.join(MARK))?;
    }
    fs::remove_dir(appdir)?;
    for space in made {
        if !there(&owners::userdata(store).join(space.name())) {
            owners::after_data_deleted(store, &space)?;
        }
    }
    Ok(())
}
