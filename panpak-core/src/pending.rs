// SPDX-License-Identifier: MIT OR Apache-2.0
//! An update that is ready and waits to be applied. PANPAK-FORMAT.md section 6.6.
//!
//! `panpak update --stage` (and an `update`, or an `install` over another version, when a copy of the app is running) downloads and builds a new version without
//! changing what the app runs: its record is in `packages/`, its tree is made, and `apps/<id>/pending` names the record. The version is applied
//! (`current` moves to it) by `panpak apply`, which the stub runs at the start of the app when no copy runs, or by `panpak update` when the user is
//! there. `apps/<id>/pending-state` says whether the version asks for permissions that the installed one did not have: then it is not applied
//! until the user accepts them.
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The link that names the staged record, in `apps/<id>/`.
pub const LINK: &str = "pending";
/// The file that says what the staged version waits for.
pub const STATE: &str = "pending-state";

/// What the staged version waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    /// It asks for permissions that the installed version did not have: only the user can apply it.
    pub needs_accept: bool,
    /// It opens the abstract sockets of the session, and the installed version does not (`permissions::render_added`): part of what is asked.
    pub sockets: bool,
    /// The version carries the mark of a security update (`record::security_mark`).
    pub security: bool,
    /// The person accepted those permissions while a copy of the app was running (`accept`): the version is applied when no copy runs, and nobody asks again. Read from the
    /// file only when it holds for the version that is staged now over the version that is installed now.
    pub accepted: bool,
}

impl State {
    /// It waits for an answer of the person.
    pub fn waits(&self) -> bool {
        self.needs_accept && !self.accepted
    }
}

pub fn link_path(appdir: &Path) -> PathBuf {
    appdir.join(LINK)
}

pub fn state_path(appdir: &Path) -> PathBuf {
    appdir.join(STATE)
}

/// The record that is staged, if any.
pub fn staged_record(appdir: &Path) -> Option<PathBuf> {
    crate::durable::resolve_link(&link_path(appdir)).ok()
}

pub fn read_state(appdir: &Path) -> Option<State> {
    let text = std::fs::read_to_string(state_path(appdir)).ok()?;
    let has = |k: &str| text.lines().any(|l| l.trim() == k);
    let yes = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("accepted="))
        .filter(|v| v.len() > 1);
    Some(State {
        needs_accept: has("needs_accept=1"),
        sockets: has("session_sockets=1"),
        security: has("security=1"),
        accepted: yes.is_some_and(|v| versions(appdir).is_some_and(|now| now == v)),
    })
}

/// The staged and the installed record, by their hashes: what a yes is given for, and what a front end offers.
pub fn versions(appdir: &Path) -> Option<String> {
    let hash = |link: &str| {
        let rec = crate::durable::resolve_link(&appdir.join(link)).ok()?;
        Some(blake3::hash(&std::fs::read(rec).ok()?).to_hex())
    };
    Some(format!("{}:{}", hash(LINK)?, hash("current")?))
}

fn write(
    appdir: &Path,
    needs_accept: bool,
    sockets: bool,
    security: bool,
    accepted: &str,
) -> Result<()> {
    crate::durable::write_file(
        &state_path(appdir),
        format!(
            "needs_accept={}\nsession_sockets={}\nsecurity={}\naccepted={accepted}\n",
            u8::from(needs_accept),
            u8::from(sockets),
            u8::from(security)
        )
        .as_bytes(),
        0o644,
    )
}

/// What a version waits for, written before the link that stages it. It never holds a yes: that is `accept`, after the link.
pub fn write_state(appdir: &Path, needs_accept: bool, sockets: bool, security: bool) -> Result<()> {
    write(appdir, needs_accept, sockets, security, "0")
}

/// The person accepted the new permissions of the version that is staged now, over the installed one. The yes holds for these two records only: another staging, a rollback
/// or a stop between two writes leaves a yes that counts for nothing, and the question is asked again. Call it under the lock of the app.
pub fn accept(appdir: &Path) -> Result<()> {
    let s = read_state(appdir).context("no version is staged")?;
    let both = versions(appdir).context("the staged or the installed record cannot be read")?;
    write(appdir, s.needs_accept, s.sockets, s.security, &both)
}

/// Take the staged version away (the link and its state). Nothing else: the record and the tree stay for whoever names them.
pub fn clear(appdir: &Path) -> Result<()> {
    for p in [link_path(appdir), state_path(appdir)] {
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("remove {}", p.display())),
        }
    }
    crate::durable::fsync_dir(appdir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_goes_round_and_clear_takes_both_away() {
        let d = std::env::temp_dir().join(format!("panpak-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(read_state(&d), None);
        write_state(&d, true, true, false).unwrap();
        let state = |needs_accept, sockets, security, accepted| {
            Some(State {
                needs_accept,
                sockets,
                security,
                accepted,
            })
        };
        assert_eq!(read_state(&d), state(true, true, false, false));
        assert!(accept(&d).is_err(), "no record is staged");
        write_state(&d, false, false, true).unwrap();
        assert_eq!(read_state(&d), state(false, false, true, false));
        std::os::unix::fs::symlink("../packages/x.rec", link_path(&d)).unwrap();
        assert_eq!(
            staged_record(&d).unwrap(),
            d.parent().unwrap().join("packages/x.rec"),
            "a relative link is read as the path it names"
        );
        clear(&d).unwrap();
        clear(&d).unwrap();
        assert!(staged_record(&d).is_none() && read_state(&d).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_yes_holds_for_the_two_versions_that_it_was_given_for_and_no_other() {
        let d = std::env::temp_dir().join(format!("panpak-pending-yes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for r in ["v1", "v2", "v3"] {
            std::fs::write(d.join(r), r).unwrap();
        }
        let link = |name: &str, to: &str| {
            let _ = std::fs::remove_file(d.join(name));
            std::os::unix::fs::symlink(to, d.join(name)).unwrap();
        };
        link("current", "v1");
        link(LINK, "v2");
        write_state(&d, true, false, false).unwrap();
        assert!(read_state(&d).unwrap().waits());
        accept(&d).unwrap();
        let yes = || read_state(&d).unwrap().accepted;
        assert!(yes() && !read_state(&d).unwrap().waits());
        link(LINK, "v3");
        assert!(!yes(), "another version is staged");
        link(LINK, "v2");
        link("current", "v3");
        assert!(!yes(), "another version is installed");
        link("current", "v1");
        assert!(yes());
        std::fs::write(d.join("v2"), "other").unwrap();
        assert!(!yes(), "the record changed");
        // The form of before, which named no version.
        std::fs::write(state_path(&d), "needs_accept=1\nsecurity=0\naccepted=1\n").unwrap();
        assert!(!yes());
        let _ = std::fs::remove_dir_all(&d);
    }
}
