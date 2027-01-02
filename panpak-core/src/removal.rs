// SPDX-License-Identifier: MIT OR Apache-2.0
//! The journal of a removal: what `panpak remove` still has to delete from the shared parts of the
//! store once the folder of the app has been moved aside. The journal sits inside that folder, so a
//! removal that was interrupted is finished by the next panpak command from this file alone.
//! Layout and rules: PANPAK-FORMAT.md §9.6.
use crate::{space::Space, validate_app_id, ErrorCode};
use anyhow::Result;

/// First line of the journal.
pub const JOURNAL_MAGIC: &str = "panpak-removal 1";
/// Name of the journal inside the moved folder.
pub const JOURNAL_FILE: &str = "journal";
/// A journal is read up to this size and these many lines.
pub const MAX_JOURNAL_BYTES: usize = 1 << 20;
pub const MAX_JOURNAL_LINES: usize = 10_000;

/// What a removal has still to do.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Journal {
    pub app_id: String,
    /// File names in `packages/` that belong to the app.
    pub packages: Vec<String>,
    /// Tree roots (64 lower-case hex digits) that the app used: removed from `trees/` and `farms/`
    /// unless a package that stays uses them too.
    pub roots: Vec<String>,
    /// The space whose data the person chose to delete too (§6.11). None: the data stay.
    pub data: Option<Space>,
    /// The key of the owner of those data when the person chose: they are deleted later only if they are still of that one.
    pub owner: Option<String>,
}

/// In the folder of an interrupted removal: the app was installed, or started from its file, after it, so the data are not deleted any more.
pub const DATA_USED: &str = "used";

/// An install of `id`, or a start of its package file: a removal that was interrupted before it deleted the data does not do it later. Call it with the lock of the app or of its copies, which
/// the end of that removal wants too. There is nothing to do on nearly every computer.
pub fn data_are_used(store: &std::path::Path, id: &str) {
    let of = format!("{id}.");
    let entries = std::fs::read_dir(store.join("removing"));
    for e in entries.into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&of) {
            let mark = e.path().join(DATA_USED);
            if let Err(e) = std::fs::File::create(&mark) {
                eprintln!("panpak: cannot write {}: {e}", mark.display());
            }
        }
    }
}

/// The temporary file of a record that was being written (`<record>.tmp<process number>`): what a kill leaves, and nothing else.
pub fn is_record_tmp(n: &str) -> bool {
    n.rsplit_once(".rec.tmp")
        .is_some_and(|(_, d)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// A record file name as the store writes it: `<id>@<version>@<root>.rec`, plain characters only (`%` is the escape of a version).
pub fn valid_package_name(n: &str) -> bool {
    n.len() <= 255
        && (n.ends_with(".rec") || is_record_tmp(n))
        && !n.starts_with('.')
        && n.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+' | b'@' | b'%')
        })
        && !n.contains("..")
}

