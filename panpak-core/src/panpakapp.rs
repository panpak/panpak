// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which app is the window of Panpak (PANPAK-FORMAT.md §9.11): the one with its id that the key built into this program signs. Nothing on the computer of the person says
//! it: no command, no file, and not the record of the key of the installed app, which accepts two keys while an update changes them.

use crate::trust::{follow, Pin};
use anyhow::{ensure, Result};

/// The id of the Panpak app.
pub const ID: &str = "org.panpak.Panpak";

// `static BUILT_IN: &str`: `[panpak-app-key <none|official|own> <key> <recovery>]`, from the build script.
include!(concat!(env!("OUT_DIR"), "/app_key.rs"));

/// The text of the build as it is in the program: `panpak release` looks for the same bytes in the programs of the archive.
fn built_in() -> &'static str {
    std::hint::black_box(BUILT_IN)
}

/// The kind of the key, and the key with its recovery commitment.
fn parts(text: &str) -> Option<(&str, Option<Pin>)> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let mut w = inner.split_whitespace().skip(1);
    let kind = w.next()?;
    let pin = w.next().zip(w.next()).map(|(root, recovery)| Pin {
        root: root.into(),
        recovery: recovery.into(),
    });
    Some((kind, pin))
}

/// Whether the verified manifest `man` is of the Panpak app: its id, and its key is the one built into this program or one that the signed steps of the package lead to from
/// it (§3.2). The caller adds what the start knows: installed, in the isolated view, not in protected mode.
pub fn is_ours(man: &crate::Manifest) -> bool {
    signed_by(built_in(), man)
}

/// Whether the manifest asks for no more than the window of Panpak may have: never full access, never the internet. `pack` makes no other package, and a start gives no channel to one,
/// whoever signed it.
pub fn asks_little(man: &crate::Manifest) -> bool {
    man.permissions.as_ref().is_none_or(|p| {
        p.host.as_deref().unwrap_or("never") == "never" && !crate::network_requested(Some(p))
    })
}

fn signed_by(built_in: &str, man: &crate::Manifest) -> bool {
    man.app.id == ID
        && man.origin.is_none()
        && man.trust.as_ref().is_some_and(|t| {
            let pin = parts(built_in).and_then(|(_, pin)| pin);
            pin.is_some_and(|p| follow(ID, &p, t).is_ok())
        })
}

/// For `panpak release --official`: the official key is in this program and in each of `programs`, and nobody set a key of their own. The sandbox helper starts no app and has none.
pub fn check_official(programs: &[(&str, Vec<u8>)]) -> Result<()> {
    let own = std::env::var_os("PANPAK_APP_KEY").is_some_and(|v| !v.is_empty());
    official(built_in(), own, programs)
}

