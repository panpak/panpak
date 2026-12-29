// SPDX-License-Identifier: MIT OR Apache-2.0
//! The record of an installed version. PANPAK-FORMAT.md section 6.3.
//!
//! The store keeps one copy of the content of an app: the tree. What stays of the package is its signed tail: the compressed
//! index, the manifest, the signature and a footer, in a file with its own magic (`PANR`). The signed message is
//! `manifest || root`, where `root` is the hash of the raw index, so the signature of the package stays valid for the record
//! and `verify` reads it unchanged. The record has no stub and no chunks.
//!
//! A record is never a package: `read_footer` (what `install`, `update` and every reader of packages use) refuses it with
//! `PANPAK-E0010`, and `panpak-stub` runs a record only from `<store>/packages/`.
use crate::{coded, encode_footer, read_at, ErrorCode, Footer, FOOTER_LEN, MAGIC};
use anyhow::{ensure, Result};
use std::{fs::File, path::Path};

/// Magic of the footer of a record. Differs from `MAGIC` in the third byte, so that no reader of packages takes one for the other.
pub const RECORD_MAGIC: &[u8; 8] = b"PANR\0\x01\0\0";

/// What a reader of packages says when it is given a record.
pub const NOT_A_PACKAGE: &str = "this file is the record of an installed version, kept in the Panpak store: it holds the signed index and manifest, not the program or its files, so it cannot be installed or run from outside the store; install the .panpak package";

/// The record of the package `f` (whose footer is `ft`, already verified): index, manifest, signature, footer.
pub fn make_record(f: &mut File, ft: &Footer) -> Result<Vec<u8>> {
    let index = read_at(f, ft.index_off, ft.index_len)?;
    let size = f.metadata()?.len();
    let man_sig = read_at(f, ft.man_off, ft.man_len + crate::sig_block_len(size, ft))?;
    let (man, sig) = man_sig.split_at(ft.man_len as usize);
    Ok(record_bytes(&index, man, sig, ft.root))
}

/// The record from its parts, as `update` has them after it read the footer, manifest, signature block and index of a remote package.
pub fn record_bytes(index_comp: &[u8], manifest: &[u8], sig: &[u8], root: [u8; 32]) -> Vec<u8> {
    let footer = Footer {
        version: crate::FORMAT_VERSION,
        flags: crate::FORMAT_FLAGS,
        index_off: 0,
        index_len: index_comp.len() as u64,
        man_off: index_comp.len() as u64,
        man_len: manifest.len() as u64,
        root,
    };
    let mut b = encode_footer(&footer);
    b[0..8].copy_from_slice(RECORD_MAGIC);
    let mut out = Vec::with_capacity(index_comp.len() + manifest.len() + sig.len() + b.len());
    out.extend_from_slice(index_comp);
    out.extend_from_slice(manifest);
    out.extend_from_slice(sig);
    out.extend_from_slice(&b);
    out
}

/// A package or a record, opened and verified (signature, root hash of the index): what every reader of installed apps needs.
pub struct Opened {
    pub file: File,
    pub footer: Footer,
    pub is_record: bool,
    pub manifest: crate::Manifest,
    pub raw_index: Vec<u8>,
}

/// Open `path` as a package or a record and verify it.
pub fn open_verified(path: &Path) -> Result<Opened> {
    let mut file = File::open(path).map_err(|e| anyhow::anyhow!("open {}: {e}", path.display()))?;
    let (footer, is_record) = read_any_footer(&mut file)?;
    let (manifest, raw_index) = crate::verify(&mut file, &footer)?;
    Ok(Opened {
        file,
        footer,
        is_record,
        manifest,
        raw_index,
    })
}

/// What came of reading the record of an installed version. "This panpak cannot read it" is never "it is not there": what may delete or replace files of an app must
/// tell the cases apart (PANPAK-FORMAT.md section 6.8).
pub enum Look {
    Readable(Box<Opened>),
    /// There is no such file.
    Missing,
    /// Made with a newer panpak (`PANPAK-E0002`): another panpak reads it.
    Newer(anyhow::Error),
    /// The file was read and is not a whole record.
    Damaged(anyhow::Error),
    /// The system did not give the file (permissions, a fault of the disk): nothing is known about it.
    NotRead(anyhow::Error),
}

