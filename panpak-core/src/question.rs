// SPDX-License-Identifier: MIT OR Apache-2.0
//! The start of the window that asks a question (PANPAK-FORMAT.md §9.11). It is the Panpak app once more, and the main window of that app is taken for hostile: so this start has
//! folders of its own, new and empty, and takes from its caller only the variables of a short list. They are in the runtime folder, which is in memory: a power cut leaves nothing, and
//! they are never among the data of the app. What a killed start leaves goes with the next question ([`sweep`]).

use crate::{safefs::Dir, space::Space, stalelocks, AppDirs};
use anyhow::{Context, Result};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Set to 3 when that descriptor is the end of the window of a question: from `panpak` to the stub.
pub const ENV: &str = "PANPAK_QUESTION";

/// The folder with the private folders of the window, in the runtime folder of its space.
const FOLDER: &str = "question";

/// What this start takes from its caller, besides `LC_*` and what is of Panpak. Nothing that names a file of GTK, a theme, a module or a library.
const TAKEN: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "PATH",
    "LANG",
    "LANGUAGE",
    "XDG_RUNTIME_DIR",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_DIRS",
    "XDG_CONFIG_DIRS",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "DBUS_SESSION_BUS_ADDRESS",
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XAUTHORITY",
];

static DIRS: OnceLock<(Space, AppDirs)> = OnceLock::new();

/// Whether this process is such a start. The variable goes away, and the environment becomes the one of the list. Called before any thread is started.
pub fn take() -> bool {
    let given = std::env::var_os(ENV);
    std::env::remove_var(ENV);
    if given.is_none_or(|v| v != "3") {
        return false;
    }
    // No program that this start runs gets the channel, but the window (`window::Channel::give` in the stub).
    // SAFETY: fcntl on a number; one that is not open is an error, and the start finds it out when it makes the channel.
    unsafe { libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC) };
    for (name, _) in std::env::vars_os() {
        let keep = name.to_str().is_some_and(|n| {
            TAKEN.contains(&n) || n.starts_with("LC_") || n.starts_with("PANPAK_")
        });
        if !keep {
            std::env::remove_var(&name);
        }
    }
    true
}

/// Makes the folders of `space`, whose lock the caller holds. They must be new: one that is there already is an error, and the window does not open.
pub fn make(runtime: &Path, space: &Space) -> Result<()> {
    let base = stalelocks::app_runtime_dir(runtime, space).join(FOLDER);
    std::fs::DirBuilder::new()
        .create(&base)
        .with_context(|| format!("create {}", base.display()))?;
    crate::layout::only_mine(&base)?;
    let dirs = AppDirs::below(base.join("home"), base.join("cache"));
    dirs.create()?;
    DIRS.set((space.clone(), dirs))
        .ok()
        .context("the folders of the question were made already")
}

/// The folders of `space`, when it is the one of this start.
pub(crate) fn dirs_of(space: &Space) -> Option<AppDirs> {
    let (of, dirs) = DIRS.get()?;
    (of == space).then(|| dirs.clone())
}

/// Whether this process is the start of a question whose folders are made.
pub fn is_one() -> bool {
    DIRS.get().is_some()
}

/// What of the appearance of the person this start sees: the fonts. Neither the style of GTK nor a theme, which can hide a sentence.
pub fn layers(mut env: crate::EnvLayers) -> crate::EnvLayers {
    let font = |p: &PathBuf| {
        p.file_name()
            .is_some_and(|n| n == "fontconfig" || n == "fonts" || n == ".fonts")
    };
    env.dirs.retain(font);
    env.files.clear();
    env.hidden.clear();
    env
}

