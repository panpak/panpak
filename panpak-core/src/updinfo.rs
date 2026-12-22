// SPDX-License-Identifier: MIT OR Apache-2.0
//! The update information of an AppImage (`origin.update_info`, PANPAK-FORMAT.md section 3.1.15): where the author of the original file publishes
//! its updates, as the AppImage says it in the `.upd_info` section of its runtime. `convert` reads it and writes it into the signed manifest of a
//! converted package; nothing in this version follows it.
//!
//! The text has the form of the AppImage specification, `type|field|...`. Three types are known and checked field by field: the two of the AppImage
//! specification, and `electron-builder`, the channel of the Electron apps that electron-builder makes (their `resources/app-update.yml`), which
//! have no `.upd_info`. A text of another type is kept and not used, so that a later version can know more types without a new generation of the format.

use anyhow::{bail, ensure, Result};

/// At most this many bytes.
pub const MAX_LEN: usize = 1024;

/// What a checked text says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateInfo {
    /// `zsync|<https address of the .zsync file>`.
    Zsync { url: String },
    /// `gh-releases-zsync|<owner>|<repository>|<tag>|<name of the .zsync file, with * for any text>`.
    GithubReleasesZsync {
        owner: String,
        repo: String,
        tag: String,
        file: String,
    },
    /// `electron-builder|github|<owner>|<repository>`: the releases of a repository of GitHub, whose `latest-linux.yml` names the AppImage and its
    /// SHA-512.
    ElectronBuilderGithub { owner: String, repo: String },
    /// `electron-builder|generic|<https address of the folder that holds latest-linux.yml>`.
    ElectronBuilderGeneric { url: String },
    /// A type that this version does not know: kept, not used.
    Other { kind: String },
}

fn name_chars(s: &str, max: usize, extra: &[u8]) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b) || extra.contains(&b))
}