/// Open the record at `path` and say what it is.
pub fn look(path: &Path) -> Look {
    match File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Look::Missing,
        Err(e) => return Look::NotRead(e.into()),
        Ok(_) => {}
    }
    match open_verified(path) {
        Ok(o) => Look::Readable(Box::new(o)),
        Err(e) if crate::code_of(&e, ErrorCode::E2000) == ErrorCode::E0002 => Look::Newer(e),
        Err(e) if not_read(&e) => Look::NotRead(e),
        Err(e) => Look::Damaged(e),
    }
}

/// Did the system fail to give the bytes? A file that ends too soon is a damaged file, not a fault of the reading.
pub fn not_read(e: &anyhow::Error) -> bool {
    e.chain()
        .filter_map(|c| c.downcast_ref::<std::io::Error>())
        .any(|io| io.raw_os_error().is_some())
}

/// The record of an installed version, for a command that needs it: an error says which of the cases of `look` it is and what to do.
pub fn open_installed(path: &Path, app_id: &str) -> Result<Opened> {
    match look(path) {
        Look::Readable(o) => Ok(*o),
        other => Err(cannot_read(other, app_id, false)),
    }
}

/// The end of an error of a command that changed nothing; empty when it did.
pub fn unchanged(changed: bool) -> &'static str {
    if changed {
        ""
    } else {
        "; nothing was changed"
    }
}

/// The error of a command that cannot go on without the record of `app_id`. `changed`: the command did something before, so the error does not say that nothing was changed.
pub fn cannot_read(what: Look, app_id: &str, changed: bool) -> anyhow::Error {
    let kept = unchanged(changed);
    match what {
        Look::Readable(_) => anyhow::anyhow!("the record of {app_id} is readable"),
        Look::Missing => coded(
            ErrorCode::E2007,
            format!("the record of the installed version of {app_id} is missing: install the app again (its data stays)"),
        ),
        Look::Newer(_) => coded(
            ErrorCode::E0002,
            format!("{app_id} was made with a newer Panpak: update Panpak{kept}"),
        ),
        Look::Damaged(e) => coded(
            ErrorCode::E2007,
            format!("the record of the installed version of {app_id} is damaged: install the app again (its data stays) ({e})"),
        ),
        Look::NotRead(e) => coded(
            ErrorCode::E2000,
            format!("the record of the installed version of {app_id} could not be read now{kept} ({e})"),
        ),
    }
}

/// The app id and the root in the name of a record, `<id>@<version>@<root>.rec` (or with a part more, `place`); also of the file that is being written
/// (`.rec.tmp<pid>`). `None` for any other name.
pub fn name_parts(name: &str) -> Option<(&str, &str)> {
    let stem = match name.strip_suffix(".rec") {
        Some(s) => s,
        None if crate::removal::is_record_tmp(name) => name.rsplit_once(".rec.tmp")?.0,
        None => return None,
    };
    let parts: Vec<&str> = stem.split('@').collect();
    let (id, root) = match parts[..] {
        [id, _, root] | [id, _, root, _] => (id, root),
        _ => return None,
    };
    (crate::validate_app_id(id).is_ok() && crate::removal::valid_root(root)).then_some((id, root))
}

/// The roots that the record at `path` may have, when it cannot be opened: the one of its name and, when the end of the file looks like a footer, the one there. Used only
/// to keep files, so one too many does no harm. `None` when the name does not say the root: then nothing can be told apart.
pub fn possible_roots(path: &Path) -> Option<Vec<String>> {
    let (_, root) = name_parts(path.file_name()?.to_str()?)?;
    let mut roots = vec![root.to_string()];
    let in_footer = File::open(path).ok().and_then(|mut f| {
        let size = f.metadata().ok()?.len();
        let b = read_at(&mut f, size.checked_sub(FOOTER_LEN)?, FOOTER_LEN).ok()?;
        (&b[0..8] == RECORD_MAGIC).then(|| crate::hex(&b[48..80]))
    });
    roots.extend(in_footer.filter(|r| r != root));
    Some(roots)
}

/// Does this version carry the mark of a security update for the one that is installed? `[release].security` is the number of the latest revision
/// that fixed a vulnerability, so a version that has a `security` above the installed revision fixes something that the installed one still has.
/// A number and not a yes or no: a user who skipped a version does not lose the mark.
pub fn security_mark(version: &Opened, installed_revision: u64) -> bool {
    version
        .manifest
        .release
        .as_ref()
        .is_some_and(|r| r.security > installed_revision)
}

