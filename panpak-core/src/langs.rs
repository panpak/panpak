// SPDX-License-Identifier: MIT OR Apache-2.0
//! The translations of a tree by language (PANPAK-FORMAT.md §7.8). The regular files `share/locale/<L>/LC_MESSAGES/<name>.mo` at the root of a tree
//! form the group of the language `<l>`, the part of `<L>` before the first `_`, `.` or `@` (`pt_BR` is `pt`, `sr@latin` is `sr`). A reader may leave
//! out the groups of the languages that the person does not use: a `.mo` that is missing only leaves the original text (gettext). English is always
//! written. The groups that a tree has are listed beside it, in `trees/<root>.langs`; a tree without that file has every group (a tree made before).

use std::collections::BTreeSet;
use std::path::{Component, Path};

/// The languages of a tree: every one, or a set of groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Langs {
    All,
    Some(BTreeSet<String>),
}

/// The group of a path of a tree, if it is a translation file of the rule above.
pub fn group_of(path: &Path) -> Option<String> {
    let parts: Vec<&str> = path
        .components()
        .map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<&str>>>()?;
    match parts.as_slice() {
        ["share", "locale", lang, "LC_MESSAGES", name]
            if name.ends_with(".mo") && name.len() > 3 =>
        {
            let l = lang.split(['_', '.', '@']).next().unwrap_or("");
            (!l.is_empty()).then(|| l.to_string())
        }
        _ => None,
    }
}

impl Langs {
    /// Whether a file at `path` is written: it is not a translation, or its language is in the set.
    pub fn keeps(&self, path: &Path) -> bool {
        match (self, group_of(path)) {
            (_, None) | (Langs::All, _) => true,
            (Langs::Some(set), Some(g)) => set.contains(&g),
        }
    }

    /// Whether an entry of an index is written: only a regular file can be left out (a folder or a link at a translation path is always written).
    pub fn keeps_entry(&self, path: &Path, is_file: bool) -> bool {
        !is_file || self.keeps(path)
    }

    /// Whether `want` asks for a group that the index has (`present`, see `groups_in`) and this set (the groups of a tree) lacks. A language that the
    /// package does not translate is never missing.
    pub fn lacks_any(&self, want: &Langs, present: &BTreeSet<String>) -> bool {
        !self.missing(want, present).is_empty()
    }

    /// The groups of `present` that `want` asks for and this list does not have.
    pub fn missing(&self, want: &Langs, present: &BTreeSet<String>) -> BTreeSet<String> {
        present
            .iter()
            .filter(|g| {
                let asked = match want {
                    Langs::All => true,
                    Langs::Some(w) => w.contains(*g),
                };
                let has = match self {
                    Langs::All => true,
                    Langs::Some(h) => h.contains(*g),
                };
                asked && !has
            })
            .cloned()
            .collect()
    }

    /// Both sets together (what a tree keeps when a new language comes).
    pub fn union(&self, other: &Langs) -> Langs {
        match (self, other) {
            (Langs::Some(a), Langs::Some(b)) => Langs::Some(a.union(b).cloned().collect()),
            _ => Langs::All,
        }
    }

    /// Whether every group of `other` is in this one.
    pub fn covers(&self, other: &Langs) -> bool {
        match (self, other) {
            (Langs::All, _) => true,
            (Langs::Some(_), Langs::All) => false,
            (Langs::Some(a), Langs::Some(b)) => b.is_subset(a),
        }
    }

    /// The text of `trees/<root>.langs` and of the argument of `prepare --languages`: `*`, or the groups separated by commas.
    pub fn to_arg(&self) -> String {
        match self {
            Langs::All => "*".to_string(),
            Langs::Some(set) => set.iter().cloned().collect::<Vec<_>>().join(","),
        }
    }

    /// The other way (`;` separates as well as `,`); a group is lowercase ASCII letters, 2 to 8 of them. `en` is always in it.
    pub fn from_arg(s: &str) -> Option<Langs> {
        let s = s.trim();
        if s == "*" {
            return Some(Langs::All);
        }
        let mut set: BTreeSet<String> = BTreeSet::new();
        for g in s.split([',', ';']).map(str::trim).filter(|g| !g.is_empty()) {
            if !(2..=8).contains(&g.len()) || !g.bytes().all(|b| b.is_ascii_lowercase()) {
                return None;
            }
            set.insert(g.to_string());
        }
        set.insert("en".to_string());
        Some(Langs::Some(set))
    }
}

