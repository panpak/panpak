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
        // It does not come back after a power loss.
        Ok(()) => crate::durable::fsync_dir(appdir).map(|()| true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("remove {}", p.display())),
    }
}

/// The local date of a time (seconds since 1970), as the language of the person writes it; empty when it cannot be told.
pub fn local_date(secs: u64) -> String {
    local(secs).map_or_else(String::new, |t| t.0)
}

/// The local date as [`local_date`], and the time as `14:05`.
fn local(secs: u64) -> Option<(String, String)> {
    let tm = local_time(secs)?;
    let date = crate::i18n::fill(
        &crate::i18n::tr(crate::messages::DATE),
        &[
            ("year", format!("{:04}", tm.tm_year + 1900)),
            ("month", format!("{:02}", tm.tm_mon + 1)),
            ("day", format!("{:02}", tm.tm_mday)),
        ],
    );
    Some((date, format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)))
}

fn local_time(secs: u64) -> Option<libc::tm> {
    // The type of `t` comes from `localtime_r` (64 bits on the targets of Panpak); naming the alias of libc is deprecated on musl.
    let t = secs.try_into().ok()?;
    // SAFETY: a plain C struct of integers; localtime_r writes only into it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return None;
    }
    Some(tm)
}

/// The local day of a time, as year, month from 1 and day, and the hour, the minute and the second.
pub fn local_day(secs: u64) -> Option<([i32; 3], [i32; 3])> {
    let tm = local_time(secs)?;
    let day = [tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday];
    Some((day, [tm.tm_hour, tm.tm_min, tm.tm_sec]))
}

/// The names of two builds of a program: their versions, and when these are the same also the date and the time of each build.
pub fn two_builds(a: (&str, Option<u64>), b: (&str, Option<u64>)) -> [String; 2] {
    let same = a.0 == b.0;
    [a, b].map(|(version, built)| match built.and_then(local) {
        Some((date, time)) if same => format!("{version} ({date} {time})"),
        _ => version.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_builds_of_a_version_are_told_apart_by_their_dates() {
        let (a, b) = (1_766_000_000, 1_766_003_600);
        let [x, y] = two_builds(("0.1.0", Some(a)), ("0.1.0", Some(b)));
        assert!(x != y && x.starts_with("0.1.0 (") && y.contains(&local_date(b)));
        assert_eq!(
            two_builds(("0.1.0", Some(a)), ("0.2.0", Some(b))),
            ["0.1.0", "0.2.0"]
        );
        assert_eq!(two_builds(("1", None), ("1", Some(a)))[0], "1");
    }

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
}