/// An address of `https` whose host is a name of the DNS: no user, no port, no address of IP (section 3.1.15). `what` names the field in the error.
fn https_address(url: &str, what: &str) -> Result<()> {
    let Some(rest) = url.strip_prefix("https://") else {
        bail!("the address of {what} must start with https://");
    };
    // The host is a name of the DNS: no user, no port, no address of IP, nothing that a parser of addresses reads in another way.
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let labels: Vec<&str> = host.split('.').collect();
    ensure!(
        labels.len() >= 2
            && labels.iter().all(|l| {
                !l.is_empty()
                    && l.len() <= 63
                    && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            && labels[labels.len() - 1]
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic()),
        "the host of the {what} address must be a name such as example.org, without a user, a port or an IP address"
    );
    Ok(())
}

/// Check a text by the rules of section 3.1.15. Every byte is printable ASCII without a space; the first field is the type.
pub fn parse(s: &str) -> Result<UpdateInfo> {
    ensure!(s.len() <= MAX_LEN, "longer than {MAX_LEN} bytes");
    ensure!(
        s.bytes().all(|b| (0x21..=0x7e).contains(&b)),
        "only printable ASCII characters without spaces"
    );
    let fields: Vec<&str> = s.split('|').collect();
    ensure!(fields.len() >= 2, "the form is type|field|...");
    let kind = fields[0];
    ensure!(
        !kind.is_empty()
            && kind.len() <= 32
            && kind
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "the type (before the first |) must be 1 to 32 of a-z, 0-9 and -"
    );
    match kind {
        "zsync" => {
            ensure!(
                fields.len() == 2,
                "zsync takes one field: zsync|<https address>"
            );
            let url = fields[1];
            https_address(url, "zsync")?;
            Ok(UpdateInfo::Zsync { url: url.into() })
        }
        "gh-releases-zsync" => {
            ensure!(
                fields.len() == 5,
                "gh-releases-zsync takes four fields: gh-releases-zsync|<owner>|<repository>|<tag>|<file>"
            );
            let (owner, repo, tag, file) = (fields[1], fields[2], fields[3], fields[4]);
            ensure!(
                name_chars(owner, 100, b"") && name_chars(repo, 100, b""),
                "owner and repository must be 1 to 100 characters: A-Z, a-z, 0-9, '.', '_' or '-'"
            );
            ensure!(
                name_chars(tag, 100, b""),
                "the tag is `latest` or 1 to 100 of A-Z, a-z, 0-9, ., _ and -"
            );
            ensure!(
                name_chars(file, 200, b"*+") && file.ends_with(".zsync"),
                "the file is 1 to 200 of A-Z, a-z, 0-9, ., _, -, + and *, and ends with .zsync"
            );
            ensure!(
                [owner, repo, tag, file].iter().all(|n| !n.starts_with('.')),
                "a name does not start with ."
            );
            Ok(UpdateInfo::GithubReleasesZsync {
                owner: owner.into(),
                repo: repo.into(),
                tag: tag.into(),
                file: file.into(),
            })
        }
        "electron-builder" => match fields.get(1).copied() {
            Some("github") => {
                ensure!(
                    fields.len() == 4,
                    "electron-builder|github takes two fields: electron-builder|github|<owner>|<repository>"
                );
                let (owner, repo) = (fields[2], fields[3]);
                ensure!(
                    name_chars(owner, 100, b"") && name_chars(repo, 100, b""),
                    "owner and repository must be 1 to 100 characters: A-Z, a-z, 0-9, '.', '_' or '-'"
                );
                ensure!(
                    !owner.starts_with('.') && !repo.starts_with('.'),
                    "a name does not start with ."
                );
                Ok(UpdateInfo::ElectronBuilderGithub {
                    owner: owner.into(),
                    repo: repo.into(),
                })
            }
            Some("generic") => {
                ensure!(
                    fields.len() == 3,
                    "electron-builder|generic takes one field: electron-builder|generic|<https address>"
                );
                https_address(fields[2], "electron-builder")?;
                Ok(UpdateInfo::ElectronBuilderGeneric {
                    url: fields[2].into(),
                })
            }
            _ => bail!("the provider of electron-builder is github or generic"),
        },
        _ => Ok(UpdateInfo::Other { kind: kind.into() }),
    }
}

/// The line that `inspect` and `doctor` show for `origin.update_info`. A Reader ignores a text out of the rules (section 3.1.15) and says why,
/// without the text itself, which may hold anything.
pub fn shown(u: &str) -> String {
    match parse(u) {
        Ok(_) => format!("updates of the original file (not followed by this panpak): {u}"),
        Err(e) => format!(
            "updates of the original file: ignored, the text does not follow PANPAK-FORMAT.md section 3.1.15 ({e})"
        ),
    }
}

/// The text of the `.upd_info` section of the ELF runtime at the start of an AppImage, up to its first NUL; `None` when the file is not a
/// little-endian ELF64, has no such section, or the section is empty or out of `head`. `head` is the start of the file (the runtime is small;
/// `convert` reads 64 MiB).
pub fn read_section(head: &[u8]) -> Option<String> {
    let u16_at = |o: usize| head.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |b: &[u8], o: usize| {
        b.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let u64_at = |b: &[u8], o: usize| {
        b.get(o..o + 8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    };
    if head.get(..6)? != b"\x7fELF\x02\x01" {
        return None;
    }
    let shoff = usize::try_from(u64_at(head, 0x28)?).ok()?;
    let (entsize, num, strndx) = (
        u16_at(0x3A)? as usize,
        u16_at(0x3C)? as usize,
        u16_at(0x3E)? as usize,
    );
    if entsize < 64 || num == 0 || num > 4096 || strndx >= num {
        return None;
    }
    let table = head.get(shoff..shoff.checked_add(entsize.checked_mul(num)?)?)?;
    let range = |i: usize| -> Option<&[u8]> {
        let o = i * entsize;
        let off = usize::try_from(u64_at(table, o + 0x18)?).ok()?;
        let size = usize::try_from(u64_at(table, o + 0x20)?).ok()?;
        head.get(off..off.checked_add(size)?)
    };
    let names = range(strndx)?;
    // Each name is compared on its first ten bytes only, and the body is read up to MAX_LEN + 1 bytes: a file whose names have no end, or whose
    // section is tens of MiB, costs no more than a small one (the text is then too long for `parse`).
    const WANT: &[u8] = b".upd_info\0";
    for i in 0..num {
        let n = u32_at(table, i * entsize)? as usize;
        if names.get(n..n.saturating_add(WANT.len())) == Some(WANT) {
            let body = range(i)?;
            let body = &body[..body.len().min(MAX_LEN + 1)];
            let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
            // Bytes that are not UTF-8 are kept as replacement characters, which `parse` refuses: the text is then named in the note.
            let text = String::from_utf8_lossy(&body[..end]).into_owned();
            return (!text.is_empty()).then_some(text);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_known_types_are_read_field_by_field() {
        assert_eq!(
            parse("zsync|https://download.example.org/App-x86_64.AppImage.zsync").unwrap(),
            UpdateInfo::Zsync {
                url: "https://download.example.org/App-x86_64.AppImage.zsync".into()
            }
        );
        assert!(matches!(
            parse("zsync|https://gitlab.example.org/a/-/jobs/artifacts/1.4.x/raw/A.AppImage.zsync?job=appimage:linux").unwrap(),
            UpdateInfo::Zsync { .. }
        ));
        assert_eq!(
            parse("gh-releases-zsync|FreeCAD|FreeCAD|latest|FreeCAD*x86_64*.AppImage.zsync")
                .unwrap(),
            UpdateInfo::GithubReleasesZsync {
                owner: "FreeCAD".into(),
                repo: "FreeCAD".into(),
                tag: "latest".into(),
                file: "FreeCAD*x86_64*.AppImage.zsync".into()
            }
        );
        // The Electron apps of electron-builder (tldraw 1.27, Super Productivity): the channel of resources/app-update.yml.
        assert_eq!(
            parse("electron-builder|github|super-productivity|super-productivity").unwrap(),
            UpdateInfo::ElectronBuilderGithub {
                owner: "super-productivity".into(),
                repo: "super-productivity".into()
            }
        );
        assert_eq!(
            parse("electron-builder|generic|https://updates.example.org/app/").unwrap(),
            UpdateInfo::ElectronBuilderGeneric {
                url: "https://updates.example.org/app/".into()
            }
        );
        assert_eq!(
            parse("pling-v1-zsync|1234|App*.AppImage").unwrap(),
            UpdateInfo::Other {
                kind: "pling-v1-zsync".into()
            }
        );
    }

    #[test]
    fn the_shown_line_names_a_good_text_and_never_a_bad_one() {
        let good = "zsync|https://example.org/A.zsync";
        assert!(shown(good).ends_with(good));
        let bad = shown("zsync|https://127.0x1/\u{1b}[2J.zsync");
        assert!(bad.starts_with("updates of the original file: ignored,"));
        assert!(!bad.contains('\u{1b}') && !bad.contains("127.0x1"), "{bad}");
    }

    #[test]
    fn texts_out_of_the_rules_are_refused() {
        for bad in [
            "",
            "guess",
            "zsync|App.AppImage.zsync",
            "zsync|http://example.org/A.zsync",
            "zsync|https:///A.zsync",
            "zsync|https://user@example.org/A.zsync",
            "zsync|https://example.org:443/A.zsync",
            "zsync|https://127.0.0.1/A.zsync",
            "zsync|https://[::1]/A.zsync",
            "zsync|https://localhost/A.zsync",
            "zsync|https://a\\b.org/A.zsync",
            "zsync|https://ex%61mple.org/A.zsync",
            "zsync|https://example..org/A.zsync",
            "zsync|https://example.org./A.zsync",
            "zsync|https://127.0x1/A.zsync",
            "zsync|https://127.0.0.0x1/A.zsync",
            "zsync|https://example.1org/A.zsync",
            "zsync|https://example.org/A.zsync|more",
            "zsync|https://example.org/a b.zsync",
            "gh-releases-zsync|o|r|latest",
            "gh-releases-zsync|o|r|latest|A.AppImage",
            "gh-releases-zsync|o/x|r|latest|A.zsync",
            "gh-releases-zsync|..|r|latest|A.zsync",
            "gh-releases-zsync|o|r|latest|../A.zsync",
            "gh-releases-zsync|o|r|v1/../x|A.zsync",
            "gh-releases-zsync|o|r|..|A.zsync",
            "gh-releases-zsync|o|r|.x|A.zsync",
            "Zsync|https://example.org/A.zsync",
            "electron-builder|github|o",
            "electron-builder|github|o|r|x",
            "electron-builder|github|o/x|r",
            "electron-builder|github|..|r",
            "electron-builder|github|o|.r",
            "electron-builder|generic|http://example.org/",
            "electron-builder|generic|https://127.0.0.1/",
            "electron-builder|generic|https://user@example.org/",
            "electron-builder|generic|https://example.org/|x",
            "electron-builder|s3|bucket",
            "electron-builder|",
            "electron-builder|GitHub|o|r",
            "zsync|https://example.org/\u{e9}.zsync",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} must be refused");
        }
        let long = format!("zsync|https://example.org/{}.zsync", "a".repeat(MAX_LEN));
        assert!(parse(&long).is_err());
        // Exactly MAX_LEN bytes is accepted; a type of 33 bytes is not.
        let head = "zsync|https://example.org/";
        let exact = format!("{head}{}", "a".repeat(MAX_LEN - head.len()));
        assert_eq!(exact.len(), MAX_LEN);
        assert!(parse(&exact).is_ok());
        assert!(parse(&format!("{}|x", "a".repeat(33))).is_err());
        assert!(parse(&format!("{}|x", "a".repeat(32))).is_ok());
    }

    /// A small ELF64 head with the sections `.shstrtab` and, when given, `.upd_info`.
    fn elf_with(upd: Option<&[u8]>) -> Vec<u8> {
        let mut f = vec![0u8; 64];
        f[..6].copy_from_slice(b"\x7fELF\x02\x01");
        let names = b"\0.shstrtab\0.upd_info\0";
        let names_off = f.len();
        f.extend_from_slice(names);
        let upd_off = f.len();
        if let Some(u) = upd {
            f.extend_from_slice(u);
        }
        let shoff = f.len();
        let mut sh = |name: u32, off: usize, size: usize| {
            let mut e = vec![0u8; 64];
            e[..4].copy_from_slice(&name.to_le_bytes());
            e[0x18..0x20].copy_from_slice(&(off as u64).to_le_bytes());
            e[0x20..0x28].copy_from_slice(&(size as u64).to_le_bytes());
            f.extend_from_slice(&e);
        };
        sh(0, 0, 0);
        sh(1, names_off, names.len());
        let num = if let Some(u) = upd {
            sh(11, upd_off, u.len());
            3
        } else {
            2
        };
        f[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
        f[0x3A..0x3C].copy_from_slice(&64u16.to_le_bytes());
        f[0x3C..0x3E].copy_from_slice(&(num as u16).to_le_bytes());
        f[0x3E..0x40].copy_from_slice(&1u16.to_le_bytes());
        f
    }

    #[test]
    fn the_section_is_read_up_to_its_first_nul() {
        let mut body = b"zsync|https://example.org/A.zsync".to_vec();
        body.extend_from_slice(&[0u8; 32]);
        assert_eq!(
            read_section(&elf_with(Some(&body))).as_deref(),
            Some("zsync|https://example.org/A.zsync")
        );
        assert_eq!(read_section(&elf_with(Some(&[0u8; 16]))), None);
        assert_eq!(read_section(&elf_with(None)), None);
        assert_eq!(read_section(b"not an elf"), None);
        // Bytes that are not UTF-8 come back, and parse refuses them.
        let got = read_section(&elf_with(Some(b"zsync|https://example.org/\xff.zsync\0"))).unwrap();
        assert!(parse(&got).is_err());
        // A table that points past the end of what was read gives nothing, never a panic.
        let mut cut = elf_with(Some(b"zsync|https://example.org/A.zsync\0"));
        cut.truncate(cut.len() - 10);
        assert_eq!(read_section(&cut), None);
        let mut big = elf_with(Some(b"x\0"));
        big[0x28..0x30].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(read_section(&big), None);
        // A body longer than MAX_LEN is read only up to MAX_LEN + 1 bytes, which `parse` then refuses.
        let long = format!("zsync|https://example.org/{}", "a".repeat(4 * MAX_LEN));
        let got = read_section(&elf_with(Some(long.as_bytes()))).unwrap();
        assert_eq!(got.len(), MAX_LEN + 1);
        assert!(parse(&got).is_err());
    }

    /// 4096 section headers that all name the same name of 8 MiB with no end: each name is looked at on ten bytes, so this is quick, and
    /// more than 4096 headers are not read at all.
    #[test]
    fn hostile_section_tables_cost_little() {
        let n = 4096usize;
        let mut f = vec![0u8; 64];
        f[..6].copy_from_slice(b"\x7fELF\x02\x01");
        // The name table: a name of 8 MiB that does end (a reader that scans each name to its end reads 32 GiB here), then ".upd_info".
        let names_off = f.len();
        f.extend(std::iter::repeat_n(b'x', 8 << 20));
        f.push(0);
        let upd_name = (f.len() - names_off) as u32;
        f.extend_from_slice(b".upd_info\0");
        let names_len = f.len() - names_off;
        let body_off = f.len();
        f.extend_from_slice(b"zsync|https://example.org/A.zsync\0");
        let shoff = f.len();
        let header = |f: &mut Vec<u8>, name: u32, off: usize, size: usize| {
            let mut e = vec![0u8; 64];
            e[..4].copy_from_slice(&name.to_le_bytes());
            e[0x18..0x20].copy_from_slice(&(off as u64).to_le_bytes());
            e[0x20..0x28].copy_from_slice(&(size as u64).to_le_bytes());
            f.extend_from_slice(&e);
        };
        for _ in 0..n {
            header(&mut f, 0, names_off, names_len);
        }
        // Header 4097 (index 4096) is a good .upd_info section.
        header(&mut f, upd_name, body_off, 34);
        f[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
        f[0x3A..0x3C].copy_from_slice(&64u16.to_le_bytes());
        f[0x3C..0x3E].copy_from_slice(&(n as u16).to_le_bytes());
        let t = std::time::Instant::now();
        assert_eq!(read_section(&f), None);
        assert!(
            t.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            t.elapsed()
        );
        // With 4097 headers the good one is there, but a table of more than 4096 is not read at all.
        f[0x3C..0x3E].copy_from_slice(&((n + 1) as u16).to_le_bytes());
        assert_eq!(read_section(&f), None);
        // The same section as the second of two headers is found: the checks above test the bounds, not a broken file.
        let mut g = f.clone();
        g.copy_within(shoff + n * 64..shoff + (n + 1) * 64, shoff + 64);
        g[0x3C..0x3E].copy_from_slice(&2u16.to_le_bytes());
        assert_eq!(
            read_section(&g).as_deref(),
            Some("zsync|https://example.org/A.zsync")
        );
    }
}
