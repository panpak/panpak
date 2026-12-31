// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the background job keeps for one app: `apps/<id>/update-state`. PANPAK-FORMAT.md section 6.7.
//!
//! A text file of `key=value` lines. Every value is a number or a short word, so a damaged or hand-edited file can at worst make the job run
//! earlier or later: it is never trusted for anything else (an unknown line is ignored, a bad number is zero).
use anyhow::Result;
use std::path::{Path, PathBuf};

pub const FILE: &str = "update-state";
/// Seconds in a day: the interval of the check and of the budget of the verification.
pub const DAY: u64 = 86_400;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BgState {
    /// When the last check of the update URL ended well (seconds since 1970).
    pub last_check: u64,
    /// The job is not due before this time.
    pub next_check: u64,
    /// Checks that failed one after the other (the backoff grows with it).
    pub failures: u32,
    /// The verification goes round the files of the installed version in the order of the signed index: the next one to check.
    pub cursor: u64,
    /// The day (seconds since 1970 divided by `DAY`) of `verified_bytes`.
    pub verify_day: u64,
    /// What the verification read on `verify_day`.
    pub verified_bytes: u64,
    /// When the verification came to the end of the files (a whole round).
    pub last_round: u64,
    /// Files found damaged and not repaired yet, and the first of them.
    pub damaged: u32,
    pub damaged_first: String,
    /// The root (12 hex digits) of the staged version that the user was told about, so that the notice is given once.
    pub notified: String,
    /// An update that needs a newer panpak (`NeedsNewer`): its version, what it needs (`format`, `runtime` or `feature`), the level it asks and the one of
    /// this panpak, and the `reader_stamp` of the panpak that saw it. Empty when the last check found no such update.
    pub needs_version: String,
    pub needs_kind: String,
    pub needs_level: u64,
    pub needs_have: u64,
    pub needs_stamp: String,
    /// The version of such an update that the user was told about, so that the notice is given once per version.
    pub needs_notified: String,
    /// When an update was refused because it is not of the author of the app, and the code of the error; 0 and empty after a check that ended well.
    pub refused_at: u64,
    pub refused_code: String,
    /// When a start in protected mode may look again for the version that ends it.
    pub protected_next: u64,
    /// The last of those searches ended because the disk is full, and the person was told.
    pub protected_full: bool,
}

/// In protected mode every start looks for the version that ends it, and not more often than this, in seconds.
pub const PROTECTED_EVERY: u64 = 600;
/// The same after a version that was downloaded and could not enter: it would be downloaded again.
pub const PROTECTED_AGAIN: u64 = 3600;

/// The app has a good new version, or is at the last one: the refusal of an earlier package is no longer the last word. Only a note, so no error.
pub fn forget_refusal(appdir: &Path) {
    if !read(appdir).refused_code.is_empty() {
        let _ = note(appdir, None, 0);
    }
}

/// [`BgState::note`] in the file, at once.
pub fn note(appdir: &Path, error: Option<&anyhow::Error>, now: u64) -> Result<()> {
    let mut s = read(appdir);
    s.note(error, now);
    write(appdir, &s)
}

/// What the daily job writes at its end. It read the state at its beginning, and a person may have updated the app since then: the refusal is the one that the file has now.
pub fn write_job(appdir: &Path, s: &BgState) -> Result<()> {
    let now = read(appdir);
    let mut s = s.clone();
    (s.refused_at, s.refused_code) = (now.refused_at, now.refused_code);
    write(appdir, &s)
}

/// What a search in protected mode writes at its end: only what it found. A repair, or a person, may have changed the rest since it began. `due`: the daily job was due when the search began,
/// and it still is, also when what made it so is what the search found.
pub fn write_search(appdir: &Path, found: BgState, due: Option<u64>) -> Result<()> {
    let now = read(appdir);
    let next_check = due.map_or(now.next_check, |d| now.next_check.min(d));
    let s = BgState {
        last_check: found.last_check,
        notified: found.notified,
        needs_version: found.needs_version,
        needs_kind: found.needs_kind,
        needs_level: found.needs_level,
        needs_have: found.needs_have,
        needs_stamp: found.needs_stamp,
        needs_notified: found.needs_notified,
        protected_next: found.protected_next,
        protected_full: found.protected_full,
        next_check,
        ..now
    };
    write(appdir, &s)
}

/// A week: how often an update that needs a newer panpak is checked again while this panpak does not change.
pub const WEEK: u64 = 7 * DAY;

