// SPDX-License-Identifier: MIT OR Apache-2.0
//! The consent to start a package converted from an AppImage without isolation, on a system without the isolated view (PANPAK-FORMAT.md §7.9).
//! It is one file of the folder of the app in the store, `apps/<id>/outside`, which the app cannot write: when it is there, the person allowed
//! it. It holds the time of the consent (seconds since 1970, as text), for `doctor`. The stub writes it after a yes to its question, `panpak
//! allow` writes it, `panpak deny` takes it away, and `panpak remove` takes it away with the folder. It does not depend on the version: an
//! update keeps it.

use anyhow::{Context, Result};
use std::path::Path;

/// The name of the file in the folder of the app.
pub const FILE: &str = "outside";

/// Whether the package starts on a system without the isolated view (PANPAK-FORMAT.md §7.9): it is converted from an AppImage (`[origin]`),
/// it does not keep a sandbox of its own (`inner_sandbox`) that it cannot start without (`inner_sandbox::goes_on`), and none of its programs looks for its loader under `/t` (`under_t`, from
/// `interp::programs_in_tree`), which exists only in the view. The stub refuses every other package there before it asks anything, so only
/// these are shown as packages that ask, and only these can be allowed.
pub fn starts_without_view(man: &crate::Manifest, under_t: usize) -> bool {
    may_start_without_view(man) && under_t == 0
}

/// The part of `starts_without_view` that the manifest alone decides: a caller counts the programs under `/t` (which reads the tree) only when
/// this holds.
pub fn may_start_without_view(man: &crate::Manifest) -> bool {
    man.origin.is_some()
        && (crate::inner_sandbox::of(man).is_none() || crate::inner_sandbox::goes_on(man))
}

/// Whether the person allowed the app: the file is there, as a regular file (a link does not count).
pub fn is_allowed(appdir: &Path) -> bool {
    std::fs::symlink_metadata(appdir.join(FILE)).is_ok_and(|m| m.file_type().is_file())
}

/// When the person allowed the app (seconds since 1970), if the file is there and holds a time.
pub fn allowed_at(appdir: &Path) -> Option<u64> {
    if !is_allowed(appdir) {
        return None;
    }
    let text = std::fs::read_to_string(appdir.join(FILE)).ok()?;
    text.trim().parse().ok()
}

/// Write the consent, whole or not at all.
pub fn allow(appdir: &Path) -> Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    crate::durable::write_file(&appdir.join(FILE), format!("{now}\n").as_bytes(), 0o644)
}

/// Take the consent away. False when there was none.
pub fn deny(appdir: &Path) -> Result<bool> {
    let p = appdir.join(FILE);
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("remove {}", p.display())),
    }
}

/// Only these answers mean yes, in English and in Italian; anything else, the empty line included, is no.
pub fn is_yes(answer: &str) -> bool {
    matches!(
        answer.trim().to_lowercase().as_str(),
        "y" | "yes" | "s" | "si" | "sì"
    )
}

/// The local date of a time (seconds since 1970), as `YYYY-MM-DD`.
pub fn local_date(secs: u64) -> String {
    // The type of `t` comes from `localtime_r` (64 bits on the targets of Panpak); naming the alias of libc is deprecated on musl.
    let Ok(t) = secs.try_into() else {
        return "?".to_string();
    };
    // SAFETY: a plain C struct of integers; localtime_r writes only into it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return "?".to_string();
    }
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_consent_is_a_regular_file_that_allow_writes_and_deny_takes_away() {
        let d = std::env::temp_dir().join(format!("panpak-outside-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!is_allowed(&d) && allowed_at(&d).is_none());
        assert!(!deny(&d).unwrap());
        allow(&d).unwrap();
        assert!(is_allowed(&d));
        assert!(allowed_at(&d).is_some_and(|t| t > 1_700_000_000));
        assert!(deny(&d).unwrap());
        assert!(!is_allowed(&d));
        // A link is not a consent, wherever it points.
        std::fs::write(d.join("target"), "1\n").unwrap();
        std::os::unix::fs::symlink(d.join("target"), d.join(FILE)).unwrap();
        assert!(!is_allowed(&d) && allowed_at(&d).is_none());
    }

    #[test]
    fn only_a_clear_yes_is_yes() {
        for y in ["y", "yes", "Y", "YES", "s", "si", "Sì", "  yes\n"] {
            assert!(is_yes(y), "{y:?}");
        }
        for n in ["", "\n", "n", "no", "ye", "yess", "ok", "y es", "1"] {
            assert!(!is_yes(n), "{n:?}");
        }
        assert_eq!(local_date(0).len(), 10);
    }
}
