// SPDX-License-Identifier: MIT OR Apache-2.0
//! The fixed texts of the window. Every sentence about an app comes from `panpak`. The translations are in `gui/po/`.

const ITALIAN: &str = include_str!("../po/it.po");

/// The texts and their translations, in the order of the file.
fn pairs() -> impl Iterator<Item = (&'static str, &'static str)> {
    let of = |l: &'static str, key: &str| l.strip_prefix(key)?.strip_suffix('"');
    ITALIAN
        .lines()
        .zip(ITALIAN.lines().skip(1))
        .filter_map(move |(a, b)| Some((of(a, "msgid \"")?, of(b, "msgstr \"")?)))
        .filter(|p| !p.0.is_empty())
}

/// Whether the person reads Italian, by the rules of `panpak` (panpak-core/src/i18n.rs): the first language of the list that there is.
fn italian(var: impl Fn(&str) -> Option<String>) -> bool {
    let set = |v: &str| var(v).filter(|s| !s.is_empty());
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|v| set(v))
    else {
        return false;
    };
    if ["C", "POSIX"].contains(&locale.as_str()) {
        return false;
    }
    let all = format!("{}:{locale}", set("LANGUAGE").unwrap_or_default());
    all.split(':')
        .filter_map(|l| l.split(['.', '@', '_']).next())
        .find(|l| ["it", "en", "C", "POSIX"].contains(l))
        == Some("it")
}

pub fn tr(text: &'static str) -> &'static str {
    if !italian(|v| std::env::var(v).ok()) {
        return text;
    }
    pairs().find(|p| p.0 == text).map_or(text, |p| p.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_is_the_one_that_panpak_chooses() {
        let with = |vars: &[(&str, &str)]| {
            italian(|v| (vars.iter().find(|x| x.0 == v)).map(|x| x.1.to_string()))
        };
        assert!(with(&[("LANG", "it_IT.UTF-8")]));
        assert!(with(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "it:en")]));
        assert!(!with(&[("LANG", "it_IT.UTF-8"), ("LC_ALL", "C.UTF-8")]));
        assert!(!with(&[("LANG", "C"), ("LANGUAGE", "it")]));
        assert!(with(&[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "de:it")]));
        assert!(!with(&[("LANG", "it_IT.UTF-8"), ("LANGUAGE", "en:it")]));
        assert!(!with(&[]));
    }

    /// Every text of the window has its Italian, and the file has no other.
    #[test]
    fn no_text_is_without_its_translation() {
        let plain = |s: &str| s.split_whitespace().collect::<String>();
        let whole = plain(concat!(
            include_str!("main.rs"),
            include_str!("search.rs"),
            include_str!("removal.rs")
        ));
        let used: std::collections::BTreeSet<&str> = whole
            .split("tr(\"")
            .skip(1)
            .map(|p| p.split('"').next().unwrap())
            .collect();
        let there = pairs().map(|p| plain(p.0)).collect::<Vec<_>>();
        assert!(used.len() > 10 && pairs().all(|p| !p.1.is_empty()));
        assert_eq!(used, there.iter().map(String::as_str).collect());
    }
}