impl BgState {
    /// Note how a check for an update ended. Only what a person must know is kept: a package that the author did not sign, or one that does not continue the installed version. No
    /// network, or a server that is busy, is no news, and does not take the last refusal away.
    pub fn note(&mut self, error: Option<&anyhow::Error>, now: u64) {
        match error {
            None => (self.refused_at, self.refused_code) = (0, String::new()),
            Some(e) if crate::refusal(e).is_some() => {
                (self.refused_at, self.refused_code) =
                    (now, crate::code_of(e, crate::ErrorCode::E4000).to_string());
            }
            Some(_) => {}
        }
    }
    /// Note an update that needs a newer panpak.
    pub fn set_needs(&mut self, n: &crate::NeedsNewer) {
        self.needs_version = clean_word(&n.version, 64);
        self.needs_kind = n.kind.word().to_string();
        self.needs_level = n.need;
        self.needs_have = n.have;
        self.needs_stamp = crate::reader_stamp();
    }
    /// The last check found an update it can read, or none.
    pub fn clear_needs(&mut self) {
        self.needs_version.clear();
        self.needs_kind.clear();
        self.needs_level = 0;
        self.needs_have = 0;
        self.needs_stamp.clear();
    }
    /// Is the job due at `now`? The hash of what this panpak reads is made only when an update needs a newer panpak (a few constants, no file).
    pub fn due_at(&self, now: u64) -> bool {
        self.next_check <= now
            || (!self.needs_version.is_empty() && self.needs_stamp != crate::reader_stamp())
    }
    /// May a start in protected mode look for an update at `now`? A time that is further than the longest wait is of a clock that was wrong.
    pub fn may_search(&self, now: u64) -> bool {
        self.protected_next <= now || self.protected_next - now > PROTECTED_AGAIN
    }
    /// An update needs a newer panpak, and this is still the panpak that saw it.
    pub fn needs_newer_now(&self) -> bool {
        !self.needs_version.is_empty() && self.needs_stamp == crate::reader_stamp()
    }
}

/// A value of one line: no control characters, no `=`, at most `max` characters.
fn clean_word(v: &str, max: usize) -> String {
    v.trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '=')
        .take(max)
        .collect()
}

pub fn path(appdir: &Path) -> PathBuf {
    appdir.join(FILE)
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn parse(text: &str) -> BgState {
    let mut s = BgState::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let n = || v.trim().parse::<u64>().unwrap_or(0);
        match k.trim() {
            "last_check" => s.last_check = n(),
            "next_check" => s.next_check = n(),
            "failures" => s.failures = n().min(1000) as u32,
            "cursor" => s.cursor = n(),
            "verify_day" => s.verify_day = n(),
            "verified_bytes" => s.verified_bytes = n(),
            "last_round" => s.last_round = n(),
            "damaged" => s.damaged = n().min(u32::MAX as u64) as u32,
            // A path of the tree, kept to say what is damaged: one line, no control characters.
            "damaged_first" => {
                s.damaged_first = v
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect()
            }
            "needs_version" => s.needs_version = clean_word(v, 64),
            "needs_kind" => {
                s.needs_kind = crate::NeedKind::from_word(v.trim())
                    .map(|k| k.word().to_string())
                    .unwrap_or_default()
            }
            "needs_level" => s.needs_level = n(),
            "needs_have" => s.needs_have = n(),
            "needs_stamp" => {
                s.needs_stamp = v
                    .trim()
                    .chars()
                    .filter(char::is_ascii_hexdigit)
                    .take(12)
                    .collect()
            }
            "needs_notified" => s.needs_notified = clean_word(v, 64),
            "refused_at" => s.refused_at = n(),
            "refused_code" => s.refused_code = clean_word(v, 12),
            "protected_next" => s.protected_next = n(),
            "protected_full" => s.protected_full = n() == 1,
            "notified" => {
                s.notified = v
                    .trim()
                    .chars()
                    .filter(char::is_ascii_hexdigit)
                    .take(12)
                    .collect()
            }
            _ => {}
        }
    }
    s
}

pub fn render(s: &BgState) -> String {
    let first: String = s
        .damaged_first
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    format!(
        "last_check={}\nnext_check={}\nfailures={}\ncursor={}\nverify_day={}\nverified_bytes={}\nlast_round={}\ndamaged={}\ndamaged_first={}\nnotified={}\nneeds_version={}\nneeds_kind={}\nneeds_level={}\nneeds_have={}\nneeds_stamp={}\nneeds_notified={}\nrefused_at={}\nrefused_code={}\nprotected_next={}\nprotected_full={}\n",
        s.last_check, s.next_check, s.failures, s.cursor, s.verify_day, s.verified_bytes, s.last_round, s.damaged, first, s.notified,
        clean_word(&s.needs_version, 64), s.needs_kind, s.needs_level, s.needs_have, s.needs_stamp, clean_word(&s.needs_notified, 64),
        s.refused_at, clean_word(&s.refused_code, 12), s.protected_next, u8::from(s.protected_full)
    )
}

/// The state, or the empty one (never checked) when there is none or it cannot be read.
pub fn read(appdir: &Path) -> BgState {
    std::fs::read_to_string(path(appdir))
        .map(|t| parse(&t))
        .unwrap_or_default()
}

pub fn write(appdir: &Path, s: &BgState) -> Result<()> {
    crate::durable::write_file(&path(appdir), render(s).as_bytes(), 0o644)
}

/// Is the job due for this app at `now`? The stub asks this before it starts one, so it reads one small file and nothing else. An update that needs a
/// newer panpak waits a week (a day while its notice was not shown), unless the panpak changed since (a short hash of a few constants, only when that line is there).
pub fn due(appdir: &Path, now: u64) -> bool {
    match std::fs::read_to_string(path(appdir)) {
        Ok(t) => parse(&t).due_at(now),
        Err(_) => true,
    }
}