/// The groups that an index has: those of its regular files at a translation path (`paths` gives each path and whether it is a regular file).
pub fn groups_in<'a>(paths: impl Iterator<Item = (&'a Path, bool)>) -> BTreeSet<String> {
    paths
        .filter(|(_, f)| *f)
        .filter_map(|(p, _)| group_of(p))
        .collect()
}

/// The file beside a tree that lists its groups.
pub fn langs_path(trees: &Path, root_hex: &str) -> std::path::PathBuf {
    trees.join(format!("{root_hex}.langs"))
}

/// The groups of a tree: `All` when the file is not there (a tree made before) or cannot be read as a list.
pub fn read_tree_langs(trees: &Path, root_hex: &str) -> Langs {
    std::fs::read_to_string(langs_path(trees, root_hex))
        .ok()
        .filter(|t| t.len() <= 64 * 1024)
        .and_then(|s| Langs::from_arg(&s))
        .unwrap_or(Langs::All)
}

/// The group of a locale name (`it_IT.UTF-8` is `it`); none for `C`, `POSIX` and what is not a language.
fn group_of_locale(name: &str) -> Option<String> {
    let l = name
        .trim()
        .split(['_', '.', '@'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if l == "c"
        || l == "posix"
        || !(2..=8).contains(&l.len())
        || !l.bytes().all(|b| b.is_ascii_lowercase())
    {
        return None;
    }
    Some(l)
}

/// The values of the keys `LANG`, `LANGUAGE` and `LC_MESSAGES` in a file of the system (`/etc/locale.conf`, `/etc/default/locale`).
fn from_conf(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((k, v)) = line.trim().split_once('=') else {
            continue;
        };
        if matches!(k.trim(), "LANG" | "LANGUAGE" | "LC_MESSAGES" | "LC_ALL") {
            out.extend(v.trim().trim_matches('"').split(':').map(str::to_string));
        }
    }
    out
}

/// The languages of the person: English; the variables of this process in the order of gettext (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`); the
/// language of the system (`/etc/locale.conf`, `/etc/default/locale`); and the languages of the account (`Language=`, `Languages=` of
/// AccountsService), when the file can be read. `env` gives a variable (the process environment, or a test's).
pub fn user_langs(env: &dyn Fn(&str) -> Option<String>, etc: &Path) -> Langs {
    let mut names: Vec<String> = Vec::new();
    if let Some(l) = env("LANGUAGE") {
        names.extend(l.split(':').map(str::to_string));
    }
    for k in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(v) = env(k) {
            names.push(v);
        }
    }
    for f in ["etc/locale.conf", "etc/default/locale"] {
        if let Ok(t) = std::fs::read_to_string(etc.join(f)) {
            names.extend(from_conf(&t));
        }
    }
    if let Some(user) = env("USER") {
        if !user.is_empty() && !user.contains('/') {
            if let Ok(t) =
                std::fs::read_to_string(etc.join("var/lib/AccountsService/users").join(&user))
            {
                for line in t.lines() {
                    if let Some(v) = line
                        .strip_prefix("Language=")
                        .or_else(|| line.strip_prefix("Languages="))
                    {
                        names.extend(v.split([';', ':']).map(str::to_string));
                    }
                }
            }
        }
    }
    let mut set: BTreeSet<String> = names.iter().filter_map(|n| group_of_locale(n)).collect();
    set.insert("en".to_string());
    Langs::Some(set)
}

