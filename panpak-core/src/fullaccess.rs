// SPDX-License-Identifier: MIT OR Apache-2.0
//! Full access to the computer (PANPAK-FORMAT.md §3.1.14): what the person answered to an app with `permissions.host = "always"`, and which packages can start
//! outside the view at all. The answer is one file of the folder of the app in the store, `apps/<id>/full-access`, which an app in the view cannot write. It is not the
//! consent of [`crate::outside`], which is for a system without the protection.
//!
//! A yes is for the app and for the key that signed it: with another key, or after `install` put another file in the place of the app, it is no longer a yes. A no stays.
//! A file that cannot be read, or that says anything else, is no answer, and the app opens protected.
use crate::{Entry, Manifest};
use anyhow::{Context, Result};
use std::path::Path;

/// The name of the file in the folder of the app.
pub const FILE: &str = "full-access";

/// The mark of [`tell_protected_once`], in the same folder.
const TOLD: &str = "full-access-told";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// When it was given (seconds since 1970).
    Yes(u64),
    No,
}

/// Whether the package asks for it.
pub fn asks(man: &Manifest) -> bool {
    (man.permissions.as_ref()).is_some_and(|p| p.host.as_deref() == Some("always"))
}

/// The part of [`possible`] that the manifest alone decides. A browser stays in the view: a converted one is known by what it does without its sandbox, and a package that is not
/// converted does not say whether it is one. So does an app that opens files or addresses for the
/// desktop: a protected app could have it open what it likes, with no gesture of the person. And one with variables of its own
/// (`[env]`, `[launch.env]`): they would go to every program that the person starts from it. In a conversion `[launch.env]` is of `convert`, not of the AppImage, and is left out
/// of a start outside.
pub fn may_be_given(man: &Manifest) -> bool {
    let none = |l: Option<&Vec<String>>| l.is_none_or(|l| l.is_empty());
    let desktop = man.desktop.as_ref();
    asks(man)
        && (crate::inner_sandbox::of(man).is_none() || crate::inner_sandbox::goes_on(man))
        && man.env.as_ref().is_none_or(|e| e.is_empty())
        && (man.origin.is_some()
            || (man.launch.as_ref().and_then(|l| l.env.as_ref())).is_none_or(|e| e.is_empty()))
        && none(desktop.and_then(|d| d.schemes.as_ref()))
        && none(desktop.and_then(|d| d.mime_types.as_ref()))
}

/// Whether the app can start outside the view: `under_t` programs (`interp::programs_in_tree`) look for their loader at a place that only the view has, and `pages` says whether
/// its web pages can be protected there ([`pages_protected`]).
pub fn possible(man: &Manifest, under_t: usize, pages: bool) -> bool {
    may_be_given(man) && under_t == 0 && pages
}

/// Whether the web pages of the app, if it shows any, can be protected outside the view on this system: the namespaces that its engine makes are tried now, by a child of this
/// process. It says what the system allows; the app may still turn its protection off, as it can in the view. An app without a web engine is not tried.
pub fn pages_protected(man: &Manifest, entries: &[Entry]) -> bool {
    pages_protected_where(man, entries, || {
        crate::inner_sandbox::test_child(crate::inner_sandbox::CHROMIUM.probe)
    })
}

fn pages_protected_where(man: &Manifest, entries: &[Entry], works: impl FnOnce() -> bool) -> bool {
    let engine = crate::inner_sandbox::of(man).is_some()
        || crate::inner_sandbox::carries_engine(entries.iter().map(|e| e.path.as_path()));
    !engine || works()
}

/// The key that signed the package, as the answer names it.
fn key_of(man: &Manifest) -> Option<&str> {
    Some(man.trust.as_ref()?.root.first()?.trim()).filter(|k| !k.is_empty())
}

/// What the person answered for the package of `man`, installed in `appdir`.
pub fn answer(appdir: &Path, man: &Manifest) -> Option<Answer> {
    let path = appdir.join(FILE);
    // A regular file: a link is no answer, wherever it points.
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file() && m.len() < 1024) {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let mut words = text.split_whitespace();
    let found = match (words.next()?, words.next(), words.next()) {
        ("no", None, None) => Answer::No,
        ("yes", Some(at), Some(key)) if Some(key) == key_of(man) => Answer::Yes(at.parse().ok()?),
        _ => return None,
    };
    words.next().is_none().then_some(found)
}

/// The person gives it.
pub fn give(appdir: &Path, man: &Manifest) -> Result<()> {
    let key = key_of(man).context("the package names no key")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    write(appdir, &format!("yes {now} {key}\n"))
}

/// The person refuses it, or takes it back.
pub fn refuse(appdir: &Path) -> Result<()> {
    write(appdir, "no\n")
}

/// Tell the person once, since the answer, that an app with a yes stays protected. The mark is made when `show` says that the notice was shown: else the next start tries again.
pub fn tell_protected_once(appdir: &Path, show: impl FnOnce() -> bool) {
    let told = appdir.join(TOLD);
    if std::fs::symlink_metadata(&told).is_err() && show() {
        let mut new = std::fs::OpenOptions::new();
        let _ = new.write(true).create_new(true).open(told);
    }
}

fn write(appdir: &Path, text: &str) -> Result<()> {
    let _ = std::fs::remove_file(appdir.join(TOLD));
    crate::durable::write_file(&appdir.join(FILE), text.as_bytes(), 0o644)
}