/// When to try again after `failures` failures in a row: an hour, doubling, up to a day.
pub fn backoff(failures: u32) -> u64 {
    (3600u64 << failures.saturating_sub(1).min(5)).min(DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_goes_round_and_a_damaged_file_is_harmless() {
        let s = BgState {
            last_check: 5,
            next_check: 9,
            failures: 2,
            cursor: 77,
            verify_day: 3,
            verified_bytes: 1 << 20,
            last_round: 4,
            damaged: 1,
            damaged_first: "lib/a.so".into(),
            notified: "0123456789ab".into(),
            needs_version: "2.0 beta".into(),
            needs_kind: "format".into(),
            needs_level: 2,
            needs_have: 1,
            needs_stamp: "a1b2c3d4e5f6".into(),
            needs_notified: "2.0 beta".into(),
            refused_at: 1_798_000_000,
            refused_code: "PANPAK-E1001".into(),
            protected_next: 1_798_000_001,
            protected_full: true,
        };
        assert_eq!(parse(&render(&s)), s);
        let junk = parse("next_check=banana\n\0\nfailures=99999999999\ndamaged_first=a\x1b[31mb\nnotified=zz12\n=\nx");
        assert_eq!(junk.next_check, 0);
        assert_eq!(junk.failures, 1000, "a huge number is capped");
        assert_eq!(junk.damaged_first, "a[31mb");
        assert_eq!(junk.notified, "12");
    }

    #[test]
    fn an_update_that_needs_a_newer_panpak_waits_until_the_panpak_changes() {
        let n = crate::NeedsNewer {
            name: "A".into(),
            version: "3=x\u{1b}".into(),
            kind: crate::NeedKind::Runtime,
            need: 99,
            have: 1,
        };
        let mut s = BgState {
            next_check: 1000 + WEEK,
            ..Default::default()
        };
        s.set_needs(&n);
        assert_eq!(
            (s.needs_version.as_str(), s.needs_kind.as_str()),
            ("3x", "runtime"),
            "no '=' and no control character in a line"
        );
        assert!(
            s.needs_newer_now() && !s.due_at(1000),
            "the same panpak waits the week"
        );
        assert!(s.due_at(1000 + WEEK), "a week later it checks again");
        let back = parse(&render(&s));
        assert_eq!(back, s);
        s.needs_stamp = "000000000000".into();
        assert!(
            s.due_at(1000) && !s.needs_newer_now(),
            "another panpak checks at once, and says nothing of it"
        );
        s.clear_needs();
        assert!(!s.needs_newer_now() && s.needs_version.is_empty() && !s.due_at(1000));
        assert_eq!(
            parse("needs_kind=banana\n").needs_kind,
            "",
            "an unknown kind is no kind"
        );
        assert_eq!(crate::reader_stamp().len(), 12);
        assert_eq!(crate::reader_stamp(), crate::reader_stamp());
    }

    #[test]
    fn a_start_in_protected_mode_looks_at_most_every_ten_minutes() {
        let mut s = BgState::default();
        assert!(s.may_search(now()), "never tried");
        s.protected_next = 5000 + PROTECTED_EVERY;
        assert!(!s.may_search(5000) && !s.may_search(5000 + PROTECTED_EVERY - 1));
        assert!(s.may_search(5000 + PROTECTED_EVERY));
        s.protected_next = 5000 + PROTECTED_AGAIN;
        assert!(!s.may_search(5000));
        assert!(s.may_search(4999), "the clock was put back");
    }

    #[test]
    fn a_search_writes_only_what_it_found_and_leaves_the_daily_job_due() {
        let d = std::env::temp_dir().join(format!("panpak-bgstate-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // Due because this panpak is another one than the one that saw the update; and a file was damaged.
        let mut began = BgState {
            next_check: 9000,
            damaged: 1,
            damaged_first: "a".into(),
            needs_version: "3".into(),
            needs_stamp: "000000000000".into(),
            ..Default::default()
        };
        assert!(began.due_at(1000));
        // A repair ended meanwhile.
        write(
            &d,
            &BgState {
                damaged: 0,
                damaged_first: String::new(),
                cursor: 7,
                ..began.clone()
            },
        )
        .unwrap();
        began.protected_next = 1600;
        began.last_check = 1000;
        began.clear_needs();
        write_search(&d, began.clone(), Some(1000)).unwrap();
        let s = read(&d);
        assert_eq!((s.damaged, s.cursor), (0, 7));
        assert_eq!((s.protected_next, s.last_check), (1600, 1000));
        assert!(s.needs_version.is_empty() && s.due_at(1000));
        // Not due: the time of the daily job stays.
        write_search(&d, began, None).unwrap();
        assert_eq!(read(&d).next_check, 1000);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_backoff_doubles_to_a_day() {
        assert_eq!(
            [backoff(1), backoff(2), backoff(3), backoff(6), backoff(40)],
            [3600, 7200, 14400, DAY, DAY]
        );
    }
}
