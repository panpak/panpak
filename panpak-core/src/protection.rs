// SPDX-License-Identifier: MIT OR Apache-2.0
//! The row "Protection" of an app: one state, the same in the window, on the command line and in the JSON.
use crate::i18n::{fill, tr_in, Catalog};
use crate::leaves::{self, Leaves};
use crate::messages as m;
use crate::permissions::{items_in, sound_of, Enforced, SystemLimit};
use crate::Manifest;

/// The state, in a word or two, and a line below it when there is more to say.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct State {
    /// `on`, `limited`, `partial`, `off`, `asks`, `does_not_open`.
    pub key: &'static str,
    pub text: String,
    pub note: String,
}

/// The protection of an app here. `starts_without_view`: `outside::starts_without_view`. `allowed`: the date on which the person allowed the app to open without the
/// protection, if they did; it counts only for an app that can. `full`: the date on which the person gave the app full access, when it has it now (`fullaccess`): it then
/// starts outside, also where the isolated view is missing (a converted app).
pub fn of(
    lang: Option<&Catalog>,
    man: &Manifest,
    enf: Enforced,
    starts_without_view: bool,
    allowed: Option<&str>,
    full: Option<&str>,
) -> State {
    if let Some(date) = full {
        return off(lang, date);
    }
    let limited = leaves::any(&items_in(None, man), sound_of(man, enf)) != Leaves::No;
    let allowed = allowed.filter(|_| crate::outside::may_start_without_view(man));
    state(lang, enf.limit(), starts_without_view, allowed, limited)
}

/// "Off, by your choice", since a date (no line below when it cannot be read).
fn off(lang: Option<&Catalog>, date: &str) -> State {
    State {
        key: "off",
        text: tr_in(lang, m::PROTECTION_OFF).into_owned(),
        note: match date {
            "" => String::new(),
            d => fill(
                &tr_in(lang, m::PROTECTION_OFF_SINCE),
                &[("date", d.to_string())],
            ),
        },
    }
}

/// When more than one state holds, the worst is said.
fn state(
    lang: Option<&Catalog>,
    limit: SystemLimit,
    opens_without: bool,
    allowed: Option<&str>,
    limited: bool,
) -> State {
    use SystemLimit as L;
    let say = |t: &'static str| tr_in(lang, t).into_owned();
    // No line below when the date cannot be read.
    let dated = |t: &'static str, d: &str| match d {
        "" => String::new(),
        d => fill(&tr_in(lang, t), &[("date", d.to_string())]),
    };
    let none = String::new();
    let (key, text, note) = match (limit, allowed) {
        (L::NoView, Some(d)) if opens_without => return off(lang, d),
        (L::NoView, None) if opens_without => {
            ("asks", m::PROTECTION_NOT_HERE, say(m::PROTECTION_WILL_ASK))
        }
        (L::AppsDoNotStart | L::NoView, _) => (
            "does_not_open",
            m::PROTECTION_NOT_HERE,
            say(m::PROTECTION_DOES_NOT_OPEN),
        ),
        // The reason is in the warning of the permission, never here.
        _ if limited => ("limited", m::PROTECTION_LIMITED, none),
        (L::FewerProtections, _) => ("partial", m::PROTECTION_PARTIAL, none),
        (L::None, Some(d)) => ("on", m::PROTECTION_ON, dated(m::PROTECTION_ON_ALLOWED, d)),
        (L::None, None) => ("on", m::PROTECTION_ON, none),
    };
    State {
        key,
        text: say(text),
        note,
    }
}

fn line(lang: Option<&Catalog>, state: &str) -> String {
    fill(
        &tr_in(lang, m::PROTECTION_LINE),
        &[("state", state.to_string())],
    )
}

/// The line of an app that is "Limited".
pub fn limited_line(lang: Option<&Catalog>) -> String {
    line(lang, &tr_in(lang, m::PROTECTION_LIMITED))
}

impl State {
    /// The first lines of the command line: the state, the line below it, and what only a terminal says.
    pub fn lines(&self, lang: Option<&Catalog>, enf: Enforced) -> Vec<String> {
        let more = match enf.limit() {
            _ if self.key == "does_not_open" => m::PROTECTION_WHY,
            // Also when "Limited" is said, which is worse.
            SystemLimit::FewerProtections => m::PROTECTION_OLD_KERNEL,
            _ => "",
        };
        let mut out = vec![line(lang, &self.text)];
        if !self.note.is_empty() {
            out.push(format!("  {}", self.note));
        }
        if !more.is_empty() {
            out.push(format!("  {}", tr_in(lang, more)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_access_is_off_only_after_the_answer() {
        let man = |more: &str| -> Manifest {
            toml::from_str(&format!("[app]\nid=\"org.x\"\nname=\"X\"\nversion=\"1\"\nentry=\"bin/x\"\n[permissions]\nhost=\"always\"\n{more}")).unwrap()
        };
        let all = Enforced {
            view: true,
            abi: Some(landlock::ABI::V6),
            seccomp: true,
            sound: crate::soundserver::Sound::Contained,
        };
        let key = |m: &Manifest, enf, full| of(None, m, enf, false, None, full).key;
        assert_eq!(key(&man(""), all, None), "on");
        assert_eq!(key(&man("home=\"rw\"\n"), all, None), "limited");
        for enf in [all, Enforced { view: false, ..all }] {
            let s = of(None, &man(""), enf, false, None, Some("28/12"));
            assert_eq!(
                (s.key, s.text.as_str(), s.note.as_str()),
                ("off", m::PROTECTION_OFF, "Since 28/12")
            );
        }
    }

    #[test]
    fn the_worst_state_of_the_protection_is_said() {
        use SystemLimit as L;
        let d = Some("22/12");
        for (limit, opens_without, allowed, limited, key, text, note) in [
            (L::None, false, None, false, "on", "On", ""),
            (L::None, false, Some(""), false, "on", "On", ""),
            (
                L::None,
                false,
                d,
                false,
                "on",
                "On",
                "It can also open without it: you allowed it on 22/12",
            ),
            (
                L::FewerProtections,
                false,
                d,
                false,
                "partial",
                m::PROTECTION_PARTIAL,
                "",
            ),
            (L::None, false, d, true, "limited", "Limited", ""),
            (
                L::FewerProtections,
                false,
                None,
                true,
                "limited",
                "Limited",
                "",
            ),
            (
                L::NoView,
                true,
                None,
                true,
                "asks",
                m::PROTECTION_NOT_HERE,
                m::PROTECTION_WILL_ASK,
            ),
            (
                L::NoView,
                true,
                d,
                true,
                "off",
                m::PROTECTION_OFF,
                "Since 22/12",
            ),
            (
                L::NoView,
                false,
                d,
                false,
                "does_not_open",
                m::PROTECTION_NOT_HERE,
                m::PROTECTION_DOES_NOT_OPEN,
            ),
            (
                L::AppsDoNotStart,
                true,
                d,
                false,
                "does_not_open",
                m::PROTECTION_NOT_HERE,
                m::PROTECTION_DOES_NOT_OPEN,
            ),
        ] {
            let s = state(None, limit, opens_without, allowed, limited);
            assert_eq!(
                (s.key, s.text.as_str(), s.note.as_str()),
                (key, text, note),
                "{limit:?} {allowed:?} {limited}"
            );
        }
    }
}
