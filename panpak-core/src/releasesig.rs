// SPDX-License-Identifier: MIT OR Apache-2.0
//! The signature of a release archive (RELEASE.md): the file `<archive>.sig`. It signs a message with a label of its own, as a package and a succession do
//! (`signed::LABELS`), with the version, the target and the SHA-256 of the archive inside, so it holds for that archive, that version and that machine only, and is
//! never read as the signature of something else.
use crate::{coded, ErrorCode};
use anyhow::Result;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

/// Label of the message that a release signature covers.
pub const LABEL_RELEASE: &[u8] = b"panpak/release/v1\0";
/// The first line of the file: the label in words.
const HEAD: &str = "panpak/release/v1";
/// A larger file is no release signature.
pub const MAX_LEN: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseSignature {
    pub version: String,
    pub target: String,
    pub sha256: [u8; 32],
    pub sig: [u8; 64],
}

/// Whether a version or a target of a release has only the characters of a file name (`panpak-<version>-<target>.tar.gz`).
pub fn plain(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

/// The bytes that the signature covers: the label, the version and the target (each with its length first), the SHA-256 of the archive.
pub fn message(version: &str, target: &str, sha256: &[u8; 32]) -> Vec<u8> {
    let mut m = LABEL_RELEASE.to_vec();
    for s in [version, target] {
        m.extend_from_slice(&(s.len() as u16).to_le_bytes());
        m.extend_from_slice(s.as_bytes());
    }
    m.extend_from_slice(sha256);
    m
}

pub fn sign(key: &SigningKey, version: &str, target: &str, sha256: [u8; 32]) -> ReleaseSignature {
    ReleaseSignature {
        version: version.into(),
        target: target.into(),
        sha256,
        sig: key.sign(&message(version, target, &sha256)).to_bytes(),
    }
}

impl ReleaseSignature {
    /// The file: five lines, always in this order.
    pub fn render(&self) -> String {
        format!(
            "{HEAD}\nversion={}\ntarget={}\nsha256={}\nsignature={}\n",
            self.version,
            self.target,
            crate::hex(&self.sha256),
            crate::hex(&self.sig)
        )
    }

    /// The one form that `render` writes; anything else is refused.
    pub fn parse(file: &[u8]) -> Result<ReleaseSignature> {
        let read = || -> Option<ReleaseSignature> {
            let text = std::str::from_utf8(file).ok()?;
            let mut lines = text.strip_suffix('\n')?.split('\n');
            if lines.next()? != HEAD {
                return None;
            }
            let mut value = |key: &str| lines.next()?.strip_prefix(key);
            let (version, target) = (value("version=")?, value("target=")?);
            let s = ReleaseSignature {
                version: version.into(),
                target: target.into(),
                sha256: unhex(value("sha256=")?)?,
                sig: unhex(value("signature=")?)?,
            };
            (lines.next().is_none() && plain(version) && plain(target)).then_some(s)
        };
        read().ok_or_else(|| {
            coded(
                ErrorCode::E1000,
                format!("the release signature is not of the form `{HEAD}` (RELEASE.md): nothing was installed"),
            )
        })
    }

    /// `archive` is the SHA-256 of the file that is there.
    pub fn verify(&self, key: &VerifyingKey, archive: &[u8; 32]) -> Result<()> {
        if self.sha256 != *archive {
            return Err(coded(
                ErrorCode::E1000,
                "the release signature is of another archive: nothing was installed",
            ));
        }
        key.verify_strict(
            &message(&self.version, &self.target, archive),
            &Signature::from_bytes(&self.sig),
        )
        .map_err(|_| {
            coded(
                ErrorCode::E1000,
                "invalid release signature: nothing was installed",
            )
        })
    }
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let b = s.as_bytes();
    if b.len() != 2 * N
        || !b
            .iter()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
    {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_signature_goes_round_and_holds_for_its_values_only() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let public = key.verifying_key();
        let s = sign(&key, "1.4.0", "x86_64-unknown-linux-musl", [9; 32]);
        assert_eq!(ReleaseSignature::parse(s.render().as_bytes()).unwrap(), s);
        s.verify(&public, &[9; 32]).unwrap();
        assert!(s.verify(&public, &[8; 32]).is_err(), "another archive");
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key();
        assert!(s.verify(&other, &[9; 32]).is_err(), "another key");
        for t in [
            ReleaseSignature {
                version: "1.4.1".into(),
                ..s.clone()
            },
            ReleaseSignature {
                target: "aarch64-unknown-linux-musl".into(),
                ..s.clone()
            },
            // The two texts cannot give and take a character: each has its length.
            ReleaseSignature {
                version: "1.4.0x".into(),
                target: "86_64-unknown-linux-musl".into(),
                ..s.clone()
            },
        ] {
            assert!(t.verify(&public, &[9; 32]).is_err(), "{t:?}");
        }
        // The same version and archive, signed without a label, as before.
        let bare = ReleaseSignature {
            sig: key.sign(&[9; 32]).to_bytes(),
            ..s.clone()
        };
        assert!(bare.verify(&public, &[9; 32]).is_err());
    }

    #[test]
    fn any_other_form_of_the_file_is_refused() {
        let good = sign(
            &SigningKey::from_bytes(&[7; 32]),
            "1.4.0",
            "x86_64-a",
            [9; 32],
        )
        .render();
        assert!(ReleaseSignature::parse(good.as_bytes()).is_ok());
        let long = "9".repeat(65);
        for bad in [
            String::new(),
            good.trim_end().to_string(),
            format!("{good}\n"),
            format!("{good}version=1.4.0\n"),
            good.replace('\n', "\r\n"),
            good.replace("release/v1", "release/v2"),
            good.replace(
                "version=1.4.0\ntarget=x86_64-a",
                "target=x86_64-a\nversion=1.4.0",
            ),
            good.replace("1.4.0", ""),
            good.replace("1.4.0", "1.4 0"),
            good.replace("1.4.0", "../1.4.0"),
            good.replace("1.4.0", &long),
            good.replace("sha256=09", "sha256=0"),
            good.replace("sha256=0909", "sha256=0G09"),
            good.replace("sha256=0909", "sha256=+909"),
            good.to_uppercase(),
        ] {
            assert!(ReleaseSignature::parse(bad.as_bytes()).is_err(), "{bad:?}");
        }
        assert!(
            ReleaseSignature::parse(&[7; 64]).is_err(),
            "the raw signature of before"
        );
        assert!(ReleaseSignature::parse(&[0xff, b'\n']).is_err());
        assert!((good.len() as u64) < MAX_LEN);
    }
}
