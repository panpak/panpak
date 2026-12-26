// SPDX-License-Identifier: MIT OR Apache-2.0
//! The links in the private folders of the app that lead to the mounts of the view (`view::HomeLink`; THREAT-MODEL.md, "Mount points of the
//! view"). The outer stub makes them before bubblewrap runs, through descriptors (`panpak_core::safefs`): a folder on the way that is a link is
//! never entered, and nothing is opened, created or removed through a link. The links only let the app find the mounts at their usual places:
//! Panpak never goes through them, so another copy of the app that changes them while this one starts changes only what the app itself sees.

use crate::view::{HomeLink, ViewPlan};
use panpak_core::safefs::{Dir, Kind, Stat};
use std::{
    ffi::{OsStr, OsString},
    io,
    os::unix::ffi::OsStrExt,
    path::{Component, Path},
};

/// What became of one link.
#[derive(Debug, PartialEq, Eq)]
pub enum Made {
    /// The link is there: made now, or it was already right.
    Done,
    /// The link is there; what the app had left at that place was first moved aside to this name, in the same folder.
    Moved(OsString),
    /// No link: the reason. The app does not find that mount at its usual place.
    Skipped(&'static str),
}

/// A link that Panpak made: it leads into the folder of the mounts of the view.
fn ours(target: &OsStr) -> bool {
    target.as_bytes().starts_with(b"/panpak/")
}

/// An empty file or an empty folder: a mount point left by an older Panpak, or nothing of value.
fn empty(dir: &Dir, name: &OsStr, st: &Stat) -> io::Result<bool> {
    Ok(match st.kind {
        Kind::File => st.size == 0,
        Kind::Dir => dir
            .open_dir(name)?
            .list_at_most(0)?
            .is_some_and(|n| n.is_empty()),
        _ => false,
    })
}

/// Move `name` aside to a free name beside it.
fn move_aside(dir: &Dir, name: &OsStr) -> io::Result<OsString> {
    for n in 1..=9 {
        let mut new = name.to_os_string();
        new.push(if n == 1 {
            ".panpak-moved".to_string()
        } else {
            format!(".panpak-moved-{n}")
        });
        match dir.rename_to(name, dir, &new) {
            Ok(()) => return Ok(new),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// Set aside what the app wrote at the place of a layer of the environment: a file or a link to `<name>.panpak-moved`, replacing the copy
/// set aside before (a file or a link); a folder, or a file when a folder has that name, as `move_aside` does.
fn set_aside(dir: &Dir, name: &OsStr, st: &Stat) -> io::Result<()> {
    if st.kind != Kind::Dir {
        let mut new = name.to_os_string();
        new.push(".panpak-moved");
        match dir.lstat(&new)? {
            Some(old) if old.kind == Kind::Dir => {}
            _ => return dir.rename_over(name, dir, &new),
        }
    }
    move_aside(dir, name).map(|_| ())
}

/// Make `link` below the folder `base` (the private home or the cache of the app; its own path is trusted, as the stub made it).
pub fn make(base: &Path, link: &HomeLink) -> io::Result<Made> {
    let names = link
        .rel
        .components()
        .map(|c| match c {
            Component::Normal(n) => Ok(n),
            _ => Err(io::Error::from(io::ErrorKind::InvalidInput)),
        })
        .collect::<io::Result<Vec<_>>>()?;
    let Some((name, folders)) = names.split_last() else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    let mut dir = Dir::open_path(base)?;
    for f in folders {
        dir = match dir.lstat(f)? {
            None => dir.create_dir(f)?,
            Some(st) if st.kind == Kind::Dir => dir.open_dir(f)?,
            // A link of Panpak for a mount that this start does not make: a folder takes its place.
            Some(st) if st.kind == Kind::Link && ours(&dir.read_link(f)?) => {
                dir.unlink(f)?;
                dir.create_dir(f)?
            }
            Some(_) => return Ok(Made::Skipped("a folder on the way is a link or a file")),
        };
    }
    let target = link.target.as_os_str();
    let mut moved = None;
    // A few rounds: another copy of the app may change the place meanwhile, and then the round starts again.
    for _ in 0..4 {
        match dir.lstat(name)? {
            None => match dir.symlink(name, target) {
                Ok(()) => return Ok(moved.map_or(Made::Done, Made::Moved)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            },
            Some(st) if st.kind == Kind::Link => {
                let now = dir.read_link(name)?;
                if now == target {
                    return Ok(moved.map_or(Made::Done, Made::Moved));
                }
                dir.unlink(name)?;
            }
            Some(st) if empty(&dir, name, &st)? => {
                if st.kind == Kind::Dir {
                    dir.rmdir(name)?;
                } else {
                    dir.unlink(name)?;
                }
            }
            Some(st) if link.env => set_aside(&dir, name, &st)?,
            Some(_) => moved = Some(move_aside(&dir, name)?),
        }
    }
    Err(io::Error::other("the place keeps changing"))
}

/// Make all the links of a view, and say which ones are not there. At a start, and at the probe of the start script, which sees the same home.
pub fn make_all(plan: &ViewPlan, dirs: &panpak_core::AppDirs) {
    for l in plan.home_links() {
        let base = if l.in_cache { &dirs.cache } else { &dirs.root };
        let at = format!(
            "~/{}{}",
            if l.in_cache { ".cache/" } else { "" },
            l.rel.display()
        );
        match make(base, &l) {
            Ok(Made::Done) => {}
            Ok(Made::Moved(to)) => eprintln!(
                "panpak: {} was in the place of a mount of the view: moved to {}",
                base.join(&l.rel).display(),
                to.to_string_lossy()
            ),
            Ok(Made::Skipped(why)) => eprintln!("panpak: {at} is not linked to the view: {why}"),
            Err(e) => eprintln!("panpak: WARNING: {at}: link to the view not made: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    /// A folder of the test, inside the temporary folder of the test process: the targets of the links are made there, never elsewhere.
    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("homelinks-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("home")).unwrap();
        d
    }

    fn link(rel: &str, env: bool) -> HomeLink {
        HomeLink {
            in_cache: false,
            rel: PathBuf::from(rel),
            target: Path::new("/panpak/home").join(rel),
            env,
        }
    }

    #[test]
    fn the_link_is_made_and_the_folders_on_the_way_too() {
        let d = scratch("made");
        let h = d.join("home");
        assert_eq!(
            make(&h, &link(".config/gtk-3.0", true)).unwrap(),
            Made::Done
        );
        assert_eq!(
            fs::read_link(h.join(".config/gtk-3.0")).unwrap(),
            Path::new("/panpak/home/.config/gtk-3.0")
        );
        // A second time: nothing to do.
        assert_eq!(
            make(&h, &link(".config/gtk-3.0", true)).unwrap(),
            Made::Done
        );
    }

    #[test]
    fn a_mount_point_left_by_an_older_view_is_replaced() {
        let d = scratch("old");
        let h = d.join("home");
        fs::create_dir_all(h.join(".local/share/panpak/trees/abc")).unwrap();
        fs::create_dir_all(h.join(".local/share/panpak/runtimes/2")).unwrap();
        fs::write(h.join(".local/share/panpak/runtimes/2/panpak-stub"), b"").unwrap();
        for rel in [
            ".local/share/panpak/trees/abc",
            ".local/share/panpak/runtimes/2/panpak-stub",
        ] {
            assert_eq!(make(&h, &link(rel, false)).unwrap(), Made::Done);
            assert!(fs::symlink_metadata(h.join(rel))
                .unwrap()
                .file_type()
                .is_symlink());
        }
    }

    #[test]
    fn a_link_put_at_the_place_is_never_followed() {
        // The regression of THREAT-MODEL.md, "Mount points of the view": a link at a place where the view used to mount leads to a folder of the test.
        let d = scratch("planted");
        let (h, target) = (d.join("home"), d.join("target"));
        fs::create_dir_all(h.join(".config")).unwrap();
        fs::create_dir_all(&target).unwrap();
        symlink(&target, h.join(".config/kdeglobals")).unwrap();
        symlink(&target, h.join("Documents")).unwrap();
        // At the place of a grant and at the place of a layer the link is replaced, never entered.
        assert_eq!(make(&h, &link("Documents", false)).unwrap(), Made::Done);
        assert_eq!(
            fs::read_link(h.join("Documents")).unwrap(),
            Path::new("/panpak/home/Documents")
        );
        assert_eq!(
            make(&h, &link(".config/kdeglobals", true)).unwrap(),
            Made::Done
        );
        assert_eq!(
            fs::read_link(h.join(".config/kdeglobals")).unwrap(),
            Path::new("/panpak/home/.config/kdeglobals")
        );
        // A link on the way is not entered either.
        symlink(&target, h.join(".local")).unwrap();
        assert_eq!(
            make(&h, &link(".local/share/fonts", true)).unwrap(),
            Made::Skipped("a folder on the way is a link or a file")
        );
        assert_eq!(
            fs::read_dir(&target).unwrap().count(),
            0,
            "something was made in the target of a link"
        );
    }

    #[test]
    fn what_the_app_left_is_moved_aside() {
        let d = scratch("data");
        let h = d.join("home");
        fs::create_dir_all(h.join("Documents")).unwrap();
        fs::write(h.join("Documents/mine.txt"), b"x").unwrap();
        fs::create_dir_all(h.join(".config")).unwrap();
        fs::write(h.join(".config/kdeglobals"), b"[General]\n").unwrap();
        assert_eq!(
            make(&h, &link("Documents", false)).unwrap(),
            Made::Moved("Documents.panpak-moved".into())
        );
        assert_eq!(
            fs::read(h.join("Documents.panpak-moved/mine.txt")).unwrap(),
            b"x"
        );
        // At the place of a layer the layer wins: the file of the app is set aside quietly, and only its last copy is kept.
        for (i, text) in [&b"[General]\n"[..], &b"[General]\nX=2\n"[..]]
            .into_iter()
            .enumerate()
        {
            if i > 0 {
                fs::remove_file(h.join(".config/kdeglobals")).unwrap();
                fs::write(h.join(".config/kdeglobals"), text).unwrap();
            }
            assert_eq!(
                make(&h, &link(".config/kdeglobals", true)).unwrap(),
                Made::Done
            );
            assert_eq!(
                fs::read_link(h.join(".config/kdeglobals")).unwrap(),
                Path::new("/panpak/home/.config/kdeglobals")
            );
            assert_eq!(
                fs::read(h.join(".config/kdeglobals.panpak-moved")).unwrap(),
                text
            );
        }
        assert_eq!(fs::read_dir(h.join(".config")).unwrap().count(), 2);
        // A folder of the app at the place of a layer of folders: set aside too.
        fs::create_dir_all(h.join(".config/gtk-3.0")).unwrap();
        fs::write(h.join(".config/gtk-3.0/settings.ini"), b"own").unwrap();
        assert_eq!(
            make(&h, &link(".config/gtk-3.0", true)).unwrap(),
            Made::Done
        );
        assert_eq!(
            fs::read(h.join(".config/gtk-3.0.panpak-moved/settings.ini")).unwrap(),
            b"own"
        );
    }

    #[test]
    fn a_link_of_panpak_on_the_way_gives_way_to_a_folder() {
        let d = scratch("stale");
        let h = d.join("home");
        symlink("/panpak/home/Music", h.join("Music")).unwrap();
        assert_eq!(make(&h, &link("Music/out", false)).unwrap(), Made::Done);
        assert!(fs::symlink_metadata(h.join("Music")).unwrap().is_dir());
        assert_eq!(
            fs::read_link(h.join("Music/out")).unwrap(),
            Path::new("/panpak/home/Music/out")
        );
    }
}
