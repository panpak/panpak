// SPDX-License-Identifier: MIT OR Apache-2.0
//! What `panpak inspect` and `panpak doctor` say about the glibc, Wayland, GLib and Enchant families of an app (PANPAK-FORMAT.md §7.7): which side each one
//! comes from, with the versions and the rule. The sides are read from the resolution of the start (`abi::resolve_tree`, the same as the stub's
//! and `panpak floor-check`'s), never decided again here. Only these commands read the files of the app for it: the start does no more work.

use panpak_core::abi::{self, FamilyWhy, Source};
use panpak_core::i18n::{fill, tr_in, Catalog};
use panpak_core::messages as m;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The side of a family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    System,
    Package,
}

impl Side {
    fn word(self) -> &'static str {
        match self {
            Side::System => "system",
            Side::Package => "package",
        }
    }
}

/// The C library of an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glibc {
    /// The side in use; `None` when it is not decided here (a package file, or an app whose files are not on disk yet).
    pub side: Option<Side>,
    /// The highest `GLIBC_x.y` of the system's `libc.so.6`; `None` when it cannot be read.
    pub system: Option<String>,
    /// `[host].glibc`.
    pub asks: Option<String>,
    /// `[host].glibc_carried`.
    pub carried: Option<String>,
    /// The glibc family that the package carries wins: the security updates of the system's glibc do not reach the app.
    pub family: bool,
}

/// The Wayland, GLib or Enchant family of a package that carries it: the side and the rule that chose it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Family {
    pub side: Side,
    pub rule: FamilyWhy,
}

/// What `inspect` and `doctor` say. `glibc` is `None` when the resolution failed (`panpak doctor <app>` gives its error); `wayland` and `glib`
/// are `None` also for a package that carries no member of that family, and when the side is not decided here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Families {
    pub glibc: Option<Glibc>,
    pub wayland: Option<Family>,
    pub glib: Option<Family>,
    pub enchant: Option<Family>,
}

/// The tail of the name of the real file of `library` at `path` (`0.22.0` of `libwayland-client.so.0.22.0`), if it has one. It is not always
/// the version of the library (libwayland 1.22.0 is `libwayland-client.so.0.22.0`): `inspect` and `doctor` do not show it; `floor-check` does.
pub fn version_in_name(path: &Path, library: &str) -> Option<String> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = real.file_name()?.to_string_lossy().into_owned();
    let i = library.find(".so.")?;
    let rest = name.strip_prefix(&library[..i + 4])?;
    (name != library && !rest.is_empty()).then(|| rest.to_string())
}

/// What the manifest alone says: a package file, or an installed app whose files are not on disk yet (before its first start).
pub fn from_manifest(man: &panpak_core::Manifest) -> Families {
    let h = man.host.as_ref();
    Families {
        glibc: Some(Glibc {
            side: None,
            system: panpak_core::host::glibc_of_system(),
            asks: h.and_then(|h| h.glibc.clone()),
            carried: h.and_then(|h| h.glibc_carried.clone()),
            family: false,
        }),
        wayland: None,
        glib: None,
        enchant: None,
    }
}

/// The families of the installed app whose tree is `tree`: the resolution of the start, with this system's libraries.
pub fn of_tree(tree: &Path, man: &panpak_core::Manifest) -> Families {
    // The files of the tree are read through `treefs` (never out of the tree); a tree that cannot be opened so is read as one that is not there.
    let Ok(tree_fs) = panpak_core::treefs::Tree::open(tree) else {
        return from_manifest(man);
    };
    if !tree_fs.exists(Path::new(&man.app.entry)) {
        return from_manifest(man);
    }
    let host = abi::host_libs();
    let bundled = abi::bundled_libs(&tree_fs);
    match abi::resolve_tree(
        &mut abi::InfoCache::for_tree(tree_fs.clone()),
        Path::new("/"),
        tree,
        man,
        &host,
        &bundled,
        &[],
    ) {
        Ok(r) => from_resolution(&r, man, &host),
        Err(_) => Families::default(),
    }
}