/// Takes away the folders of the questions whose window ended. One that is open holds its lock, and stays.
pub fn sweep(runtime: &Path) -> Result<()> {
    let Ok(all) = Dir::open_path(&runtime.join("panpak")) else {
        return Ok(());
    };
    let mut left = Vec::new();
    for name in all.list()? {
        let Ok(Some(of)) = all.open_dir_opt(&name) else {
            continue;
        };
        if !matches!(of.open_dir_opt(OsStr::new(FOLDER)), Ok(Some(_))) {
            continue;
        }
        // Held to the end of this turn: no start takes the folder meanwhile.
        if let Ok(Some(_lock)) = of.lock_file(OsStr::new("lock")) {
            match all.remove_all(&name) {
                Ok(r) => left.extend(r.failures),
                Err(e) => left.push(format!("{}: {e}", name.to_string_lossy())),
            }
        }
    }
    anyhow::ensure!(
        left.is_empty(),
        "what a window of a question left could not be deleted: {}",
        left.join("; ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_that_ended_leaves_nothing_and_an_open_one_stays() {
        // A child that another test forks meanwhile holds a copy of a lock until its exec.
        if !crate::testutil::alone() {
            return;
        }
        let rt = std::env::temp_dir().join(format!("question-sweep-{}", std::process::id()));
        let space = |tag: &str| Space::parse(&format!("org.panpak.Panpak@{tag}")).unwrap();
        let (gone, open, app) = (
            space("00000000000000aa"),
            space("00000000000000bb"),
            Space::first("org.example.app").unwrap(),
        );
        for s in [&gone, &open, &app] {
            let d = stalelocks::app_runtime_dir(&rt, s);
            std::fs::create_dir_all(d.join(if *s == app { "other" } else { FOLDER })).unwrap();
            std::fs::write(d.join("lock"), "").unwrap();
        }
        let of = Dir::open_path(&stalelocks::app_runtime_dir(&rt, &open)).unwrap();
        let held = of.lock_file(OsStr::new("lock")).unwrap().unwrap();
        sweep(&rt).unwrap();
        let there = |s: &Space| stalelocks::app_runtime_dir(&rt, s).exists();
        assert_eq!(
            (there(&gone), there(&open), there(&app)),
            (false, true, true)
        );
        drop(held);
        sweep(&rt).unwrap();
        assert!(!there(&open) && there(&app));
    }

    #[test]
    fn folders_that_are_there_already_are_an_error_and_stay_as_they_are() {
        let rt = std::env::temp_dir().join(format!("question-make-{}", std::process::id()));
        let space = Space::parse("org.panpak.Panpak@00000000000000cc").unwrap();
        let base = stalelocks::app_runtime_dir(&rt, &space).join(FOLDER);
        std::fs::create_dir_all(base.join("home")).unwrap();
        std::fs::write(base.join("home/hostile"), "x").unwrap();
        let e = make(&rt, &space).unwrap_err();
        let kind = e.downcast_ref::<std::io::Error>().map(|e| e.kind());
        assert_eq!(kind, Some(std::io::ErrorKind::AlreadyExists), "{e:#}");
        assert!(!is_one() && dirs_of(&space).is_none());
        assert!(base.join("home/hostile").exists() && !base.join("cache").exists());
        // Nor through a link.
        std::fs::remove_dir_all(&base).unwrap();
        let other = rt.join("other");
        std::fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, &base).unwrap();
        assert!(make(&rt, &space).is_err() && !is_one());
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
        std::fs::remove_dir_all(&rt).unwrap();
    }

    #[test]
    fn the_style_and_the_themes_of_the_person_are_left_out() {
        let env = crate::EnvLayers {
            dirs: [
                "/h/.config/gtk-4.0",
                "/h/.config/fontconfig",
                "/h/.local/share/themes",
                "/h/.local/share/fonts",
                "/h/.fonts",
                "/h/.icons/X",
            ]
            .map(PathBuf::from)
            .to_vec(),
            files: vec!["/h/.config/kdeglobals".into()],
            hidden: vec!["/h/.config/gtk-4.0/bookmarks".into()],
        };
        let left = layers(env);
        assert_eq!(
            left.dirs,
            [
                "/h/.config/fontconfig",
                "/h/.local/share/fonts",
                "/h/.fonts"
            ]
            .map(PathBuf::from)
        );
        assert!(left.files.is_empty() && left.hidden.is_empty());
    }
}