fn official(built_in: &str, own: bool, programs: &[(&str, Vec<u8>)]) -> Result<()> {
    ensure!(
        !own,
        "PANPAK_APP_KEY is set: it is for a build of your own, and an official release is built without it; nothing was made"
    );
    ensure!(
        parts(built_in).is_some_and(|(kind, pin)| kind == "official" && pin.is_some()),
        "this panpak does not have the official key of the Panpak app (panpak-core/panpak-app-key.txt): this is not an official build; nothing was made"
    );
    for (name, data) in programs {
        ensure!(
            data.windows(built_in.len()).any(|w| w == built_in.as_bytes()),
            "{name} was built with another key of the Panpak app than this panpak: build everything again (./build.sh --no-install); nothing was made"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::{commitment_of, sign_step, Step};
    use ed25519_dalek::SigningKey;

    fn key(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }
    fn text(k: &SigningKey) -> String {
        format!("ed25519:{}", crate::hex(k.verifying_key().as_bytes()))
    }
    fn commitment(k: &SigningKey) -> String {
        commitment_of(&k.verifying_key())
    }
    fn step(by_recovery: bool, from: &SigningKey, to: &SigningKey, recovery: &str) -> Step {
        let new = crate::trust::parse_commitment(recovery).unwrap();
        let sig = sign_step(from, ID, by_recovery, &to.verifying_key(), &new);
        Step {
            by: if by_recovery { "recovery" } else { "root" }.into(),
            from: text(from),
            to: text(to),
            recovery: recovery.into(),
            sig: crate::hex(&sig.to_bytes()),
        }
    }
    fn man(id: &str, root: &SigningKey, recovery: &str, chain: Vec<Step>) -> crate::Manifest {
        let mut m: crate::Manifest = toml::from_str(&format!(
            "[app]\nid = \"{id}\"\nname = \"Panpak\"\nversion = \"1\"\nentry = \"a\"\n"
        ))
        .unwrap();
        m.trust = Some(crate::trust::Trust {
            root: vec![text(root)],
            threshold: 1,
            recovery: recovery.into(),
            domain: None,
            chain,
        });
        m
    }

    #[test]
    fn only_the_app_of_the_key_in_this_program_is_ours() {
        let (k, r, other) = (key(1), key(2), key(3));
        let c = commitment(&r);
        let ours = man(ID, &k, &c, vec![]);
        for kind in ["official", "own"] {
            let built = format!("[panpak-app-key {kind} {} {c}]", text(&k));
            assert!(signed_by(&built, &ours));
            assert!(
                !signed_by(&built, &man(ID, &other, &c, vec![])),
                "another key"
            );
            assert!(
                !signed_by(&built, &man("org.example.app", &k, &c, vec![])),
                "another id"
            );
            let words = man(ID, &k, &commitment(&other), vec![]);
            assert!(!signed_by(&built, &words), "another recovery");
        }
        // A conversion is signed here, whatever it says of itself.
        let mut converted = man(ID, &k, &c, vec![]);
        converted.origin = toml::from_str(
            "converted_from = \"a.AppImage\"\nversion = \"1\"\nsha256 = \"00\"\nsigned_by_upstream = false\n",
        )
        .map(Some)
        .unwrap();
        assert!(!signed_by(
            &format!("[panpak-app-key own {} {c}]", text(&k)),
            &converted
        ));
        // Without a key the answer is no for every app, not yes for any.
        for none in ["[panpak-app-key none ]", "", "[panpak-app-key official]"] {
            assert!(!signed_by(none, &ours), "{none}");
        }
    }

    #[test]
    fn a_key_that_the_signed_steps_lead_to_is_ours() {
        let (k1, k2, r1, r2, thief) = (key(1), key(2), key(3), key(4), key(5));
        let (c1, c2) = (commitment(&r1), commitment(&r2));
        let built = format!("[panpak-app-key official {} {c1}]", text(&k1));
        // A change of the signing key, and a recovery: at once, also with a program that knows only the key before.
        let next = man(ID, &k2, &c1, vec![step(false, &k1, &k2, &c1)]);
        let recovered = man(ID, &k2, &c2, vec![step(true, &r1, &k2, &c2)]);
        assert!(signed_by(&built, &next) && signed_by(&built, &recovered));
        // The key without the step, a step that another key signed, and a new commitment signed by the signing key alone.
        assert!(!signed_by(&built, &man(ID, &k2, &c1, vec![])));
        assert!(!signed_by(
            &built,
            &man(ID, &k2, &c1, vec![step(false, &thief, &k2, &c1)])
        ));
        assert!(!signed_by(
            &built,
            &man(ID, &k2, &c2, vec![step(false, &k1, &k2, &c2)])
        ));
        // After a recovery: a program that has the new key does not take the old one any more; the one of before still does.
        let after = format!("[panpak-app-key official {} {c2}]", text(&k2));
        let old = man(ID, &k1, &c1, vec![]);
        assert!(signed_by(&built, &old) && !signed_by(&after, &old));
    }

    #[test]
    fn an_official_release_has_the_official_key_in_every_program() {
        let of = |kind: &str| {
            format!(
                "[panpak-app-key {kind} {} {}]",
                text(&key(1)),
                commitment(&key(2))
            )
        };
        let program = |t: &str| [b"\x7fELF..", t.as_bytes(), b"..\0"].concat();
        let built = of("official");
        let good = [
            ("panpak", program(&built)),
            ("panpak-stub", program(&built)),
        ];
        assert!(official(&built, false, &good).is_ok());
        let no = |built: &str, own, programs: &[(&str, Vec<u8>)]| {
            official(built, own, programs).unwrap_err().to_string()
        };
        assert!(no(&built, true, &good).contains("PANPAK_APP_KEY is set"));
        assert!(no(&of("own"), false, &good).contains("not an official build"));
        assert!(no("[panpak-app-key none ]", false, &good).contains("not an official build"));
        let mixed = [
            ("panpak", program(&built)),
            ("panpak-stub", program(&of("own"))),
        ];
        assert!(no(&built, false, &mixed).contains("panpak-stub was built with another key"));
    }

    #[test]
    fn the_key_of_this_build_is_well_formed() {
        let (kind, pin) = parts(built_in()).unwrap();
        assert!(["none", "official", "own"].contains(&kind) && pin.is_none() == (kind == "none"));
        if let Some(p) = pin {
            crate::parse_pubkey(&p.root).unwrap();
            crate::trust::parse_commitment(&p.recovery).unwrap();
        }
    }
}