/// The languages of the person who runs this program: the setting `translations.languages` when there is one, else those of `user_langs`, read
/// from this process and from the system.
pub fn current_user_langs() -> Langs {
    if let Some(l) = crate::config::load()
        .languages
        .as_deref()
        .and_then(Langs::from_arg)
    {
        return l;
    }
    user_langs(
        &|k| std::env::var(k).ok().filter(|v| !v.is_empty()),
        Path::new("/"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_group_of_a_path_is_the_language_of_a_translation_file_at_the_root() {
        assert_eq!(
            group_of(Path::new("share/locale/it/LC_MESSAGES/gtk40.mo")).as_deref(),
            Some("it")
        );
        assert_eq!(
            group_of(Path::new("share/locale/pt_BR/LC_MESSAGES/glib20.mo")).as_deref(),
            Some("pt")
        );
        assert_eq!(
            group_of(Path::new("share/locale/sr@latin/LC_MESSAGES/x.mo")).as_deref(),
            Some("sr")
        );
        // Not at the root, not a .mo, not under LC_MESSAGES, a folder: not a group.
        assert_eq!(
            group_of(Path::new("usr/share/locale/it/LC_MESSAGES/gtk40.mo")),
            None
        );
        assert_eq!(
            group_of(Path::new("share/locale/it/LC_MESSAGES/README")),
            None
        );
        assert_eq!(group_of(Path::new("share/locale/it/LC_TIME/x.mo")), None);
        assert_eq!(group_of(Path::new("share/locale/it/LC_MESSAGES")), None);
        assert_eq!(group_of(Path::new("share/locale/it/LC_MESSAGES/.mo")), None);
    }

    #[test]
    fn a_set_keeps_its_languages_english_and_every_other_file() {
        let l = Langs::from_arg("it").unwrap();
        assert_eq!(l.to_arg(), "en,it");
        assert!(l.keeps(Path::new("share/locale/it_CH/LC_MESSAGES/a.mo")));
        assert!(l.keeps(Path::new("share/locale/en_GB/LC_MESSAGES/a.mo")));
        assert!(!l.keeps(Path::new("share/locale/de/LC_MESSAGES/a.mo")));
        assert!(l.keeps(Path::new("lib/libgtk-4.so.1")));
        assert!(Langs::All.keeps(Path::new("share/locale/de/LC_MESSAGES/a.mo")));
        assert!(l.keeps_entry(Path::new("share/locale/de/LC_MESSAGES/a.mo"), false));
        assert!(!l.keeps_entry(Path::new("share/locale/de/LC_MESSAGES/a.mo"), true));
        assert_eq!(Langs::from_arg("*"), Some(Langs::All));
        assert_eq!(Langs::from_arg("it,../x"), None);
        assert_eq!(Langs::from_arg("IT"), None);
        assert_eq!(Langs::from_arg("de;it").unwrap().to_arg(), "de,en,it");
        let de = Langs::from_arg("de").unwrap();
        assert!(!l.covers(&de));
        assert!(l.union(&de).covers(&de) && l.union(&de).covers(&l));
        assert!(Langs::All.covers(&de) && !de.covers(&Langs::All));
        // A language that the package does not translate is not missing.
        let present: BTreeSet<String> = ["en", "it"].iter().map(|s| s.to_string()).collect();
        assert!(
            !l.lacks_any(&de, &present) && !l.lacks_any(&Langs::All.union(&l), &BTreeSet::new())
        );
        assert!(de.lacks_any(&l, &present) && l.lacks_any(&Langs::All, &["de".to_string()].into()));
        assert!(!Langs::All.lacks_any(&Langs::All, &present));
        assert_eq!(de.missing(&Langs::All, &present), ["it".to_string()].into());
        let paths = [
            (Path::new("share/locale/it/LC_MESSAGES/a.mo"), true),
            (Path::new("share/locale/de/LC_MESSAGES/b.mo"), false),
        ];
        assert_eq!(groups_in(paths.into_iter()), ["it".to_string()].into());
    }

    #[test]
    fn the_languages_of_the_person_come_from_the_variables_the_system_and_the_account() {
        let etc = std::env::temp_dir().join(format!("panpak-langs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&etc);
        std::fs::create_dir_all(etc.join("etc/default")).unwrap();
        std::fs::create_dir_all(etc.join("var/lib/AccountsService/users")).unwrap();
        std::fs::write(etc.join("etc/locale.conf"), "LANG=\"fr_FR.UTF-8\"\n").unwrap();
        std::fs::write(
            etc.join("etc/default/locale"),
            "LANG=de_DE.UTF-8\nLC_TIME=ja_JP\n",
        )
        .unwrap();
        std::fs::write(
            etc.join("var/lib/AccountsService/users/someone"),
            "[User]\nLanguage=pt_BR.UTF-8\n",
        )
        .unwrap();
        let env = |k: &str| match k {
            "LANGUAGE" => Some("it:es".to_string()),
            "LANG" => Some("C.UTF-8".to_string()),
            "USER" => Some("someone".to_string()),
            _ => None,
        };
        let got = user_langs(&env, &etc);
        assert_eq!(got.to_arg(), "de,en,es,fr,it,pt");
        let none = |_: &str| None;
        assert_eq!(user_langs(&none, &etc.join("nothing")).to_arg(), "en");
        std::fs::remove_dir_all(&etc).unwrap();
    }
}