/// The families as the resolution `res` chose them (`host`: the system's libraries it was made with).
pub fn from_resolution(
    res: &abi::Resolution,
    man: &panpak_core::Manifest,
    host: &HashMap<String, PathBuf>,
) -> Families {
    let family = res.glibc_family == Some(true);
    // A package with an included glibc (§7) takes it from the package, without a family.
    let included = res
        .decisions
        .iter()
        .any(|(n, s)| n == "libc.so.6" && matches!(s, Source::Bundled(_)));
    let h = man.host.as_ref();
    Families {
        glibc: Some(Glibc {
            side: Some(if family || included {
                Side::Package
            } else {
                Side::System
            }),
            system: host
                .get("libc.so.6")
                .and_then(|p| panpak_core::host::glibc_of_file(p)),
            asks: h.and_then(|h| h.glibc.clone()),
            carried: h.and_then(|h| h.glibc_carried.clone()),
            family,
        }),
        wayland: res.wayland.map(side_of),
        glib: res.glib.map(side_of),
        enchant: res.enchant.map(side_of),
    }
}

fn side_of(f: abi::FamilySide) -> Family {
    Family {
        side: if f.package {
            Side::Package
        } else {
            Side::System
        },
        rule: f.why,
    }
}

/// Whether the tree carries a family (glibc; Wayland, GLib or Enchant): the only apps whose families `doctor` reads. GLib and Enchant are
/// looked for only when `others` is true (they read the libraries of the whole tree).
pub fn carries(tree: &Path, others: bool) -> (bool, bool) {
    let Ok(tree) = panpak_core::treefs::Tree::open(tree) else {
        return (false, false);
    };
    let glibc = !abi::glibc_carried(&tree).is_empty();
    if !others {
        return (glibc, false);
    }
    if abi::wayland_carried(&tree).contains_key(abi::WAYLAND_FAMILY[0]) {
        return (glibc, true);
    }
    let bundled = abi::bundled_libs(&tree);
    (
        glibc,
        !abi::glib_carried(&bundled).is_empty() || !abi::enchant_carried(&bundled).is_empty(),
    )
}

/// The name of a rule of a family in `inspect --json`.
fn rule_word(w: FamilyWhy) -> &'static str {
    match w {
        FamilyWhy::PackageHasMore => "package_has_more",
        FamilyWhy::SystemHasAll => "system_has_all",
        FamilyWhy::OnlyThisSideHasAsked => "only_this_side_has_asked",
        FamilyWhy::BothOrNeitherHaveAsked => "both_or_neither_have_asked",
        FamilyWhy::PreferHost => "prefer_host",
        FamilyWhy::NoSystemCopy => "no_system_copy",
        FamilyWhy::SystemLacksMember => "system_lacks_a_member",
        FamilyWhy::SystemDefinesAsked => "system_defines_asked",
        FamilyWhy::SystemLacksAsked => "system_lacks_asked",
    }
}

/// Which family a line is about: the sentence of "no copy" names it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Wayland,
    Glib,
    Enchant,
}

/// The reason of a rule.
fn rule_sentence(w: FamilyWhy, kind: Kind) -> &'static str {
    match w {
        FamilyWhy::PackageHasMore => m::WAYLAND_WHY_PACKAGE_HAS_MORE,
        FamilyWhy::SystemHasAll => m::WAYLAND_WHY_SYSTEM_HAS_ALL,
        FamilyWhy::OnlyThisSideHasAsked => m::WAYLAND_WHY_ONLY_THIS_SIDE,
        FamilyWhy::BothOrNeitherHaveAsked => m::WAYLAND_WHY_BOTH_OR_NEITHER,
        FamilyWhy::PreferHost => m::WAYLAND_WHY_PREFER_HOST,
        FamilyWhy::NoSystemCopy => match kind {
            Kind::Wayland => m::WAYLAND_WHY_NO_SYSTEM_COPY,
            Kind::Glib => m::GLIB_WHY_NO_SYSTEM_COPY,
            Kind::Enchant => m::ENCHANT_WHY_NO_SYSTEM_COPY,
        },
        FamilyWhy::SystemLacksMember => m::GLIB_WHY_SYSTEM_LACKS_MEMBER,
        FamilyWhy::SystemDefinesAsked => m::ENCHANT_WHY_SYSTEM_DEFINES_ASKED,
        FamilyWhy::SystemLacksAsked => m::ENCHANT_WHY_SYSTEM_LACKS_ASKED,
    }
}

