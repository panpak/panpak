// SPDX-License-Identifier: MIT OR Apache-2.0
//! A first install that does not end leaves nothing. The folder of the app is made with the file `unfinished` in it, which goes when the version is in its place
//! (`current`). The file without a version: an install that was refused, or stopped half way. It is no app for `list`, and the collection takes it away.
use anyhow::Result;
use panpak_core::space::Space;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Its text is `space=<name>` once the install has made a place for the data, else empty.
const MARK: &str = "unfinished";

/// Whether the folder of an app is of a first install that did not end: it has the file, or nothing else yet. One that cannot be read is not.
pub fn is(appdir: &Path) -> bool {
    let there = |name: &str| fs::symlink_metadata(appdir.join(name)).is_ok();
    // A link to a version: there is, or was, an app.
    let (pending, good) = (panpak_core::pending::LINK, panpak_core::starts::LAST_GOOD);
    if ["current", "previous", pending, good]
        .into_iter()
        .any(there)
    {
        return false;
    }
    // A stop while the file is written leaves its temporary name (`durable::write_file`).
    let of_the_mark = |e: std::io::Result<fs::DirEntry>| {
        e.is_ok_and(|e| e.file_name().to_string_lossy().starts_with(MARK))
    };
    there(MARK) || fs::read_dir(appdir).is_ok_and(|mut d| d.all(of_the_mark))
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
        let new = fs::symlink_metadata(appdir).is_err();
        fs::create_dir_all(appdir)?;
        if !new && !is(appdir) {
            return Ok(None);
        }
        if fs::symlink_metadata(appdir.join(MARK)).is_err() {
            panpak_core::durable::write_file(&appdir.join(MARK), b"", 0o644)?;
        }
        Ok(Some(Install {
            store: store.into(),
            appdir: appdir.into(),
            record: None,
        }))
    }

    /// The install made this place for the data of the app, which has none yet.
    pub fn made(&self, space: &Space) -> Result<()> {
        let text = format!("space={}\n", space.name());
        panpak_core::durable::write_file(&self.appdir.join(MARK), text.as_bytes(), 0o644)
    }

    /// The version is in its place.
    pub fn done(self) {
        // One that stays says nothing: there is a version.
        let _ = fs::remove_file(self.appdir.join(MARK));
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
    let text = fs::read_to_string(appdir.join(MARK)).unwrap_or_default();
    if let Some(name) = text.trim().strip_prefix("space=") {
        let data = panpak_core::owners::userdata(store).join(name);
        if fs::symlink_metadata(&data).is_err() {
            panpak_core::owners::forget(store, name)?;
        }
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
    let _ = fs::remove_file(appdir.join(MARK));
    Ok(fs::remove_dir(appdir)?)
}
