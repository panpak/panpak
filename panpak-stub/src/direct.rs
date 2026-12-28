// SPDX-License-Identifier: MIT OR Apache-2.0
//! The start of an app with full access to the computer (PANPAK-FORMAT.md §3.1.14): the program of the tree, run by the system as any other, with nothing of Panpak around
//! it (no view, no Landlock, no filter, no bus of its own) and no variable of Panpak, so that a shell in it is the shell of the person.
//!
//! The stub stays above the app and holds the lock of the copies. The app does not get the lock: what the person leaves in the background of a terminal (tmux, nohup)
//! goes on when the app ends, and does not keep the app "open" for the updates. For the same reason the standard error is not read through a pipe.
use crate::view;
use anyhow::{Context, Result};
use panpak_core::{AppDirs, Manifest};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The command of the app, with the arguments of `[launch]` and none of its variables (`fullaccess::may_be_given`). `dirs`: the folders of the person ([`own_dirs`]).
pub fn command(
    man: &Manifest,
    tree: &Path,
    dirs: &AppDirs,
    app_args: &[String],
) -> Result<Command> {
    let mut cmd = Command::new(tree.join(&man.app.entry));
    let launch = man.launch.as_ref();
    for a in launch.and_then(|l| l.args.as_deref()).unwrap_or_default() {
        cmd.arg(dirs.expand(a)?);
    }
    cmd.args(app_args);
    Ok(cmd)
}

/// The folders of the person, where the app keeps its settings as a program of the system does.
pub fn own_dirs() -> Result<AppDirs> {
    let home = dirs::home_dir().context("no home folder")?;
    let tmp = std::env::temp_dir();
    Ok(AppDirs {
        config: dirs::config_dir().unwrap_or_else(|| home.join(".config")),
        data: dirs::data_dir().unwrap_or_else(|| home.join(".local/share")),
        state: dirs::state_dir().unwrap_or_else(|| home.join(".local/state")),
        cache: dirs::cache_dir().unwrap_or_else(|| home.join(".cache")),
        view_tmp: tmp.clone(),
        tmp,
        root: home,
    })
}

/// What is done when the app has ended.
pub struct End<'a> {
    /// `panpak` of the store and the id, for the count of the starts.
    pub watch: Option<(PathBuf, String)>,
    /// The same, when there is work for the end of the last copy.
    pub exit: Option<(PathBuf, String)>,
    pub root: &'a str,
    pub lock: Option<&'a std::fs::File>,
}

/// Run the app and end as it ends.
pub fn run(mut cmd: Command, end: &End) -> Result<std::convert::Infallible> {
    if let Some((panpak, id)) = &end.watch {
        crate::forget_start_log(panpak, id);
    }
    let program = cmd.get_program().to_string_lossy().into_owned();
    let (status, info) =
        view::run_as_child(&mut cmd).with_context(|| format!("cannot run {program}"))?;
    if let Some((panpak, id)) = &end.watch {
        crate::note_start_end(panpak, id, end.root, info, &[]);
    }
    if let (Some((panpak, id)), Some(lock)) = (&end.exit, end.lock) {
        if crate::flock_try_exclusive(lock) {
            crate::start_exit_work(lock, panpak, id);
        }
    }
    std::process::exit(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_has_the_folders_of_the_person_and_nothing_of_panpak() {
        let man: Manifest = toml::from_str(
            "[app]\nid=\"org.x\"\nname=\"X\"\nversion=\"1\"\nentry=\"bin/x\"\n[launch]\nargs=[\"--config\",\"${XDG_CONFIG_HOME}/x\"]\n[launch.env]\nX_DIR=\"${XDG_DATA_HOME}/x\"\n[permissions]\nhost=\"always\"\n",
        )
        .unwrap();
        let mut dirs = own_dirs().unwrap();
        dirs.config = "/h/.config".into();
        let c = command(&man, Path::new("/s/trees/r"), &dirs, &["a b".into()]).unwrap();
        assert_eq!(c.get_program(), "/s/trees/r/bin/x");
        assert_eq!(
            c.get_args().collect::<Vec<_>>(),
            ["--config", "/h/.config/x", "a b"]
        );
        assert_eq!(c.get_envs().count(), 0);
    }
}