/// The lines of `inspect` and of `doctor --details` (`cat`: the catalog of a language, `None` for English).
pub fn lines(f: &Families, cat: Option<&Catalog>) -> Vec<String> {
    let tr = |id| tr_in(cat, id);
    let mut out = Vec::new();
    if let Some(g) = &f.glibc {
        let v = |k: &'static str, x: &Option<String>| (k, x.clone().unwrap_or_default());
        let vals = [
            v("have", &g.system),
            v("needs", &g.asks),
            v("carried", &g.carried),
        ];
        let text = match (g.side, &g.system, &g.asks, &g.carried) {
            (None, _, Some(_), Some(_)) => Some(m::FAMILY_GLIBC_FILE),
            (None, ..) => None,
            (Some(_), None, Some(_), _) => {
                out.push(fill(
                    &tr(m::FAMILY_GLIBC_UNKNOWN),
                    &[("why", tr(m::DOCTOR_NO_LIBC).into_owned())],
                ));
                None
            }
            (Some(Side::Package), Some(_), Some(_), Some(_)) if g.family => {
                Some(m::FAMILY_GLIBC_PACKAGE)
            }
            // An included glibc, or a package that asks no version: nothing that the user has to know.
            (Some(Side::Package), ..) | (Some(Side::System), _, None, _) => None,
            (Some(Side::System), _, Some(_), Some(_)) => Some(m::FAMILY_GLIBC_SYSTEM_CARRIES),
            (Some(Side::System), _, Some(_), None) => Some(m::FAMILY_GLIBC_SYSTEM),
        };
        if let Some(t) = text {
            out.push(fill(&tr(t), &vals));
        }
    }
    for (fam, kind, system, package) in [
        (
            &f.wayland,
            Kind::Wayland,
            m::FAMILY_WAYLAND_SYSTEM,
            m::FAMILY_WAYLAND_PACKAGE_COPY,
        ),
        (
            &f.glib,
            Kind::Glib,
            m::FAMILY_GLIB_SYSTEM,
            m::FAMILY_GLIB_PACKAGE_COPY,
        ),
        (
            &f.enchant,
            Kind::Enchant,
            m::FAMILY_ENCHANT_SYSTEM,
            m::FAMILY_ENCHANT_PACKAGE_COPY,
        ),
    ] {
        if let Some(w) = fam {
            let reason = ("reason", tr(rule_sentence(w.rule, kind)).into_owned());
            let text = match w.side {
                Side::System => system,
                Side::Package => package,
            };
            out.push(fill(&tr(text), &[reason]));
        }
    }
    out
}

/// The plain line of `doctor` for the apps whose glibc family wins: one app by name, more in one line. `None` for none.
pub fn doctor_line(names: &[String], cat: Option<&Catalog>) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(fill(
            &tr_in(cat, m::DOCTOR_GLIBC_FAMILY),
            &[("name", one.clone())],
        )),
        _ => Some(fill(
            &tr_in(cat, m::DOCTOR_GLIBC_FAMILY_MANY),
            &[("n", names.len().to_string()), ("names", names.join(", "))],
        )),
    }
}

