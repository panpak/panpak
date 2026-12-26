// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the start of a package converted from an AppImage does so that the original start works in the view (PANPAK-FORMAT.md §7.9, "Starts that need a hand"):
//! the check for user namespaces of the AppImages made with the Anylinux tools, and a command that leaves its app in the background. A program that ended is
//! not started again, whatever its status.

use crate::{Entry, Kind, Manifest};
use std::ffi::OsStr;
use std::path::Path;

/// The check of the Anylinux tools (`quick-sharun.sh`, pkgforge-dev/Anylinux-AppImages): it asks for `unshare -Urm`, which no app gets here, and stops the start with a
/// question about the system. It has a switch of its own: a file with this name in `XDG_CACHE_HOME`.
const NAMESPACE_HOOK: &str = "fix-namespaces.hook";
const NAMESPACE_SWITCH: &str = ".disable-namespaces-check";

/// A command that ends well within this time and leaves processes has started its app in the background; it is also the time of a quick end.
pub const HANDOVER_SECS: f64 = crate::starts::QUICK_SECS;

/// Whether the start scripts of a converted package have the check.
pub fn has_namespace_check(man: &Manifest, entries: &[Entry]) -> bool {
    man.origin.is_some()
        && entries.iter().any(|e| {
            matches!(e.kind, Kind::File { .. })
                && e.path.parent() == Some(Path::new("bin"))
                && e.path
                    .file_name()
                    .and_then(OsStr::to_str)
                    .is_some_and(|n| n.ends_with(NAMESPACE_HOOK))
        })
}

/// Turn the check off, in the cache of the app. The app can write there, so a link is never followed; what is there already stays.
pub fn turn_off_namespace_check(cache: &Path) -> std::io::Result<()> {
    let dir = crate::safefs::Dir::open_path(cache)?;
    let name = OsStr::new(NAMESPACE_SWITCH);
    match dir.lstat(name)? {
        Some(_) => Ok(()),
        None => dir.create_new_file(name, 0o600).map(drop),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn man(converted: bool) -> Manifest {
        let origin = if converted {
            "[origin]\nconverted_from = \"t.AppImage\"\nversion = \"1\"\nsha256 = \"00\"\nsigned_by_upstream = false\n"
        } else {
            ""
        };
        toml::from_str(&format!(
            "[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"AppRun\"\n{origin}"
        ))
        .unwrap()
    }

    #[test]
    fn the_check_for_namespaces_is_known_by_its_hook_and_turned_off_in_the_cache() {
        let entries = |p: &str| {
            vec![Entry {
                path: p.into(),
                mode: 0o755,
                kind: Kind::File { chunks: vec![] },
                info: Default::default(),
            }]
        };
        assert!(has_namespace_check(
            &man(true),
            &entries("bin/05-fix-namespaces.hook")
        ));
        assert!(!has_namespace_check(
            &man(false),
            &entries("bin/05-fix-namespaces.hook")
        ));
        for p in [
            "share/fix-namespaces.hook",
            "bin/fix-namespaces.hook.md",
            "bin/a.hook",
        ] {
            assert!(!has_namespace_check(&man(true), &entries(p)), "{p}");
        }
        let dir = std::env::temp_dir().join(format!("panpak-nscheck-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(NAMESPACE_SWITCH);
        for _ in 0..2 {
            turn_off_namespace_check(&dir).unwrap();
            assert!(file.is_file());
        }
        // A link that the app put there is left alone, and nothing is made where it leads.
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(dir.join("elsewhere"), &file).unwrap();
        turn_off_namespace_check(&dir).unwrap();
        assert!(!dir.join("elsewhere").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