/// The BLAKE3 hash of the message that the signature of the package (or record) at `path` covers: what a history names a release by.
pub fn signed_hash_of(path: &Path) -> Result<[u8; 32]> {
    let mut f = File::open(path).map_err(|e| anyhow::anyhow!("open {}: {e}", path.display()))?;
    let (ft, _) = read_any_footer(&mut f)?;
    let manifest = read_at(&mut f, ft.man_off, ft.man_len)?;
    Ok(crate::release::signed_hash(
        ft.version, ft.flags, &ft.root, &manifest,
    ))
}

/// Is the footer in `b` (the last 80 bytes of a file) that of a record?
pub fn is_record_footer(b: &[u8]) -> bool {
    b.len() == FOOTER_LEN as usize && &b[0..8] == RECORD_MAGIC
}

/// The footer of a record, from the last 80 bytes of the file. Same fields as the footer of a package.
pub fn parse_record_footer(size: u64, b: &[u8]) -> Result<Footer> {
    ensure!(
        size > FOOTER_LEN && b.len() == FOOTER_LEN as usize,
        "truncated record: damaged file, reinstall the app"
    );
    ensure!(is_record_footer(b), "not a record");
    // The package parser reads the rest; give it the package magic so that it does its checks on version, flags and offsets.
    let mut p = b.to_vec();
    p[0..8].copy_from_slice(MAGIC);
    let ft = crate::parse_footer(size, &p)?;
    ensure!(
        ft.index_off == 0,
        "damaged record: the index must start the file"
    );
    Ok(ft)
}

/// Open a file that is a package or a record: the footer, and whether it is a record.
pub fn read_any_footer(f: &mut File) -> Result<(Footer, bool)> {
    let size = f.metadata()?.len();
    ensure!(
        size > FOOTER_LEN,
        "file too short to be a .panpak or a record: incomplete or corrupt file"
    );
    let b = read_at(f, size - FOOTER_LEN, FOOTER_LEN)?;
    if is_record_footer(&b) {
        Ok((parse_record_footer(size, &b)?, true))
    } else {
        Ok((crate::parse_footer(size, &b)?, false))
    }
}

/// The name of the record of `app_id` at `version` in `<store>/packages/`: `<id>@<version>@<root>.rec`, with the whole root (64 hex characters).
/// `@` is in neither an app id nor an escaped version, so the three parts can be told apart and two (id, version, root) never give one name; the
/// version keeps `A-Z a-z 0-9 . - _` and every other byte becomes `%XX`. A version so odd that the name would not fit in a file name is replaced by
/// the hash of the version. The root is not truncated: with 48 bits of it a package could be made to take another record's name.
pub fn record_name(app_id: &str, version: &str, root_hex: &str) -> String {
    let mut safe = String::new();
    for b in version.bytes() {
        if b.is_ascii_alphanumeric() || b".-_".contains(&b) {
            safe.push(b as char);
        } else {
            safe.push_str(&format!("%{b:02X}"));
        }
    }
    if app_id.len() + safe.len() + root_hex.len() + 6 > 250 {
        safe = format!("h{}", &blake3::hash(version.as_bytes()).to_hex()[..32]);
    }
    format!("{app_id}@{safe}@{root_hex}.rec")
}

/// Where the record `bytes` goes in `packages`: under `record_name`, or, when a record with other bytes has that name (the same version and files published with another
/// manifest), under a name of its own, `<id>@<version>@<root>@<first 16 hex of the hash of the record>.rec`. So a record is never replaced by another one: what an app runs,
/// and what its person accepted, changes only when a link moves. An error when another record, whole, has the name already: sixteen digits can be made to meet by who signs
/// many manifests. A damaged file under the name is not in the way: its bytes do not give the name.
pub fn place(
    packages: &Path,
    app_id: &str,
    version: &str,
    root_hex: &str,
    bytes: &[u8],
) -> Result<std::path::PathBuf> {
    let plain = packages.join(record_name(app_id, version, root_hex));
    let own_file = own_name(app_id, version, root_hex, bytes);
    let own = packages.join(&own_file);
    match std::fs::read(&own) {
        Ok(have) if have == bytes => return Ok(own),
        Ok(have) if own_name(app_id, version, root_hex, &have) == own_file => {
            return Err(coded(
                ErrorCode::E0010,
                format!("{}: another version of the app has the name of this record: nothing was changed; the author has to publish it again", own.display()),
            ))
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(anyhow::anyhow!("read {}: {e}", own.display()))
        }
        _ => {}
    }
    match std::fs::read(&plain) {
        Ok(have) if have == bytes => Ok(plain),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(plain),
        // Another record, or one that cannot be read now: it stays.
        _ => Ok(own),
    }
}