/// The fields `glibc`, `wayland`, `glib` and `enchant` of `inspect --json` (PANPAK-FORMAT.md §7.7).
pub fn json(f: &Families) -> (String, String, String, String) {
    let q = |s: &Option<String>| s.as_ref().map_or("null".to_string(), |s| format!("{s:?}"));
    let glibc = f.glibc.as_ref().map_or("null".to_string(), |g| {
        format!(
            "{{\"side\":{},\"system\":{},\"asks\":{},\"carried\":{}}}",
            g.side
                .map_or("null".to_string(), |s| format!("{:?}", s.word())),
            q(&g.system),
            q(&g.asks),
            q(&g.carried)
        )
    });
    let side = |w: &Option<Family>| {
        w.as_ref().map_or("null".to_string(), |w| {
            format!(
                "{{\"side\":{:?},\"rule\":{:?}}}",
                w.side.word(),
                rule_word(w.rule)
            )
        })
    };
    (glibc, side(&f.wayland), side(&f.glib), side(&f.enchant))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> Option<String> {
        Some(x.to_string())
    }

    fn glibc(
        side: Option<Side>,
        system: Option<String>,
        carried: Option<String>,
        family: bool,
    ) -> Families {
        Families {
            glibc: Some(Glibc {
                side,
                system,
                asks: s("2.43"),
                carried,
                family,
            }),
            wayland: None,
            glib: None,
            enchant: None,
        }
    }

    #[test]
    fn the_glibc_line_says_the_side_and_the_versions() {
        let l = |f: &Families| lines(f, None);
        assert_eq!(
            l(&glibc(Some(Side::System), s("2.44"), None, false)),
            vec!["C library: the system's (2.44); the app asks 2.43"]
        );
        assert_eq!(
            l(&glibc(Some(Side::System), s("2.44"), s("2.43"), false)),
            vec!["C library: the system's (2.44); the app asks 2.43 and carries 2.43, used only where the system's is too old"]
        );
        assert_eq!(
            l(&glibc(Some(Side::Package), s("2.39"), s("2.43"), true)),
            vec!["C library: the app's (2.43), because the system's (2.39) is older than the app asks (2.43)"]
        );
        assert_eq!(
            l(&glibc(Some(Side::System), None, s("2.43"), false)),
            vec!["C library: the C library of the system was not found"]
        );
        assert_eq!(
            l(&glibc(None, s("2.39"), s("2.43"), false)),
            vec!["C library: the app carries 2.43; it is used only on systems whose C library is older than 2.43"]
        );
        // A file without the family, and an included glibc: nothing to say.
        assert!(l(&glibc(None, s("2.39"), None, false)).is_empty());
        assert!(l(&glibc(Some(Side::Package), s("2.39"), None, false)).is_empty());
        assert!(l(&Families::default()).is_empty());
    }

    #[test]
    fn the_wayland_line_says_the_side_and_the_rule() {
        let w = |side, rule| Families {
            glibc: None,
            wayland: Some(Family { side, rule }),
            glib: None,
            enchant: None,
        };
        assert_eq!(
            lines(&w(Side::System, FamilyWhy::SystemHasAll), None),
            vec!["Wayland: the system's copy: the system's copy has everything the app's has"]
        );
        assert_eq!(
            lines(&w(Side::Package, FamilyWhy::PackageHasMore), None),
            vec![
                "Wayland: the app's copy: the app's copy has everything the system's has, and more"
            ]
        );
        assert_eq!(
            lines(&w(Side::Package, FamilyWhy::NoSystemCopy), None),
            vec!["Wayland: the app's copy: the system has no libwayland-client"]
        );
        let (g, wl, _, _) = json(&w(Side::Package, FamilyWhy::OnlyThisSideHasAsked));
        assert_eq!(g, "null");
        assert_eq!(
            wl,
            r#"{"side":"package","rule":"only_this_side_has_asked"}"#
        );
        for (rule, word) in [
            (FamilyWhy::PackageHasMore, "package_has_more"),
            (FamilyWhy::SystemHasAll, "system_has_all"),
            (
                FamilyWhy::BothOrNeitherHaveAsked,
                "both_or_neither_have_asked",
            ),
            (FamilyWhy::PreferHost, "prefer_host"),
            (FamilyWhy::NoSystemCopy, "no_system_copy"),
        ] {
            assert!(json(&w(Side::System, rule))
                .1
                .contains(&format!("\"rule\":\"{word}\"")));
        }
    }

    #[test]
    fn the_glib_line_says_the_side_and_the_rule() {
        let g = |side, rule| Families {
            glibc: None,
            wayland: None,
            glib: Some(Family { side, rule }),
            enchant: None,
        };
        assert_eq!(
            lines(&g(Side::System, FamilyWhy::SystemHasAll), None),
            vec!["GLib: the system's copy: the system's copy has everything the app's has"]
        );
        assert_eq!(
            lines(&g(Side::Package, FamilyWhy::PackageHasMore), None),
            vec!["GLib: the app's copy: the app's copy has everything the system's has, and more"]
        );
        assert_eq!(
            lines(&g(Side::Package, FamilyWhy::NoSystemCopy), None),
            vec!["GLib: the app's copy: the system has no GLib"]
        );
        assert_eq!(
            lines(&g(Side::Package, FamilyWhy::SystemLacksMember), None),
            vec!["GLib: the app's copy: the system lacks a library of GLib that the app carries"]
        );
        let (_, wl, gl, en) = json(&g(Side::Package, FamilyWhy::SystemLacksMember));
        assert_eq!(en, "null");
        assert_eq!(wl, "null");
        assert_eq!(gl, r#"{"side":"package","rule":"system_lacks_a_member"}"#);
        // Both families: Wayland first, then GLib.
        let both = Families {
            glibc: None,
            wayland: Some(Family {
                side: Side::Package,
                rule: FamilyWhy::NoSystemCopy,
            }),
            glib: Some(Family {
                side: Side::System,
                rule: FamilyWhy::PreferHost,
            }),
            enchant: None,
        };
        assert_eq!(
            lines(&both, None),
            vec![
                "Wayland: the app's copy: the system has no libwayland-client",
                "GLib: the system's copy: the app asks for the system's (prefer_host)"
            ]
        );
    }

    #[test]
    fn the_enchant_line_says_the_side_and_the_rule() {
        let e = |side, rule| Families {
            glibc: None,
            wayland: None,
            glib: None,
            enchant: Some(Family { side, rule }),
        };
        assert_eq!(
            lines(&e(Side::System, FamilyWhy::SystemDefinesAsked), None),
            vec!["Enchant: the system's copy, with its dictionaries: it has everything the app needs"]
        );
        assert_eq!(
            lines(&e(Side::Package, FamilyWhy::SystemLacksAsked), None),
            vec!["Enchant: the app's copy: the system's copy lacks something the app asks of it; the system's spelling providers are hidden from the app in the isolated view"]
        );
        assert_eq!(
            lines(&e(Side::Package, FamilyWhy::NoSystemCopy), None),
            vec!["Enchant: the app's copy: the system has no Enchant"]
        );
        let (_, _, gl, en) = json(&e(Side::Package, FamilyWhy::SystemLacksAsked));
        assert_eq!(gl, "null");
        assert_eq!(en, r#"{"side":"package","rule":"system_lacks_asked"}"#);
    }

    #[test]
    fn the_json_of_the_glibc_family() {
        assert_eq!(
            json(&glibc(Some(Side::Package), s("2.39"), s("2.43"), true)).0,
            r#"{"side":"package","system":"2.39","asks":"2.43","carried":"2.43"}"#
        );
        assert_eq!(
            json(&glibc(None, None, None, false)).0,
            r#"{"side":null,"system":null,"asks":"2.43","carried":null}"#
        );
        assert_eq!(
            json(&Families::default()),
            ("null".into(), "null".into(), "null".into(), "null".into())
        );
    }

    #[test]
    fn doctor_says_one_app_by_name_and_more_in_one_line() {
        assert_eq!(doctor_line(&[], None), None);
        assert_eq!(
            doctor_line(&["Text Editor".into()], None).unwrap(),
            "Text Editor uses the C library that it carries, because this system's is older than it needs: the security updates of the system do not reach it until Text Editor is updated."
        );
        assert_eq!(
            doctor_line(&["A".into(), "B".into()], None).unwrap(),
            "2 apps use the C library that they carry, because this system's is older than they need: the security updates of the system do not reach them until they are updated (A, B)."
        );
    }

    #[test]
    fn the_version_comes_from_the_name_of_the_real_file() {
        let d = std::env::temp_dir().join(format!("families-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let real = d.join("libwayland-client.so.0.22.0");
        std::fs::write(&real, b"x").unwrap();
        let link = d.join("libwayland-client.so.0");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            version_in_name(&link, "libwayland-client.so.0").as_deref(),
            Some("0.22.0")
        );
        let plain = d.join("p");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(plain.join("libwayland-client.so.0"), b"x").unwrap();
        assert_eq!(
            version_in_name(
                &plain.join("libwayland-client.so.0"),
                "libwayland-client.so.0"
            ),
            None
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
