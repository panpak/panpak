// SPDX-License-Identifier: MIT OR Apache-2.0
//! Everything that Panpak signs or verifies. Each kind signs a message that begins with a label of its own, which ends with a zero byte: no label is the beginning of another,
//! so no message of one kind is a message of another, and a signature made for one is never good for another, also with one key for all of them.
//!
//! | Kind | Signed by | Message | Verified by |
//! |---|---|---|---|
//! | package | `pack`, `convert`, `resign`, `build` (also with `--sign-command`) | `package_message` | `verify_parts` (an install, a record), `update`, the SBOM of an address, the answer of `--sign-command`, and the reader of a manifest that asks for a newer panpak |
//! | succession of a key (by the root, or by the recovery key) | `pack --rotate-from-file`, `--rotate-from-command`, `--recover`, `--recover-with` | `trust::succession_message` | `trust::follow`, the answer of `--rotate-from-command` |
//! | release archive | `release` | `releasesig::message` | `install-runtime` |
//!
//! A new kind gets a label here first: the tests below compare every kind with all the others.

/// The labels, with a name for the tests.
pub const LABELS: [(&str, &[u8]); 3] = [
    ("package", crate::LABEL_PACKAGE),
    ("succession", crate::trust::LABEL_SUCCESSION),
    ("release", crate::releasesig::LABEL_RELEASE),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{releasesig, trust};
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn every_kind_has_a_label_that_is_not_the_beginning_of_another() {
        for (i, (name, l)) in LABELS.iter().enumerate() {
            assert_eq!(l.last(), Some(&0), "{name}");
            assert_eq!(l.iter().filter(|b| **b == 0).count(), 1, "{name}");
            assert!(l.starts_with(b"panpak/"), "{name}");
            for (j, (other, m)) in LABELS.iter().enumerate() {
                assert!(i == j || !m.starts_with(l), "{name} begins {other}");
            }
        }
    }

    /// What signs or verifies, in every form that the libraries have, and our two functions that sign bytes that they are given.
    const USES: [&str; 7] = [
        ".sign(",
        "::sign(",
        ".try_sign(",
        ".verify(",
        "verify_strict(",
        "sign_with_command(",
        "sign_step(",
    ];

    /// A source without its test modules, wherever they are: code may follow them.
    fn without_tests(text: &str) -> String {
        let (mut out, mut rest) = (String::new(), text);
        while let Some(i) = rest.find("#[cfg(test)]\nmod tests {\n") {
            out.push_str(&rest[..i]);
            let end = rest[i..].find("\n}\n").expect("the end of the tests");
            rest = &rest[i + end + 3..];
        }
        out + rest
    }

    #[test]
    fn the_code_after_the_tests_of_a_file_is_read_too() {
        let t = without_tests("a\n#[cfg(test)]\nmod tests {\n    fn t() {\n        k.sign(m);\n    }\n}\nfn after() {\n    k.verify_strict(m);\n}\n");
        assert!(
            t.contains("after") && t.contains("verify_strict(") && !t.contains(".sign("),
            "{t}"
        );
    }

    /// Every use of a key in the sources is one of the kinds above: a new call of `sign` or `verify_strict` stops here until it is in the table.
    #[test]
    fn nothing_else_is_signed_or_verified() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = std::collections::BTreeMap::new();
        for dir in [
            "panpak/src",
            "panpak-core/src",
            "panpak-stub/src",
            "panpak-icon/src",
            "panpak-sandbox-helper/src",
        ] {
            let mut todo = vec![root.join(dir)];
            while let Some(d) = todo.pop() {
                for e in std::fs::read_dir(&d).unwrap().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        todo.push(p);
                    } else if p.extension().is_some_and(|x| x == "rs") {
                        let text = std::fs::read_to_string(&p).unwrap();
                        let code = without_tests(&text);
                        let n = USES.iter().map(|w| code.matches(w).count()).sum::<usize>();
                        if n > 0 {
                            let name = p
                                .strip_prefix(&root)
                                .unwrap()
                                .to_string_lossy()
                                .into_owned();
                            found.insert(name, n);
                        }
                    }
                }
            }
        }
        let want = [
            // Package: `pack` and `resign` sign, by the key or by `sign_with_command` (its definition, its callers, its check); `update` and the SBOM of an address
            // verify. Succession: the caller of `sign_step`, and `sign_with_command` for a step. Release: `release` signs, `install-runtime` verifies.
            ("panpak/src/main.rs", 11),
            // Package: the two readers of a signed manifest.
            ("panpak-core/src/lib.rs", 2),
            // Release: the message and its check.
            ("panpak-core/src/releasesig.rs", 2),
            // Succession: `sign_step` and its signature, `follow`.
            ("panpak-core/src/trust.rs", 3),
        ];
        assert_eq!(
            found,
            want.iter().map(|(f, n)| (f.to_string(), *n)).collect(),
            "a signature was added or taken away: is it in the table of this file, with a label of its own?"
        );
    }

    /// One key for everything, the worst case. Each signature is put in the place of every other, and checked by the function that Panpak uses for that kind.
    #[test]
    fn a_signature_of_one_kind_is_refused_in_the_place_of_every_other() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let to = SigningKey::from_bytes(&[4; 32]);
        let name = |k: &SigningKey| format!("ed25519:{}", crate::hex(k.verifying_key().as_bytes()));
        let app = "org.example.app";
        let next_recovery = [5u8; 32];
        let commit = |r: &[u8; 32]| format!("blake3:{}", crate::hex(r));
        let manifest = format!(
            "[app]\nid = \"{app}\"\nname = \"A\"\nversion = \"1\"\nentry = \"a\"\n[format]\nmin_panpak = 1\ncritical = [\"release.channel\", \"release.floor\", \"release.revision\", \"release.security\", \"trust.recovery\", \"trust.root\", \"trust.threshold\"]\ncompression = \"zstd\"\nchunking = \"c\"\npacked_by = \"t\"\n[release]\nrevision = 1\n[trust]\nthreshold = 1\nroot = [\"{}\"]\nrecovery = \"{}\"\n",
            name(&key),
            commit(&next_recovery)
        );
        let (index_root, archive) = ([6u8; 32], [6u8; 32]);
        let messages: [(&str, &str, Vec<u8>); 4] = [
            (
                "package",
                "package",
                crate::package_message(1, 0, &index_root, manifest.as_bytes()),
            ),
            (
                "succession by the root",
                "succession",
                trust::succession_message(
                    app,
                    false,
                    &key.verifying_key(),
                    &to.verifying_key(),
                    &next_recovery,
                ),
            ),
            (
                "succession by the recovery key",
                "succession",
                trust::succession_message(
                    app,
                    true,
                    &key.verifying_key(),
                    &to.verifying_key(),
                    &next_recovery,
                ),
            ),
            (
                "release",
                "release",
                releasesig::message("1.0", "x86_64-unknown-linux-musl", &archive),
            ),
        ];
        // Each message begins with the label of its kind and with no other, and every label has a message here.
        for (made_for, kind, message) in &messages {
            for (name, label) in &LABELS {
                assert_eq!(
                    message.starts_with(label),
                    kind == name,
                    "{made_for}: {name}"
                );
            }
        }
        for (name, _) in &LABELS {
            assert!(
                messages.iter().any(|(_, kind, _)| kind == name),
                "{name} has no message in this test"
            );
        }
        let good = |kind: &str, sig: &[u8; 64]| -> bool {
            let follow = |by_recovery: bool| {
                let pin = trust::Pin {
                    root: if by_recovery { name(&to) } else { name(&key) },
                    recovery: if by_recovery {
                        trust::commitment_of(&key.verifying_key())
                    } else {
                        commit(&next_recovery)
                    },
                };
                let new = trust::Trust {
                    root: vec![name(&to)],
                    recovery: commit(&next_recovery),
                    chain: vec![trust::Step {
                        from: name(&key),
                        to: name(&to),
                        recovery: commit(&next_recovery),
                        by: if by_recovery { "recovery" } else { "root" }.into(),
                        sig: crate::hex(sig),
                    }],
                    threshold: 1,
                    domain: None,
                };
                trust::follow(app, &pin, &new).is_ok()
            };
            match kind {
                "package" => {
                    let ft = crate::Footer {
                        version: 1,
                        flags: 0,
                        index_off: 0,
                        index_len: 1,
                        man_off: 1,
                        man_len: manifest.len() as u64,
                        root: index_root,
                    };
                    // The signature is checked before the index, which is not a real one here: an accepted signature ends with another error.
                    let parts = [manifest.as_bytes(), &crate::encode_sig_block(sig)].concat();
                    let e = crate::verify_parts(&ft, &parts, &[0]).unwrap_err();
                    let code = crate::code_of(&e, crate::ErrorCode::E0000);
                    assert!(
                        matches!(code, crate::ErrorCode::E1001 | crate::ErrorCode::E0000),
                        "{e:#}"
                    );
                    code != crate::ErrorCode::E1001
                }
                "succession by the root" => follow(false),
                "succession by the recovery key" => follow(true),
                "release" => releasesig::ReleaseSignature {
                    version: "1.0".into(),
                    target: "x86_64-unknown-linux-musl".into(),
                    sha256: archive,
                    sig: *sig,
                }
                .verify(&key.verifying_key(), &archive)
                .is_ok(),
                _ => unreachable!(),
            }
        };
        for (made_for, _, message) in &messages {
            let sig = key.sign(message).to_bytes();
            for (place, _, _) in &messages {
                assert_eq!(
                    good(place, &sig),
                    made_for == place,
                    "a signature of `{made_for}` in the place of `{place}`"
                );
            }
        }
        // And one with no label at all, over the hash or over the bytes that each kind protects.
        for bytes in [&archive[..], &index_root[..], manifest.as_bytes()] {
            let sig = key.sign(bytes).to_bytes();
            for (place, _, _) in &messages {
                assert!(
                    !good(place, &sig),
                    "a signature without a label in the place of `{place}`"
                );
            }
        }
    }
}