/// The name with the hash of the record. A name that would not fit in a file name with what a write adds to it has the start of the hash of the version in its place.
fn own_name(app_id: &str, version: &str, root_hex: &str, bytes: &[u8]) -> String {
    let plain = record_name(app_id, version, root_hex);
    let plain = if plain.len() > 215 {
        let hash = blake3::hash(version.as_bytes()).to_hex();
        format!("{app_id}@h{}@{root_hex}.rec", &hash[..12])
    } else {
        plain
    };
    format!(
        "{}@{}.rec",
        plain.trim_end_matches(".rec"),
        &blake3::hash(bytes).to_hex()[..16]
    )
}

/// A record is what its name says: the file name is the one `record_name` (or `place`) gives for the id, the version and the root of the record itself, and, when the
/// record is reached through `<store>/apps/<id>/<link>`, the id of that folder is the id of the manifest. A record that was put under another name, or
/// that another app's link names, is refused (PP-01): the pin and the permissions are those of the app that was started.
pub fn check_identity(given: &Path, man_id: &str, man_version: &str, root_hex: &str) -> Result<()> {
    let real = std::fs::canonicalize(given)?;
    let name = real
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let plain = record_name(man_id, man_version, root_hex);
    if name != plain && name != own_name(man_id, man_version, root_hex, &std::fs::read(&real)?) {
        return Err(coded(
            ErrorCode::E0010,
            format!("{}: the name of the record does not match what it holds (app {man_id}, version {man_version}): it was not written by `panpak install`; reinstall the app", real.display()),
        ));
    }
    let app_dir = given.parent();
    let in_apps = app_dir
        .and_then(|d| d.parent())
        .and_then(|a| a.file_name())
        .is_some_and(|n| n == "apps");
    if let (true, Some(id)) = (in_apps, app_dir.and_then(|d| d.file_name())) {
        if id != std::ffi::OsStr::new(man_id) {
            return Err(coded(
                ErrorCode::E1004,
                format!("{}: the link of {} names the record of another app ({man_id}); reinstall the app", given.display(), id.to_string_lossy()),
            ));
        }
    }
    Ok(())
}

