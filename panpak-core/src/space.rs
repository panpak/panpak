// SPDX-License-Identifier: MIT OR Apache-2.0
//! The name of a space: the set of private folders, and of names on the desktop, that belong to one owner of an app id (PANPAK-FORMAT.md section 6.11).
//!
//! The first owner of an id has the space `<id>`: every path and every name is the one that an app always had. Another owner has `<id>@<16 hex digits>`. The type is
//! apart from the id so that the compiler finds the code that would make a private path from an id: a path made from the id of the second owner would open the
//! data of the first.
use anyhow::{Context, Result};

/// Digits after the `@` in the name of the space of an owner that is not the first.
pub const TAG_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Space {
    name: String,
    id_len: usize,
}

impl Space {
    /// The space of the first owner of `id`.
    pub fn first(id: &str) -> Result<Space> {
        crate::validate_app_id(id)?;
        Ok(Space {
            name: id.to_string(),
            id_len: id.len(),
        })
    }

    /// `<id>` or `<id>@<16 lowercase hex digits>`; anything else is not the name of a space.
    pub fn parse(name: &str) -> Option<Space> {
        let id = match name.split_once('@') {
            Some((id, tag)) => {
                let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
                if tag.len() != TAG_LEN || !tag.bytes().all(hex) {
                    return None;
                }
                id
            }
            None => name,
        };
        crate::validate_app_id(id).ok()?;
        Some(Space {
            name: name.to_string(),
            id_len: id.len(),
        })
    }

    /// `parse`, for a name that must be one.
    pub fn named(name: &str) -> Result<Space> {
        Space::parse(name).with_context(|| format!("{name:?} is not the name of a space"))
    }

    /// The name of its folders and of the file of its owner.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn id(&self) -> &str {
        &self.name[..self.id_len]
    }

    /// The digits after the `@`; none for the first owner.
    pub fn tag(&self) -> Option<&str> {
        self.name.get(self.id_len + 1..)
    }

    /// The id that the portals, the scope, the menu entry and the compositor know: `panpak.<id>`, or `panpak_<digits>.<id>` (an `@` is not allowed in any of them).
    /// No app id gives the second form of another one: `panpak_...` is never made from an id alone.
    pub fn desktop_id(&self) -> String {
        match self.tag() {
            None => format!("panpak.{}", self.id()),
            Some(t) => format!("panpak_{t}.{}", self.id()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "org.example.My-App";

    #[test]
    fn the_names_of_the_first_owner_are_the_ones_an_app_always_had() {
        let s = Space::first(ID).unwrap();
        assert_eq!((s.name(), s.id(), s.tag()), (ID, ID, None));
        assert_eq!(s.desktop_id(), "panpak.org.example.My-App");
        assert_eq!(Space::parse(ID), Some(s));
    }

    #[test]
    fn another_owner_shares_no_name_with_the_first() {
        let s = Space::parse("org.example.My-App@0123456789abcdef").unwrap();
        assert_eq!((s.id(), s.tag()), (ID, Some("0123456789abcdef")));
        assert_eq!(s.desktop_id(), "panpak_0123456789abcdef.org.example.My-App");
        assert_ne!(s, Space::first(ID).unwrap());
    }

    #[test]
    fn every_name_made_from_a_space() {
        // The names of the first owner are written out: an app that is installed must find its folders, its lock and its identity where they were.
        let first = Space::first(ID).unwrap();
        let other = Space::parse("org.example.My-App@0123456789abcdef").unwrap();
        let rt = std::path::Path::new("/run/user/1000");
        let names = |s: &Space| {
            let d = crate::app_dirs(s).unwrap();
            let end = |p: &std::path::Path, n: usize| {
                let c: Vec<_> = p.iter().map(|x| x.to_string_lossy()).collect();
                c[c.len() - n..].join("/")
            };
            vec![
                end(&d.root, 3),
                end(&d.cache, 2),
                end(&d.view_tmp, 3),
                end(&crate::stalelocks::in_use_marker(&d), 2),
                crate::stalelocks::app_runtime_name(s),
                end(&crate::stalelocks::old_copies_lock_path(rt, s).unwrap(), 3),
                crate::dbus::scope_name(s, "0a1b2c3d").unwrap(),
                crate::dbus::mpris_alias_for(s),
                crate::dbus::router_config(s, None).portal_id.unwrap(),
            ]
        };
        assert_eq!(
            names(&first),
            [
                "panpak/userdata/org.example.My-App",
                "panpak/org.example.My-App",
                "panpak/.tmp/org.example.My-App",
                "userdata/org.example.My-App.in-use",
                "33e6799eabc37dfde4f85d7942dc26d9",
                "panpak/org.example.My-App/lock",
                r"app-panpak.org.example.My\x2dApp-0a1b2c3d.scope",
                "org.mpris.MediaPlayer2.panpak.org_example_My_App",
                "panpak.org.example.My-App",
            ]
        );
        for (a, b) in names(&first).iter().zip(names(&other)) {
            assert_ne!(*a, b);
        }
        // An id that ends like the digits of a space gives none of its names.
        let near = Space::first("org.example.My-App_0123456789abcdef").unwrap();
        for (a, b) in names(&near).iter().zip(names(&other)) {
            assert_ne!(*a, b);
        }
        // The portal reads the second owner back from its scope, and never as the first.
        let unit = crate::dbus::scope_name(&other, "0a1b2c3d").unwrap();
        assert!(crate::unitname::unit_gives_id(&unit, &other));
        assert!(!crate::unitname::unit_gives_id(&unit, &first));
    }

    #[test]
    fn what_is_not_a_name_of_a_space() {
        for bad in [
            "",
            "@0123456789abcdef",
            "org.example.a@",
            "org.example.a@0123",
            "org.example.a@0123456789ABCDEF",
            "org.example.a@0123456789abcdef0",
            "org.example.a@0123456789abcdef@0123456789abcdef",
            "org.example.a@0123456789abcde/",
            "../a",
            "org.example.a@..",
        ] {
            assert!(Space::parse(bad).is_none(), "{bad}");
        }
        assert!(Space::first("org.example.a@0123456789abcdef").is_err());
    }
}