/// A yes ends (true) and a no stays: another file takes the place of the installed app, or a version that does not ask for it does (a later one that asks again is a new
/// request). Whatever is not a no goes.
pub fn end_yes(appdir: &Path) -> Result<bool> {
    let path = appdir.join(FILE);
    if std::fs::read_to_string(&path).is_ok_and(|t| t.trim() == "no") {
        return Ok(false);
    }
    match std::fs::remove_file(&path) {
        // It does not come back after a power loss.
        Ok(()) => crate::durable::fsync_dir(appdir).map(|()| true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("remove {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inner_sandbox::Else;

    fn man(key: &str, more: &str) -> Manifest {
        toml::from_str(&format!(
            "[app]\nid=\"org.x\"\nname=\"X\"\nversion=\"1\"\nentry=\"bin/x\"\n[trust]\nroot=[\"{key}\"]\nthreshold=1\nrecovery=\"blake3:0\"\n{more}"
        ))
        .unwrap()
    }
    const ASKS: &str = "[permissions]\nhost=\"always\"\n";

    #[test]
    fn a_yes_is_for_one_key_and_a_no_for_every_one() {
        let d = std::env::temp_dir().join(format!("panpak-full-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b) = (man("ed25519:aa", ASKS), man("ed25519:bb", ASKS));
        assert_eq!(answer(&d, &a), None);
        give(&d, &a).unwrap();
        assert!(matches!(answer(&d, &a), Some(Answer::Yes(t)) if t > 1_700_000_000));
        assert_eq!(answer(&d, &b), None, "another key");
        assert!(end_yes(&d).unwrap() && answer(&d, &a).is_none());
        assert!(!end_yes(&d).unwrap());
        refuse(&d).unwrap();
        assert!(!end_yes(&d).unwrap(), "a no stays");
        let told = |shown: bool| {
            let mut asked = false;
            tell_protected_once(&d, || {
                asked = true;
                shown
            });
            asked
        };
        assert!(
            told(false) && told(true) && !told(true),
            "one that nobody could see does not count"
        );
        refuse(&d).unwrap();
        assert!(told(true), "a new answer");
        // A link in its place is not followed, and is no first time.
        std::fs::remove_file(d.join(TOLD)).unwrap();
        std::os::unix::fs::symlink(d.join("elsewhere"), d.join(TOLD)).unwrap();
        assert!(!told(true) && !d.join("elsewhere").exists());
        std::fs::remove_file(d.join(TOLD)).unwrap();
        assert_eq!(
            (answer(&d, &a), answer(&d, &b)),
            (Some(Answer::No), Some(Answer::No))
        );
        // Anything else is no answer: the consent for a system without the protection, half a line, more than a line, a link.
        for text in [
            "",
            "1766000000\n",
            "yes\n",
            "yes 1\n",
            "yes x ed25519:aa\n",
            "yes 1 ed25519:aa more\n",
            "no thanks\n",
            "YES 1 ed25519:aa\n",
        ] {
            std::fs::write(d.join(FILE), text).unwrap();
            assert_eq!(answer(&d, &a), None, "{text:?}");
        }
        std::fs::write(d.join("target"), "yes 1 ed25519:aa\n").unwrap();
        std::fs::remove_file(d.join(FILE)).unwrap();
        std::os::unix::fs::symlink("target", d.join(FILE)).unwrap();
        assert_eq!(answer(&d, &a), None);
    }

    #[test]
    fn only_a_package_that_asks_and_opens_nothing_for_others_can_have_it() {
        for (more, can) in [
            ("", false),
            ("[permissions]\nhost=\"never\"\n", false),
            (ASKS, true),
            (
                "[permissions]\nhost=\"always\"\ninner_sandbox=\"chromium\"\n",
                false,
            ),
            (
                "[env]\nGI_TYPELIB_PATH=\"${PANPAK_ROOT}/lib\"\n[permissions]\nhost=\"always\"\n",
                false,
            ),
            (
                "[launch.env]\nX=\"1\"\n[permissions]\nhost=\"always\"\n",
                false,
            ),
            (
                "[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n[launch.env]\nX=\"1\"\n[permissions]\nhost=\"always\"\n",
                true,
            ),
            (
                "[desktop]\nschemes=[\"ssh\"]\n[permissions]\nhost=\"always\"\n",
                false,
            ),
            (
                "[desktop]\nmime_types=[\"text/plain\"]\n[permissions]\nhost=\"always\"\n",
                false,
            ),
            (
                "[desktop]\nwm_class=\"X\"\nmime_types=[]\n[permissions]\nhost=\"always\"\n",
                true,
            ),
        ] {
            let m = man("ed25519:aa", more);
            assert_eq!(may_be_given(&m), can, "{more}");
            assert_eq!(possible(&m, 0, true), can, "{more}");
            assert!(!possible(&m, 1, true) && !possible(&m, 0, false), "{more}");
        }
        let origin = "[origin]\nconverted_from=\"x.AppImage\"\nversion=\"1\"\nsha256=\"00\"\nsigned_by_upstream=false\n[permissions]\nhost=\"always\"\ninner_sandbox=\"chromium\"\ninner_sandbox_else=";
        for (otherwise, can) in [
            (Else::Ask, false),
            (Else::AsItIs, true),
            (Else::NoSandbox, true),
        ] {
            let m = man("ed25519:aa", &format!("{origin}\"{}\"\n", otherwise.name()));
            assert_eq!(may_be_given(&m), can, "{}", otherwise.name());
        }
    }

    #[test]
    fn an_app_with_web_pages_needs_the_test_of_the_system() {
        let file = |p: &str| Entry {
            path: p.into(),
            mode: 0o644,
            kind: crate::Kind::Dir,
            info: Default::default(),
        };
        let m = man("ed25519:aa", ASKS);
        let web = [file("opt/x/resources/app.asar")];
        assert!(!pages_protected_where(&m, &web, || false));
        assert!(pages_protected_where(&m, &web, || true));
        // An app without a web engine is not tried.
        assert!(pages_protected_where(&m, &[file("bin/x")], || panic!()));
    }
}