/// A record runs only from the store: `path` must resolve to a file directly inside `<store>/packages/`.
pub fn ensure_in_store(path: &Path, store: &Path) -> Result<()> {
    let real = std::fs::canonicalize(path)?;
    let packages = std::fs::canonicalize(store.join("packages"))?;
    if real.parent() != Some(packages.as_path()) {
        return Err(coded(ErrorCode::E0010, format!("{}: a record of an installed version runs only from the folder packages of the store ({}); it is not a package", path.display(), store.display())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, path::PathBuf};

    #[test]
    fn a_record_never_takes_the_place_of_another_one() {
        let d = std::env::temp_dir().join(format!("panpak-place-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let root = "ab".repeat(32);
        let at = |b: &[u8]| place(&d, "org.a", "1", &root, b);
        let plain = at(b"one").unwrap();
        assert_eq!(plain, d.join(record_name("org.a", "1", &root)));
        fs::write(&plain, b"one").unwrap();
        assert_eq!(at(b"one").unwrap(), plain, "the same record again");
        let own = at(b"two").unwrap();
        assert_ne!(own, plain);
        fs::write(&own, b"two").unwrap();
        // The same record has its name also when the plain file is gone: installing it again changes nothing.
        fs::remove_file(&plain).unwrap();
        assert_eq!(at(b"two").unwrap(), own);
        // A damaged file under the name can be written again.
        fs::write(&own, b"tw").unwrap();
        fs::write(&plain, b"one").unwrap();
        assert_eq!(at(b"two").unwrap(), own);
        check_identity(&plain, "org.a", "1", &root).unwrap();
        assert!(
            check_identity(&own, "org.a", "1", &root).is_err(),
            "its bytes do not give its name"
        );
        fs::write(&own, b"two").unwrap();
        check_identity(&own, "org.a", "1", &root).unwrap();
        // The longest id and version: the name fits, with what a write under a work name adds.
        let id = format!("a.{}", ["b".repeat(63), "c".repeat(62)].join("."));
        assert_eq!(id.len(), crate::validate::MAX_APP_ID_LEN);
        for v in ["1".to_string(), "+".repeat(64)] {
            let long = own_name(&id, &v, &root, b"x");
            assert!(long.len() + 24 <= 255, "{} {v}", long.len());
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_name_of_a_record_says_whose_it_is_and_its_root() {
        let root = "ab".repeat(32);
        for n in [
            format!("org.a@1.0@{root}.rec"),
            format!("org.a@1.0@{root}@0123456789abcdef.rec"),
            format!("org.a@1.0@{root}.rec.tmp12"),
        ] {
            assert_eq!(name_parts(&n), Some(("org.a", root.as_str())), "{n}");
        }
        for n in [
            format!("org.a@1.0@{}.rec", &root[..63]),
            format!("org.a@1.0@{}.rec", root.to_uppercase()),
            format!("org.a@{root}.rec"),
            format!("a@b@1.0@{root}@x.rec"),
            format!("../x@1.0@{root}.rec"),
            format!("org.a-1.0-{root}.panpak"),
            "odd.rec".into(),
        ] {
            assert_eq!(name_parts(&n), None, "{n}");
        }
    }

    #[test]
    fn a_record_that_does_not_open_says_why_and_which_files_it_may_have() {
        let d = tmp("look");
        let (named, inside) = ("ab".repeat(32), "05".repeat(32));
        let rec = d.join(format!("org.a@1@{named}.rec"));
        assert!(matches!(look(&rec), Look::Missing));
        assert_eq!(possible_roots(&rec), Some(vec![named.clone()]));
        // A whole record of another root (its name is wrong), with a signature that does not verify.
        fs::write(&rec, record_bytes(b"i", b"m", b"s", [5; 32])).unwrap();
        assert!(matches!(look(&rec), Look::Damaged(_)));
        assert_eq!(possible_roots(&rec), Some(vec![named.clone(), inside]));
        // A later version of the format in the footer.
        let mut b = fs::read(&rec).unwrap();
        let at = b.len() - FOOTER_LEN as usize + 8;
        b[at] = 9;
        fs::write(&rec, &b).unwrap();
        assert!(matches!(look(&rec), Look::Newer(_)));
        // Too short to be anything.
        fs::write(&rec, b"x").unwrap();
        assert!(matches!(look(&rec), Look::Damaged(_)));
        assert_eq!(possible_roots(&rec), Some(vec![named]));
        // The system does not give the file (root reads it all the same).
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&rec, fs::Permissions::from_mode(0o000)).unwrap();
        if File::open(&rec).is_err() {
            assert!(matches!(look(&rec), Look::NotRead(_)));
        }
        assert_eq!(possible_roots(&d.join("odd.rec")), None);
        let _ = fs::remove_dir_all(&d);
    }

    /// A package-shaped file with a given index and manifest: the layout the readers check (index, manifest, signature, footer),
    /// preceded by a few bytes standing for the stub and the chunks.
    fn package(dir: &Path) -> (PathBuf, Footer) {
        let index = vec![7u8; 100];
        let manifest = b"[app]\nid=\"a.b\"\n".to_vec();
        let mut body = b"STUBANDCHUNKS".to_vec();
        let index_off = body.len() as u64;
        body.extend_from_slice(&index);
        let man_off = body.len() as u64;
        body.extend_from_slice(&manifest);
        body.extend_from_slice(&crate::encode_sig_block(&[9u8; 64]));
        let ft = Footer {
            version: 1,
            flags: 0,
            index_off,
            index_len: index.len() as u64,
            man_off,
            man_len: manifest.len() as u64,
            root: [5u8; 32],
        };
        body.extend_from_slice(&encode_footer(&ft));
        let p = dir.join("p.panpak");
        fs::File::create(&p).unwrap().write_all(&body).unwrap();
        (p, ft)
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-record-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_record_is_the_tail_of_the_package_with_its_own_magic() {
        let d = tmp("tail");
        let (p, ft) = package(&d);
        let mut f = File::open(&p).unwrap();
        let rec = make_record(&mut f, &ft).unwrap();
        let rp = d.join("a.b-1.rec");
        fs::write(&rp, &rec).unwrap();
        let mut r = File::open(&rp).unwrap();
        let (rft, is_rec) = read_any_footer(&mut r).unwrap();
        assert!(is_rec);
        assert_eq!(
            (
                rft.index_off,
                rft.index_len,
                rft.man_off,
                rft.man_len,
                rft.root
            ),
            (0, ft.index_len, ft.index_len, ft.man_len, ft.root)
        );
        // What the footer names is what the package held, byte for byte: the same layout check that `verify` runs passes.
        crate::check_layout(rec.len() as u64, &rft).unwrap();
        assert_eq!(
            read_at(&mut r, rft.index_off, rft.index_len).unwrap(),
            vec![7u8; 100]
        );
        assert_eq!(
            read_at(&mut r, rft.man_off, rft.man_len).unwrap(),
            b"[app]\nid=\"a.b\"\n"
        );
        // A package is read as a package.
        let mut f = File::open(&p).unwrap();
        assert!(!read_any_footer(&mut f).unwrap().1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn readers_of_packages_refuse_a_record_with_a_clear_code() {
        let d = tmp("refuse");
        let (p, ft) = package(&d);
        let rec = make_record(&mut File::open(&p).unwrap(), &ft).unwrap();
        let rp = d.join("r.rec");
        fs::write(&rp, &rec).unwrap();
        let err = crate::read_footer(&mut File::open(&rp).unwrap()).unwrap_err();
        assert_eq!(
            crate::code_of(&err, ErrorCode::E0000),
            ErrorCode::E0010,
            "{err:#}"
        );
        assert!(format!("{err:#}").contains("install the .panpak package"));
        // Not a record by accident: a package footer with the record magic changed in one byte is an ordinary bad magic.
        let mut bad = fs::read(&p).unwrap();
        let n = bad.len();
        bad[n - 80 + 3] ^= 1;
        fs::write(d.join("bad"), &bad).unwrap();
        let err = crate::read_footer(&mut File::open(d.join("bad")).unwrap()).unwrap_err();
        assert_ne!(crate::code_of(&err, ErrorCode::E0000), ErrorCode::E0010);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_record_runs_only_from_the_packages_folder_of_the_store() {
        let d = tmp("store");
        let store = d.join("store");
        fs::create_dir_all(store.join("packages")).unwrap();
        fs::create_dir_all(d.join("elsewhere")).unwrap();
        fs::write(store.join("packages/a.b-1.rec"), b"x").unwrap();
        fs::write(d.join("elsewhere/a.b-1.rec"), b"x").unwrap();
        ensure_in_store(&store.join("packages/a.b-1.rec"), &store).unwrap();
        // Through the `current` link, as the launcher does.
        fs::create_dir_all(store.join("apps/a.b")).unwrap();
        std::os::unix::fs::symlink(
            store.join("packages/a.b-1.rec"),
            store.join("apps/a.b/current"),
        )
        .unwrap();
        ensure_in_store(&store.join("apps/a.b/current"), &store).unwrap();
        // A copy somewhere else, and a link in the store to a file outside it, are refused.
        let e = ensure_in_store(&d.join("elsewhere/a.b-1.rec"), &store).unwrap_err();
        assert_eq!(crate::code_of(&e, ErrorCode::E0000), ErrorCode::E0010);
        std::os::unix::fs::symlink(d.join("elsewhere/a.b-1.rec"), store.join("apps/a.b/out"))
            .unwrap();
        assert!(ensure_in_store(&store.join("apps/a.b/out"), &store).is_err());
        assert_eq!(
            record_name("a.b", "1.2+x y", "0123456789abcdef"),
            "a.b@1.2%2Bx%20y@0123456789abcdef.rec"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn no_two_records_get_the_same_name() {
        let root = "ab".repeat(32);
        // The id and the version may both hold `-`: these two used to be the same file name, so one install replaced the record of the other app.
        assert_ne!(
            record_name("org.a-1", "2", &root),
            record_name("org.a", "1-2", &root)
        );
        // Versions that differ only in a character that is not safe in a file name.
        assert_ne!(
            record_name("org.a", "1+x", &root),
            record_name("org.a", "1~x", &root)
        );
        // Two roots never share a name: the whole root is in it, not its first 12 characters.
        assert_ne!(
            record_name("org.a", "1", &root),
            record_name("org.a", "1", &format!("{}{}", &root[..12], "cd".repeat(26)))
        );
        assert!(record_name("org.a", "1", &root).contains(&root));
        // The longest id and a version of unsafe characters still make a name that a file system takes.
        let id = format!("org.{}", "a".repeat(120));
        let long = record_name(&id, &"+".repeat(64), &root);
        assert!(long.len() <= 255, "{}", long.len());
        assert_ne!(long, record_name(&id, &"~".repeat(64), &root));
    }
}