pub fn valid_root(r: &str) -> bool {
    r.len() == 64
        && r.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Journal {
    pub fn render(&self) -> String {
        let mut s = format!("{JOURNAL_MAGIC}\napp {}\n", self.app_id);
        for p in &self.packages {
            s.push_str(&format!("package {p}\n"));
        }
        for r in &self.roots {
            s.push_str(&format!("root {r}\n"));
        }
        if let Some(d) = &self.data {
            s.push_str(&format!("data {}\n", d.name()));
        }
        if let Some(o) = &self.owner {
            s.push_str(&format!("owner {o}\n"));
        }
        s
    }

    /// Read a journal. Anything that is not exactly the format is an error: the names it lists are
    /// deleted from the store, so they are checked here, not trusted.
    pub fn parse(bytes: &[u8]) -> Result<Journal> {
        let bad =
            |m: &str| crate::coded(ErrorCode::E2003, format!("unreadable removal journal: {m}"));
        if bytes.len() > MAX_JOURNAL_BYTES {
            return Err(bad("too large"));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| bad("not UTF-8"))?;
        let mut lines = text.lines();
        if lines.next() != Some(JOURNAL_MAGIC) {
            return Err(bad("wrong first line"));
        }
        let mut j = Journal::default();
        let mut have_app = false;
        for (i, line) in lines.enumerate() {
            if i >= MAX_JOURNAL_LINES {
                return Err(bad("too many lines"));
            }
            let (key, val) = line
                .split_once(' ')
                .ok_or_else(|| bad("a line without a value"))?;
            match key {
                "app" => {
                    if have_app {
                        return Err(bad("two app lines"));
                    }
                    validate_app_id(val).map_err(|_| bad("invalid app id"))?;
                    j.app_id = val.to_string();
                    have_app = true;
                }
                "package" => {
                    if !valid_package_name(val) {
                        return Err(bad("invalid package name"));
                    }
                    if !j.packages.iter().any(|p| p == val) {
                        j.packages.push(val.to_string());
                    }
                }
                "root" => {
                    if !valid_root(val) {
                        return Err(bad("invalid tree root"));
                    }
                    if !j.roots.iter().any(|r| r == val) {
                        j.roots.push(val.to_string());
                    }
                }
                "data" => {
                    let space = Space::parse(val).ok_or_else(|| bad("invalid name of the data"))?;
                    if j.data.replace(space).is_some() {
                        return Err(bad("two data lines"));
                    }
                }
                // Only compared, never used as a key. Panpak writes none with a control character: the file is damaged.
                "owner" => {
                    if val.chars().any(char::is_control) {
                        return Err(bad("invalid owner"));
                    }
                    if j.owner.replace(val.to_string()).is_some() {
                        return Err(bad("two owner lines"));
                    }
                }
                _ => return Err(bad("unknown line")),
            }
        }
        if !have_app {
            return Err(bad("no app line"));
        }
        if j.data.as_ref().is_some_and(|d| d.id() != j.app_id) {
            return Err(bad("the data of another app"));
        }
        Ok(j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Journal {
        Journal {
            app_id: "org.example.app".into(),
            packages: vec!["org.example.app@1.0@0123456789ab.rec".into()],
            roots: vec!["a".repeat(64)],
            data: None,
            owner: None,
        }
    }

    #[test]
    fn an_owner_with_a_control_character_is_a_damaged_journal() {
        // The last line has no end, so its `\r` is a part of the value; found by the fuzz target.
        for end in ["\r", "\u{1}", "x\u{7f}\n"] {
            let text = format!("{JOURNAL_MAGIC}\napp org.example.app\nowner c{end}");
            assert!(Journal::parse(text.as_bytes()).is_err(), "{end:?}");
        }
        let j = sample();
        assert_eq!(Journal::parse(j.render().as_bytes()).unwrap(), j);
    }

    #[test]
    fn the_choice_on_the_data_is_of_this_app() {
        let with = |d: &str| {
            let text = format!("{}data {d}\n", sample().render());
            Journal::parse(text.as_bytes())
        };
        let mine = with("org.example.app@0123456789abcdef").unwrap();
        assert_eq!(
            mine.data.as_ref().unwrap().name(),
            "org.example.app@0123456789abcdef"
        );
        assert_eq!(Journal::parse(mine.render().as_bytes()).unwrap(), mine);
        for bad in [
            "org.example.other",
            "../x",
            "org.example.app\ndata org.example.app",
        ] {
            assert!(with(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_journal_survives_a_round_trip() {
        let j = sample();
        assert_eq!(Journal::parse(j.render().as_bytes()).unwrap(), j);
    }

    #[test]
    fn the_temporary_file_of_a_record_is_a_name_of_the_store_too() {
        assert!(valid_package_name(
            "org.example.app-1.0-0123456789ab.rec.tmp12794"
        ));
        assert!(is_record_tmp("a.b-1-ab.rec.tmp1"));
        for n in [
            "a.b-1-ab.rec.tmp",
            "a.b-1-ab.rec.tmpx",
            "a.b-1-ab.rec.tmp1/../x",
            "a.b-1-ab.panpak.tmp1",
            "a.b.tmp1",
        ] {
            assert!(!valid_package_name(n), "{n}");
        }
    }

    #[test]
    fn names_that_could_leave_the_folder_are_refused() {
        for p in [
            "../x.rec",
            "a/b.rec",
            "/etc/passwd.rec",
            ".hidden.rec",
            "a..b.rec",
            "x",
            "x.rec\n",
            "a b.panpak",
            "",
        ] {
            let t = format!("{JOURNAL_MAGIC}\napp org.example.app\npackage {p}\n");
            assert!(Journal::parse(t.as_bytes()).is_err(), "{p:?}");
        }
        for r in [
            "",
            "abc",
            &"A".repeat(64),
            &"g".repeat(64),
            &"a".repeat(65),
            "../../x",
        ] {
            let t = format!("{JOURNAL_MAGIC}\napp org.example.app\nroot {r}\n");
            assert!(Journal::parse(t.as_bytes()).is_err(), "{r:?}");
        }
    }

    #[test]
    fn the_format_is_strict() {
        let ok = sample().render();
        assert!(Journal::parse(
            ok.replace("panpak-removal 1", "panpak-removal 2")
                .as_bytes()
        )
        .is_err());
        assert!(Journal::parse(format!("{ok}extra line\n").as_bytes()).is_err());
        assert!(Journal::parse(format!("{ok}app org.example.other\n").as_bytes()).is_err());
        assert!(Journal::parse(format!("{JOURNAL_MAGIC}\npackage x.rec\n").as_bytes()).is_err());
        assert!(Journal::parse(b"").is_err());
        assert!(Journal::parse(&[0xff, 0xfe]).is_err());
        assert!(Journal::parse(&vec![b'x'; MAX_JOURNAL_BYTES + 1]).is_err());
    }

    #[test]
    fn duplicates_are_kept_once() {
        let t = format!("{JOURNAL_MAGIC}\napp org.example.app\npackage a.rec\npackage a.rec\n");
        assert_eq!(Journal::parse(t.as_bytes()).unwrap().packages.len(), 1);
    }
}
