// SPDX-License-Identifier: MIT OR Apache-2.0
//! Who may sign an app (PANPAK-FORMAT.md §3.2): the `[trust]` table of the manifest, the succession chain that moves an installed app from one root
//! key to another, the state kept for an installed app (`apps/<id>/trust`), and the phrase of words that holds the recovery key.
//!
//! Three keys are in play. The **root** (the mother key) signs the packages. The **recovery** key is made with it and is never in a package: the package
//! carries only its commitment, `blake3:<hash of the public key>`, from the first release on. A thief of the root cannot change the commitment (a succession
//! signed by the root keeps it); the person who holds the recovery key reveals it in a succession that names a new root and a new commitment, and that
//! succession wins over any one signed by the root.

use crate::{coded, ErrorCode};
use anyhow::{ensure, Context, Result};
use ed25519_dalek::VerifyingKey;
use std::path::Path;

/// The label of the message that a succession signature covers (the same key signs packages and successions: the labels keep them apart).
pub const LABEL_SUCCESSION: &[u8] = b"panpak/succession/v2\0";
/// The longest chain of successions that a package may carry.
pub const MAX_CHAIN: usize = 8;

/// The `[trust]` table. Written by `panpak pack` (the author gives only `domain`) and signed with the rest of the manifest.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    /// The keys that may sign the package. A list so that more than one can come later; for now exactly one.
    #[serde(default)]
    pub root: Vec<String>,
    /// How many of `root` must sign. Only 1 is understood; a larger number is reserved (a reader refuses it with "update panpak").
    #[serde(default)]
    pub threshold: u32,
    /// `blake3:<64 hex>`: the hash of the public key of the recovery key.
    #[serde(default)]
    pub recovery: String,
    /// The domain of the author, checked against the app id (`example.org` for `org.example.app`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// The successions that lead from an older root to `root[0]`, oldest first (at most `MAX_CHAIN`). Only a package signed by a new root carries it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chain: Vec<Step>,
}

/// One succession: `to` becomes the root, and the recovery commitment is `recovery` afterwards.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// `root` (signed by the root that was) or `recovery` (signed by the recovery key, which is revealed in `from`).
    pub by: String,
    /// The public key that signed: the old root, or the recovery public key.
    pub from: String,
    /// The new root.
    pub to: String,
    /// The recovery commitment after this step: the same as before for a step of the root, a new one for a step of the recovery key.
    pub recovery: String,
    /// 128 hex characters: the signature of `from` over `succession_message`.
    pub sig: String,
}

/// The keys of `[trust]` and of a step, for the schema check and for the list of critical paths.
pub const TRUST_KEYS: &[&str] = &["root", "threshold", "recovery", "domain", "chain"];
pub const STEP_KEYS: &[&str] = &["by", "from", "to", "recovery", "sig"];

/// `blake3:<hash of the public key>`.
pub fn commitment_of(vk: &VerifyingKey) -> String {
    format!(
        "blake3:{}",
        crate::hex(blake3::hash(vk.as_bytes()).as_bytes())
    )
}

/// The 32 bytes of a commitment text, which must be `blake3:` and 64 lowercase hex characters.
pub fn parse_commitment(s: &str) -> Result<[u8; 32]> {
    if crate::of_a_newer_type(s, "blake3") {
        return Err(crate::newer_than_this(
            "a recovery commitment is of a type that this panpak does not know".into(),
        ));
    }
    let h = s
        .strip_prefix("blake3:")
        .context("a recovery commitment starts with `blake3:`")?;
    ensure!(
        h.len() == 64
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "a recovery commitment is `blake3:` and 64 lowercase hex characters"
    );
    let mut out = [0u8; 32];
    for (i, d) in out.iter_mut().enumerate() {
        *d = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)?;
    }
    Ok(out)
}

/// The bytes a succession signature covers: the label, the app id (length first), who signs (0 the root, 1 the recovery key), the key that signs, the new
/// root and the recovery commitment afterwards. A signature belongs to one app and one step.
pub fn succession_message(
    app_id: &str,
    by_recovery: bool,
    from: &VerifyingKey,
    to: &VerifyingKey,
    new_recovery: &[u8; 32],
) -> Vec<u8> {
    let mut m = Vec::with_capacity(LABEL_SUCCESSION.len() + 3 + app_id.len() + 97);
    m.extend_from_slice(LABEL_SUCCESSION);
    m.extend_from_slice(&(app_id.len() as u16).to_le_bytes());
    m.extend_from_slice(app_id.as_bytes());
    m.push(by_recovery as u8);
    m.extend_from_slice(from.as_bytes());
    m.extend_from_slice(to.as_bytes());
    m.extend_from_slice(new_recovery);
    m
}

/// The rule between a domain and an app id: the domain, read backwards, is the beginning of the id, and has at least two labels
/// (`example.org` and `org.example.app`).
pub fn domain_fits_id(domain: &str, app_id: &str) -> bool {
    let labels: Vec<&str> = domain.split('.').collect();
    let ok_label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    if domain.len() > 253 || labels.len() < 2 || !labels.iter().all(|l| ok_label(l)) {
        return false;
    }
    let id: Vec<&str> = app_id.split('.').collect();
    id.len() >= labels.len()
        && labels
            .iter()
            .rev()
            .zip(id.iter())
            .all(|(d, i)| d.eq_ignore_ascii_case(i))
}

fn bad(what: &str) -> anyhow::Error {
    coded(
        ErrorCode::E0003,
        format!("[trust] {what} (corrupt or tampered file: redownload it from a trusted source)"),
    )
}

/// Is this error the one of a newer panpak (`PANPAK-E0002`), and not of a damaged text?
pub(crate) fn is_newer(e: &anyhow::Error) -> bool {
    crate::code_of(e, ErrorCode::E2000) == ErrorCode::E0002
}

/// A key or a commitment that does not read: of a newer panpak, or `bad`.
fn newer_or_bad(e: anyhow::Error, what: &str) -> anyhow::Error {
    if is_newer(&e) {
        e
    } else {
        bad(what)
    }
}

/// The message for a package that has no `[trust]` table: it was made before the table existed.
pub fn require(man: &crate::Manifest) -> Result<&Trust> {
    man.trust.as_ref().ok_or_else(|| coded(ErrorCode::E0011, "this package has no [trust] table: it was made with a test version of panpak; make it again with the current panpak"))
}

/// The `[trust]` table of a manifest whose signature is verified: a reader that does not know what it asks refuses with "update panpak", and the forms are checked.
pub fn check(man: &crate::Manifest) -> Result<()> {
    let t = require(man)?;
    let newer = |what: &str| {
        coded(
            ErrorCode::E0002,
            format!("{what}: update panpak to the latest version"),
        )
    };
    if t.root.is_empty() {
        return Err(bad("has no root key"));
    }
    if t.root.len() != 1 {
        return Err(newer(
            "this package names more than one root key, which this panpak does not understand",
        ));
    }
    if t.threshold != 1 {
        return Err(newer(&format!("this package asks for {} signatures of the root, which this panpak does not understand", t.threshold)));
    }
    crate::parse_pubkey(&t.root[0])
        .map_err(|e| newer_or_bad(e, "root is not a key of the form ed25519:<64 hex>"))?;
    parse_commitment(&t.recovery).map_err(|e| {
        newer_or_bad(
            e,
            "recovery is not a commitment of the form blake3:<64 hex>",
        )
    })?;
    if let Some(d) = &t.domain {
        crate::ensure_code!(domain_fits_id(d, &man.app.id), ErrorCode::E0003, "[trust] domain {d:?} does not fit the app id {}: the domain, read backwards, must be the beginning of the id (example.org for org.example.app)", man.app.id);
    }
    if t.chain.len() > MAX_CHAIN {
        return Err(bad("chain is longer than 8 steps"));
    }
    for s in &t.chain {
        if s.by != "root" && s.by != "recovery" {
            return Err(newer(&format!(
                "a succession of this package is signed by {:?}, which this panpak does not know",
                s.by
            )));
        }
        crate::parse_pubkey(&s.from)
            .map_err(|e| newer_or_bad(e, "a succession has a bad `from` key"))?;
        crate::parse_pubkey(&s.to)
            .map_err(|e| newer_or_bad(e, "a succession has a bad `to` key"))?;
        parse_commitment(&s.recovery)
            .map_err(|e| newer_or_bad(e, "a succession has a bad recovery commitment"))?;
        if s.sig.len() != 128
            || !s
                .sig
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(bad(
                "a succession signature is not 128 lowercase hex characters",
            ));
        }
    }
    Ok(())
}

/// What an installed app pins: its root and its recovery commitment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub root: String,
    pub recovery: String,
}

/// The signature of a step, from its 128 hex characters. `check` refuses any other form before `follow` runs, but `follow` does not rely on it: a
/// shorter text or one with a character of more than one byte is an error here, not a slice out of bounds.
fn sig_of(hex: &str) -> Result<ed25519_dalek::Signature> {
    if hex.len() != 128 || !hex.is_ascii() {
        return Err(coded(
            ErrorCode::E1005,
            "succession signature is not 128 hex characters",
        ));
    }
    let mut raw = [0u8; 64];
    for (i, d) in raw.iter_mut().enumerate() {
        *d = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
            .map_err(|_| coded(ErrorCode::E1005, "succession signature is not hex"))?;
    }
    Ok(ed25519_dalek::Signature::from_bytes(&raw))
}

/// The commitment that the packages of the key `old` have, by the steps kept beside it: of the last one, when it leads to that key and its signature holds.
pub fn commitment_beside(path: &Path, app_id: &str, old: &str) -> Option<String> {
    let last = read_chain(path, app_id).pop()?;
    (last.to == old && verify_step(app_id, &last).is_ok()).then_some(last.recovery)
}

/// The signature of a step, by the key it starts from.
fn verify_step(app_id: &str, s: &Step) -> Result<()> {
    let (from, to) = (crate::parse_pubkey(&s.from)?, crate::parse_pubkey(&s.to)?);
    let recovery = parse_commitment(&s.recovery)?;
    from.verify_strict(
        &succession_message(app_id, s.by == "recovery", &from, &to, &recovery),
        &sig_of(&s.sig)?,
    )
    .map_err(|_| coded(ErrorCode::E1005, "invalid succession: bad signature"))
}

/// The keys of a new manifest against what the app pins. The same root and commitment need nothing. Otherwise the chain must lead from the pin to them: the steps
/// before the first one that the pin can start are history and are ignored; a step of the root must start from the root that was, and keeps the commitment; a step
/// of the recovery key reveals a key whose hash is the commitment that was, and sets the next one. Returns the steps that were followed (`0` when nothing changed).
pub fn follow(app_id: &str, pin: &Pin, new: &Trust) -> Result<usize> {
    Ok(follow_steps(app_id, pin, new)?.0)
}

/// `follow`, and whether one of the steps that were followed is of the recovery key: the key before it may have been in the hands of a thief, so what was signed
/// with it (a floor above every version, for one) does not bind the versions after it.
pub fn follow_steps(app_id: &str, pin: &Pin, new: &Trust) -> Result<(usize, bool)> {
    let new_root = new.root.first().context("[trust] has no root")?;
    if *new_root == pin.root && new.recovery == pin.recovery {
        return Ok((0, false));
    }
    let err = |m: &str| coded(ErrorCode::E1005, m.to_string());
    if new.chain.is_empty() {
        return Err(err("the key of the package is not the pinned one and the package carries no succession: refused (the author must make a succession with `panpak pack --rotate-from-file`, or with the recovery key)"));
    }
    let (mut root, mut recovery) = (pin.root.clone(), pin.recovery.clone());
    let mut followed = 0;
    let mut recovered = false;
    for s in &new.chain {
        let from = crate::parse_pubkey(&s.from)?;
        // The form of every step, also of the ones that are skipped as history.
        crate::parse_pubkey(&s.to)?;
        parse_commitment(&s.recovery)?;
        let by_recovery = s.by == "recovery";
        let starts_here = if by_recovery {
            commitment_of(&from) == recovery
        } else {
            s.from == root
        };
        if followed == 0 && !starts_here {
            continue; // history before the pin
        }
        if !starts_here {
            return Err(err("the succession is broken: a step does not start from the key that the one before it made"));
        }
        if by_recovery {
            // The recovery key is revealed; its hash is the commitment that was pinned.
            ensure!(
                commitment_of(&from) == recovery,
                "the recovery key of the succession is not the one that the app committed to"
            );
        } else if s.recovery != recovery {
            return Err(err(
                "a succession signed by the root cannot change the recovery commitment: refused",
            ));
        }
        verify_step(app_id, s)?;
        root = s.to.clone();
        recovery = s.recovery.clone();
        recovered |= by_recovery;
        followed += 1;
    }
    if followed == 0 {
        return Err(err(
            "the succession of the package does not start from the key that this app pins: refused",
        ));
    }
    if root != *new_root || recovery != new.recovery {
        return Err(err("the succession does not end at the key and the recovery commitment that the package names: refused"));
    }
    Ok((followed, recovered))
}

/// Whether an app that still has one of the keys before the one of `earlier` (each step of its chain starts from one) cannot follow `new`. When `new` holds as many steps
/// as a package can, the oldest were left out on purpose, and only the newest key is looked at.
pub fn leaves_behind(app_id: &str, earlier: &Trust, new: &Trust) -> bool {
    let skip = if new.chain.len() < MAX_CHAIN {
        0
    } else {
        earlier.chain.len().saturating_sub(1)
    };
    earlier.chain.iter().skip(skip).any(|s| {
        let (root, recovery) = if s.by == "recovery" {
            // The step does not say which root was before it: no other step can start from this pin.
            let from = crate::parse_pubkey(&s.from).map(|k| commitment_of(&k));
            (String::new(), from.unwrap_or_default())
        } else {
            (s.from.clone(), s.recovery.clone())
        };
        follow(app_id, &Pin { root, recovery }, new).is_err()
    })
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// The state of an installed app: `apps/<id>/trust`

/// The file, in the folder of the app.
pub const FILE: &str = "trust";

/// The format of the file, on its line `format=`; a file without the line is of format 1. It grows only when a reader of the format before would be wrong about
/// the file: a line that may be ignored needs no new number, since unknown lines are kept.
pub const FORMAT: u64 = 2;

/// What the lines `format=` say: the highest number decides. A last line without its end was cut, and the number may have been longer: it counts only when it is
/// already higher than `known`, the one of this panpak. The files beside the data (`owners`) have the same line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FormatLine {
    Known,
    Newer,
    Damaged,
}

pub(crate) fn format_of(bytes: &[u8], known: u64) -> FormatLine {
    let mut found = FormatLine::Known;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        let whole = line.ends_with(b"\n");
        let line = String::from_utf8_lossy(line);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if k.trim() != "format" {
            continue;
        }
        let v = v.trim();
        let digits = !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
        match v.parse::<u64>() {
            Ok(n) if digits && (1..=known).contains(&n) => {}
            Ok(0) if whole => found = FormatLine::Damaged,
            // A number too large for this reader is a higher one.
            Ok(n) if digits && n > known => return FormatLine::Newer,
            Err(_) if digits => return FormatLine::Newer,
            _ if !whole => {}
            _ => found = FormatLine::Damaged,
        }
    }
    found
}

/// What the client keeps for an installed app, as `key=value` lines. One writer replaces the whole file (`durable::write_file`), so a stop leaves the old
/// one or the new one. `root` may be on two lines for a moment while a key is replaced (the start accepts either). Unknown lines are kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The pinned root key(s).
    pub roots: Vec<String>,
    /// The pinned recovery commitment.
    pub recovery: Option<String>,
    /// Where the updates come from: `author` (the `[update].url` of the author's package). Another value is reserved for a catalog or a distribution.
    pub source: String,
    /// The highest floor seen (it folds the file `floor` of an earlier layout).
    pub floor: u64,
    /// The highest revision seen.
    pub seen_revision: u64,
    /// Set when a change of channel took a release of the same revision with other bytes (an error of the author), for `doctor`.
    pub switch_note: Option<String>,
    /// Set when the app was installed with `--force-host` although the system lacked what `[host]` needs: `doctor` keeps saying it, updates keep the choice, and the
    /// start does not refuse the display or the Landlock ABI that the package named.
    pub forced_host: bool,
    /// The version whose revision is the floor, when it is known: the text that a person reads.
    pub floor_version: Option<String>,
    /// The floor that the person set aside with `panpak allow-unsafe-versions`: a floor up to this one does not hold (`release::seen_floor`).
    pub waived_floor: u64,
    /// The private folders of the app (`owners`): its name says that the file of their owner was written.
    pub space: Option<String>,
    /// Reserved: a version the person holds back.
    pub hold: Option<String>,
    /// The domain that confirmed the pinned key at the first install (`https://<domain>/…`); none after a change of the key.
    pub confirmed: Option<String>,
    /// When the author changed the key (seconds since 1970); 0 when it never happened here.
    pub key_changed: u64,
    /// The last time that the updates began to come from another place: when, the host of before and the new one.
    pub host_changed: Option<(u64, String, String)>,
    /// When the app was installed here first (seconds since 1970); 0 when an earlier panpak did it.
    pub installed: u64,
    extra: Vec<String>,
}

pub const SOURCE_AUTHOR: &str = "author";

impl State {
    pub fn parse(text: &str) -> State {
        let mut s = State {
            source: SOURCE_AUTHOR.to_string(),
            ..State::default()
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                s.extra.push(line.to_string());
                continue;
            };
            let v = v.trim();
            match k.trim() {
                // Looked at before the lines are read (`format_of`), and always written.
                "format" => {}
                "root" if !v.is_empty() => s.roots.push(v.to_string()),
                "recovery" if !v.is_empty() => s.recovery = Some(v.to_string()),
                "source" if !v.is_empty() => s.source = v.to_string(),
                "floor" => s.floor = v.parse().unwrap_or(0),
                "seen_revision" => s.seen_revision = v.parse().unwrap_or(0),
                "forced_host" => s.forced_host = v == "1",
                "floor_version" if !v.is_empty() => s.floor_version = Some(v.to_string()),
                "waived_floor" => s.waived_floor = v.parse().unwrap_or(0),
                "space" if !v.is_empty() => s.space = Some(v.to_string()),
                "switch_note" if !v.is_empty() => s.switch_note = Some(v.to_string()),
                "hold" if !v.is_empty() => s.hold = Some(v.to_string()),
                "confirmed" if !v.is_empty() => s.confirmed = Some(v.to_string()),
                "key_changed" => s.key_changed = v.parse().unwrap_or(0),
                "installed" => s.installed = v.parse().unwrap_or(0),
                "host_changed" => {
                    let mut parts = v.split(' ');
                    if let (Some(Ok(when)), Some(old), Some(new), None) = (
                        parts.next().map(str::parse),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                    ) {
                        s.host_changed = Some((when, old.to_string(), new.to_string()));
                    }
                }
                "root" | "recovery" | "source" | "switch_note" | "hold" | "confirmed"
                | "floor_version" | "space" => {}
                _ => s.extra.push(line.to_string()),
            }
        }
        s
    }

    pub fn render(&self) -> String {
        // A space that is not the first one of the id is what format 2 says: a reader of format 1 would open the data of the first owner, so it must stop.
        let format = 1 + u64::from(self.space.as_deref().is_some_and(|s| s.contains('@')));
        let mut out = format!("# Kept by panpak for this app. Do not edit.\nformat={format}\n");
        for r in &self.roots {
            out.push_str(&format!("root={r}\n"));
        }
        if let Some(r) = &self.recovery {
            out.push_str(&format!("recovery={r}\n"));
        }
        out.push_str(&format!("source={}\n", self.source));
        out.push_str(&format!(
            "floor={}\nseen_revision={}\n",
            self.floor, self.seen_revision
        ));
        if self.forced_host {
            out.push_str("forced_host=1\n");
        }
        if self.waived_floor > 0 {
            out.push_str(&format!("waived_floor={}\n", self.waived_floor));
        }
        for (k, v) in [
            ("floor_version", &self.floor_version),
            ("space", &self.space),
            ("switch_note", &self.switch_note),
            ("hold", &self.hold),
            ("confirmed", &self.confirmed),
        ] {
            if let Some(v) = v {
                out.push_str(&format!("{k}={v}\n"));
            }
        }
        if self.key_changed > 0 {
            out.push_str(&format!("key_changed={}\n", self.key_changed));
        }
        if self.installed > 0 {
            out.push_str(&format!("installed={}\n", self.installed));
        }
        if let Some((when, old, new)) = &self.host_changed {
            out.push_str(&format!("host_changed={when} {old} {new}\n"));
        }
        for e in &self.extra {
            out.push_str(e);
            out.push('\n');
        }
        out
    }

    /// The floor that holds: 0 when the person set this one, or a higher one, aside.
    pub fn floor_in_force(&self) -> u64 {
        crate::owners::effective(self.floor, self.waived_floor)
    }

    /// The pin: the first root and the commitment, when both are there.
    pub fn pin(&self) -> Option<Pin> {
        Some(Pin {
            root: self.roots.first()?.clone(),
            recovery: self.recovery.clone()?,
        })
    }
}

/// The state of an app, for what is only shown or can do without it: what the lines of the file say, also when the file is not whole. None for a file that cannot
/// be read, and for one of a newer format, whose lines may mean something else. The start and every command that changes the app use `read_known`.
pub fn read(appdir: &Path) -> Option<State> {
    let bytes = std::fs::read(appdir.join(FILE)).ok()?;
    if format_of(&bytes, FORMAT) == FormatLine::Newer {
        return None;
    }
    String::from_utf8(bytes).ok().map(|t| State::parse(&t))
}

/// The state of an app for a command that may change it: `None` only when there is no file. A file that the system does not give, or that is not whole (no text, no end of line at
/// the end, not one line `floor` and one `seen_revision` with a number, more than one `waived_floor` or one that is not a number, a root that is not a key, a recovery commitment that is not one), is an error: never an app without a pin, or one whose floor is 0.
/// A file of a newer format, or with a key of a type that this panpak does not know, is `PANPAK-E0002`: it is looked at first, so that no removal is asked for it.
pub fn read_known(appdir: &Path) -> Result<Option<State>> {
    let path = appdir.join(FILE);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(not_given(&path, &e)),
    };
    match format_of(&bytes, FORMAT) {
        FormatLine::Known => {}
        FormatLine::Newer => return Err(by_a_newer_panpak(appdir)),
        FormatLine::Damaged => return Err(damaged(appdir)),
    }
    // The lines are told apart as `State::parse` does: a second one would win there over the one that was looked at here.
    let number = |text: &str, key: &str| {
        let mut values = text
            .lines()
            .filter_map(|l| l.trim().split_once('='))
            .filter(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().parse::<u64>());
        matches!((values.next(), values.next()), (Some(Ok(_)), None))
    };
    match String::from_utf8(bytes) {
        // `waived_floor` may be missing: then nothing was set aside.
        Ok(t)
            if t.ends_with('\n')
                && number(&t, "floor")
                && number(&t, "seen_revision")
                && (number(&t, "waived_floor")
                    || !t
                        .lines()
                        .filter_map(|l| l.split_once('='))
                        .any(|(k, _)| k.trim() == "waived_floor")) =>
        {
            let state = State::parse(&t);
            let keys = state.roots.iter().map(|r| crate::parse_pubkey(r).err());
            let recovery = state.recovery.iter().map(|c| parse_commitment(c).err());
            let wrong: Vec<anyhow::Error> = keys.chain(recovery).flatten().collect();
            // Format 2 is written only for data that are not the first ones of the id, and always then: a file that says one and not the other lost a line, and which data are of the
            // app is not known.
            let other = state.space.as_deref().is_some_and(|s| s.contains('@'));
            if other != (format_of(t.as_bytes(), 1) == FormatLine::Newer) {
                Err(damaged(appdir))
            } else if wrong.is_empty() {
                Ok(Some(state))
            } else if wrong.iter().all(is_newer) {
                Err(by_a_newer_panpak(appdir))
            } else {
                Err(damaged(appdir))
            }
        }
        _ => Err(damaged(appdir)),
    }
}

fn not_given(path: &Path, e: &std::io::Error) -> anyhow::Error {
    anyhow::anyhow!(
        "the record of the author's key of the app could not be read now; nothing was changed ({}: {e})",
        path.display()
    )
}

fn by_a_newer_panpak(appdir: &Path) -> anyhow::Error {
    let id = appdir.file_name().unwrap_or_default().to_string_lossy();
    crate::coded(
        crate::ErrorCode::E0002,
        format!("the record of the author's key of {id} was written by a newer Panpak: update Panpak; nothing was changed ({})", appdir.join(FILE).display()),
    )
}

/// What the removal of an app with a damaged record of its key means for the person: said wherever the removal is.
pub const REMOVE_AND_TRUST_AGAIN: &str =
    "then install it again only from a source that you trust: its data stays on this computer, and Panpak asks before it gives it to an app that it cannot confirm";

pub(crate) fn damaged(appdir: &Path) -> anyhow::Error {
    let id = appdir.file_name().unwrap_or_default().to_string_lossy();
    crate::coded(
        crate::ErrorCode::E1004,
        format!("the record of the author's key of {id} is damaged, so Panpak cannot tell whether a package is from the same author; nothing was changed. To go on, remove the app with `panpak remove {id}`, {REMOVE_AND_TRUST_AGAIN} ({})", appdir.join(FILE).display()),
    )
}

/// The pin of an app that may be installed: `None` for a first install. An installed app (`current` is there) without a whole pin is an error, not a first install.
pub fn read_pinned(appdir: &Path) -> Result<Option<State>> {
    let state = read_known(appdir)?;
    let pinned = state.as_ref().is_some_and(|s| s.pin().is_some());
    let installed = std::fs::symlink_metadata(appdir.join("current"));
    match installed {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(state.filter(|_| pinned)),
        _ if pinned => Ok(state),
        Err(e) => Err(not_given(&appdir.join("current"), &e)),
        _ => Err(damaged(appdir)),
    }
}

/// The state of an installed app for its start: a whole file with a whole pin, or the reason why the app does not start. Only a file that is missing or damaged asks for a
/// removal; one of a newer panpak may hold a rule of safety that this one cannot read, so it stops the start too.
pub fn read_to_start(appdir: &Path) -> Result<State> {
    match read_known(appdir)? {
        Some(s) if s.pin().is_some() => Ok(s),
        Some(_) => Err(damaged(appdir)),
        None => Err(crate::coded(
            crate::ErrorCode::E1004,
            format!("no record of the author's key: install the app with `panpak install`; if `panpak list` shows it, remove it first with `panpak remove`, {REMOVE_AND_TRUST_AGAIN}"),
        )),
    }
}

/// Whether the key of the installed version, whose signed `[trust]` is `installed`, is one that the file pins: with another key the app does not start. The recovery
/// commitment is not compared: after a rollback to a version from before the author changed it, the file rightly holds the later one.
pub fn pins(state: &State, installed: &Trust) -> bool {
    let key = installed.root.first().map(|k| k.trim());
    state.roots.iter().any(|r| Some(r.trim()) == key)
}

/// Whether the package of `man` is signed by the key pinned in `appdir` (either of the two while a key is replaced): the rule of every start. An app with no
/// record pins nothing.
pub fn is_pinned_key(appdir: &Path, man: &crate::Manifest) -> bool {
    let key = man.trust.as_ref().and_then(|t| t.root.first());
    match (read(appdir), key) {
        (Some(s), Some(k)) => s.roots.iter().any(|r| r.trim() == k.trim()),
        _ => false,
    }
}

pub fn write(appdir: &Path, state: &State) -> Result<()> {
    crate::durable::write_file(&appdir.join(FILE), state.render().as_bytes(), 0o644)
}

/// Read the state (an empty one when there is none), let `f` change it, write it back.
pub fn modify(appdir: &Path, f: impl FnOnce(&mut State)) -> Result<()> {
    let mut s = read_known(appdir)?.unwrap_or_else(|| State {
        source: SOURCE_AUTHOR.to_string(),
        ..State::default()
    });
    f(&mut s);
    write(appdir, &s)
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// The phrase of the recovery key

/// The English word list of BIP-39 (2048 words, the first four letters of each are unique), the public list that hardware wallets and password managers
/// also use: a phrase can be checked by other tools, and a word can be looked up in any copy of the list. MIT licensed (see NOTICE).
const WORDS: &str = include_str!("bip39-english.txt");

fn word(i: usize) -> &'static str {
    WORDS.lines().nth(i).expect("the list has 2048 words")
}

/// The check byte of BIP-39 for 256 bits: the first byte of the SHA-256 of the key.
fn check_byte(secret: &[u8; 32]) -> u8 {
    use sha2::Digest;
    sha2::Sha256::digest(secret)[0]
}

/// 24 words: the 256 bits of the key and 8 bits of check (BIP-39), 11 bits a word.
pub fn phrase_of(secret: &[u8; 32]) -> Vec<String> {
    let mut bits: Vec<bool> = Vec::with_capacity(264);
    for b in secret.iter().chain(std::iter::once(&check_byte(secret))) {
        for i in (0..8).rev() {
            bits.push(b >> i & 1 == 1);
        }
    }
    bits.chunks(11)
        .map(|c| word(c.iter().fold(0usize, |a, &b| a << 1 | b as usize)).to_string())
        .collect()
}

/// Whether a word is one of the list that the phrases are made of.
pub fn is_phrase_word(w: &str) -> bool {
    WORDS.lines().any(|x| x == w)
}

/// The key of a phrase; the check catches a word that was written wrong. An error names a word by its number, never by itself: it may be right but for a letter, and what a
/// command prints ends in logs.
pub fn secret_of(phrase: &str) -> Result<[u8; 32]> {
    let words: Vec<String> = phrase
        .split_whitespace()
        .map(|w| w.to_ascii_lowercase())
        .collect();
    ensure!(
        words.len() == 24,
        "a recovery phrase has 24 words, this one has {}",
        words.len()
    );
    let index: std::collections::HashMap<&str, usize> =
        WORDS.lines().enumerate().map(|(i, w)| (w, i)).collect();
    let mut bits: Vec<bool> = Vec::with_capacity(264);
    for (n, w) in words.iter().enumerate() {
        let i = *index
            .get(w.as_str())
            .with_context(|| format!("word {} is not in the list of the recovery words", n + 1))?;
        for k in (0..11).rev() {
            bits.push(i >> k & 1 == 1);
        }
    }
    let bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b as u8))
        .collect();
    let mut secret = [0u8; 32];
    secret.copy_from_slice(&bytes[..32]);
    ensure!(
        bytes[32] == check_byte(&secret),
        "the recovery phrase does not check: a word is wrong or out of place"
    );
    Ok(secret)
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// The chain beside the key

/// The successions an author carries, kept in a file beside the signing key (`<key>.chain`): `pack`, `build` and `convert` put them in every package, so that a client that
/// stayed on an old key still reaches the current one. A succession is signed for one app, so the file keeps them by app id. Missing or unreadable means no chain.
#[derive(serde::Serialize, serde::Deserialize)]
struct ChainEntry {
    app: String,
    by: String,
    from: String,
    to: String,
    recovery: String,
    sig: String,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct ChainFile {
    #[serde(default)]
    chain: Vec<ChainEntry>,
}

fn read_chain_file(path: &Path) -> ChainFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| toml::from_str::<ChainFile>(&t).ok())
        .unwrap_or_default()
}

/// The steps kept for `app`, oldest first.
pub fn read_chain(path: &Path, app: &str) -> Vec<Step> {
    read_chain_file(path)
        .chain
        .into_iter()
        .filter(|e| e.app == app)
        .map(|e| Step {
            by: e.by,
            from: e.from,
            to: e.to,
            recovery: e.recovery,
            sig: e.sig,
        })
        .collect()
}

/// Keep `chain` for `app`; the steps of the other apps in the file stay as they are.
pub fn write_chain(path: &Path, app: &str, chain: &[Step]) -> Result<()> {
    let mut file = read_chain_file(path);
    file.chain.retain(|e| e.app != app);
    file.chain.extend(chain.iter().map(|s| ChainEntry {
        app: app.to_string(),
        by: s.by.clone(),
        from: s.from.clone(),
        to: s.to.clone(),
        recovery: s.recovery.clone(),
        sig: s.sig.clone(),
    }));
    let text = format!("# The successions of this signing key, by app; panpak puts them in every package. A public file.\n{}", toml::to_string(&file)?);
    crate::durable::write_file(path, text.as_bytes(), 0o644)
}

/// The steps of `kept` that lead to `step`, and `step`: what the next package carries, so that an app that pins a key from before follows it. They are looked at from
/// the last one back, and the first that does not lead to the one after it, or whose signature is not good, ends them: `kept` may come from a package of a thief.
/// A step that is made again takes the place of the one before. A step of the recovery key starts from every pin with its commitment, so the steps of the root before
/// it are not needed, and go: one that changes the commitment would stop an app that starts from it.
pub fn with_step(app_id: &str, kept: &[Step], step: Step) -> Vec<Step> {
    let mut back = vec![step];
    for l in kept.iter().rev() {
        let next = &back[back.len() - 1];
        let by_recovery = next.by == "recovery";
        if by_recovery && l.by == "root"
            || back.len() == 1 && l.by == next.by && l.from == next.from
        {
            continue;
        }
        let leads = if by_recovery {
            crate::parse_pubkey(&next.from).is_ok_and(|k| commitment_of(&k) == l.recovery)
        } else {
            l.to == next.from && l.recovery == next.recovery
        };
        if !leads || verify_step(app_id, l).is_err() {
            break;
        }
        back.push(l.clone());
    }
    back.reverse();
    back
}

/// The steps that an earlier package or a file carries to `root`, when every one of them holds and leads to the one after it; else none. Without the steps of the root before a
/// recovery, which nobody needs.
pub fn steps_to(app_id: &str, kept: &[Step], root: &str) -> Vec<Step> {
    let Some((last, rest)) = kept.split_last().filter(|(l, _)| l.to == root) else {
        return Vec::new();
    };
    if kept.iter().any(|s| verify_step(app_id, s).is_err()) {
        return Vec::new();
    }
    let steps = with_step(app_id, rest, last.clone());
    if kept.iter().any(|s| s.by != "root" && !steps.contains(s))
        || !steps.iter().any(|s| s.by == "recovery") && steps.len() < kept.len()
    {
        return Vec::new();
    }
    steps
}

/// The steps of an earlier package that may go into a new one: it has to be signed by the key that signs now (`root`), or be the one before the change that is made now (`step`): signed
/// by the key that the step starts from, or with the commitment of the recovery key that signs it. Anybody can sign a step of their own that leads to somebody else's key, so the
/// steps of any other package are nothing.
pub fn steps_of<'a>(earlier: &'a Trust, root: &str, step: Option<&Step>) -> &'a [Step] {
    let signed_by = |k: &str| earlier.root.len() == 1 && earlier.root[0] == k;
    let the_one_before = step.is_some_and(|s| match crate::parse_pubkey(&s.from) {
        Ok(k) if s.by == "recovery" => commitment_of(&k) == earlier.recovery,
        _ => signed_by(&s.from),
    });
    if signed_by(root) || the_one_before {
        &earlier.chain
    } else {
        &[]
    }
}

/// Of two lists that end at the same step: the first, unless the second has all of it and more. A longer list alone could be of a thief who wants to push the good steps out of the
/// `MAX_CHAIN` that a package holds. The list is whole: the caller leaves the oldest out, and says so.
pub fn fuller(first: Vec<Step>, second: Vec<Step>) -> Vec<Step> {
    let newest = &second[second.len().saturating_sub(MAX_CHAIN)..];
    let holds = |s: &Step| newest.contains(s);
    if second.len() > first.len() && first.iter().rev().take(MAX_CHAIN).all(holds) {
        second
    } else {
        first
    }
}

/// Which steps a package signed with `root` carries when no new one is made: the ones of the file beside the key, or the ones of an earlier package (`steps_of`) when they are `fuller`
/// and end at the commitment that the file says, or, without a file, that the author gives (`recovery`): a commitment is never taken from the package alone.
pub fn steps_kept(
    app_id: &str,
    mut file: Vec<Step>,
    earlier: &[Step],
    root: &str,
    recovery: &str,
) -> Vec<Step> {
    if file.last().is_none_or(|s| s.to != root) {
        file.clear();
    }
    let end = file.last().map_or(recovery, |s| &s.recovery).to_string();
    let mut earlier = steps_to(app_id, earlier, root);
    if earlier.last().is_some_and(|s| s.recovery != end) {
        earlier.clear();
    }
    fuller(file, earlier)
}

/// A step, signed.
pub fn sign_step(
    signer: &ed25519_dalek::SigningKey,
    app_id: &str,
    by_recovery: bool,
    to: &VerifyingKey,
    new_recovery: &[u8; 32],
) -> ed25519_dalek::Signature {
    use ed25519_dalek::Signer;
    signer.sign(&succession_message(
        app_id,
        by_recovery,
        &signer.verifying_key(),
        to,
        new_recovery,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn key(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }
    fn pubkey(sk: &SigningKey) -> String {
        format!("ed25519:{}", crate::hex(sk.verifying_key().as_bytes()))
    }
    fn step(
        app: &str,
        by_recovery: bool,
        signer: &SigningKey,
        to: &SigningKey,
        new_rec: &str,
    ) -> Step {
        let msg = succession_message(
            app,
            by_recovery,
            &signer.verifying_key(),
            &to.verifying_key(),
            &parse_commitment(new_rec).unwrap(),
        );
        Step {
            by: if by_recovery { "recovery" } else { "root" }.into(),
            from: pubkey(signer),
            to: pubkey(to),
            recovery: new_rec.into(),
            sig: crate::hex(&signer.sign(&msg).to_bytes()),
        }
    }
    fn trust(root: &SigningKey, rec: &str, chain: Vec<Step>) -> Trust {
        Trust {
            root: vec![pubkey(root)],
            threshold: 1,
            recovery: rec.into(),
            domain: None,
            chain,
        }
    }

    #[test]
    fn the_keys_of_trust_are_the_ones_the_critical_list_knows() {
        assert_eq!(crate::TRUST_PATHS, TRUST_KEYS);
    }

    #[test]
    fn a_domain_is_the_beginning_of_the_id_read_backwards() {
        assert!(domain_fits_id("example.org", "org.example.app"));
        assert!(domain_fits_id("example.org", "org.example"));
        assert!(domain_fits_id("app.example.org", "org.example.app.Editor"));
        // One label is not enough, and the order matters.
        assert!(!domain_fits_id("org", "org.example.app"));
        assert!(!domain_fits_id("org.example", "org.example.app"));
        assert!(!domain_fits_id("example.com", "org.example.app"));
        assert!(!domain_fits_id("example.org", "org.exampler.app"));
        assert!(!domain_fits_id("Example.org", "org.example.app"));
        assert!(!domain_fits_id("exa mple.org", "org.exa mple"));
    }

    #[test]
    fn the_steps_of_an_earlier_package_are_taken_whole_or_not_at_all() {
        let app = "org.example.app";
        let k: Vec<SigningKey> = (1..=20).map(key).collect();
        let c = |n: u8| commitment_of(&key(n).verifying_key());
        let (c1, c2) = (c(31), c(32));
        let root = |a: usize, b: usize| step(app, false, &k[a], &k[b], &c1);
        let good = [root(0, 1), root(1, 2)];
        let to = |kept: &[Step], n: usize| steps_to(app, kept, &pubkey(&k[n]));
        assert_eq!(to(&good, 2), good);
        assert!(
            to(&[], 2).is_empty() && to(&good, 1).is_empty(),
            "another key"
        );
        // One that does not hold, one of another app, one that does not lead to the next: none of them.
        let mut forged = good.clone();
        forged[0].sig = forged[1].sig.clone();
        let of_other = [step("org.example.b", false, &k[0], &k[1], &c1), root(1, 2)];
        for bad in [forged, of_other, [root(0, 3), root(1, 2)]] {
            assert!(to(&bad, 2).is_empty(), "{bad:?}");
        }
        // The steps of the root before a recovery are not needed, and that is not a loss.
        let back = step(app, true, &key(31), &k[4], &c2);
        let after = step(app, false, &k[4], &k[5], &c2);
        let all = [root(0, 1), back.clone(), after.clone()];
        assert_eq!(to(&all, 5), [back, after]);

        let kept = |file: &[Step], earlier: &[Step]| {
            steps_kept(app, file.to_vec(), earlier, &pubkey(&k[2]), &c1)
        };
        assert_eq!(kept(&[], &good), good, "the file beside the key was lost");
        assert_eq!(kept(&good, &[]), good);
        assert_eq!(kept(&good, &good[1..]), good, "an older package has fewer");
        assert_eq!(kept(&good[1..], &good), good, "all of the file and more");
        assert_eq!(
            kept(&[root(0, 1)], &good),
            good,
            "a file that leads to another key"
        );
        // A list made longer by a thief, who has old keys: the steps of the file would not be in it any more, or not in the newest eight.
        let around = [root(0, 6), root(6, 7), root(7, 2)];
        assert_eq!(kept(&good, &around), good);
        let mut much = vec![good[0].clone(), root(1, 8)];
        much.extend((8..15).map(|n| root(n, n + 1)));
        much.extend([root(15, 1), good[1].clone()]);
        assert!(good.iter().all(|s| much.contains(s)) && much.len() > MAX_CHAIN);
        assert_eq!(kept(&good, &much), good);
        // Another commitment at the end: never taken from the package, with a file and without.
        let other = [good[0].clone(), step(app, true, &key(31), &k[2], &c2)];
        assert!(kept(&[], &other).is_empty());
        assert_eq!(kept(&good[..], &other), good);
        let longer = [&good[..], &[step(app, true, &key(31), &k[2], &c2)]].concat();
        assert_eq!(kept(&good, &longer), good, "a thief of the recovery key");
    }

    #[test]
    fn the_steps_of_a_package_count_only_when_the_right_key_signed_it() {
        let app = "org.example.app";
        let (old, now, stranger, words) = (key(1), key(2), key(9), key(31));
        let c = commitment_of(&words.verifying_key());
        // Anybody can sign a step from a key of their own to the key of the author.
        let theirs = step(app, false, &stranger, &now, &c);
        assert!(verify_step(app, &theirs).is_ok());
        let of = |signer: &SigningKey| trust(signer, &c, vec![theirs.clone()]);
        assert!(steps_of(&of(&stranger), &pubkey(&now), None).is_empty());
        assert_eq!(steps_of(&of(&now), &pubkey(&now), None).len(), 1);
        // A change that is made now: the package of the key before it.
        let change = step(app, false, &old, &now, &c);
        for (signer, takes) in [(&old, 1), (&now, 1), (&stranger, 0)] {
            let of = of(signer);
            assert_eq!(steps_of(&of, &pubkey(&now), Some(&change)).len(), takes);
        }
        // The 24 words: the package may be of a thief of the signing key, but it has their commitment.
        let back = step(app, true, &words, &now, &c);
        assert_eq!(
            steps_of(&of(&stranger), &pubkey(&now), Some(&back)).len(),
            1
        );
        let mut other = of(&stranger);
        other.recovery = commitment_of(&stranger.verifying_key());
        assert!(steps_of(&other, &pubkey(&now), Some(&back)).is_empty());
    }

    #[test]
    fn a_step_more_keeps_every_step_that_an_older_pin_needs() {
        let app = "org.example.app";
        let (k1, k2, k3, r1, r2) = (key(1), key(2), key(3), key(11), key(12));
        let c = |k: &SigningKey| commitment_of(&k.verifying_key());
        let (c1, c2, c3) = (c(&r1), c(&r2), c(&key(13)));
        let from = |k: &SigningKey, rec: &str| Pin {
            root: pubkey(k),
            recovery: rec.into(),
        };
        let with = |kept: &[Step], s: &Step| with_step(app, kept, s.clone());
        let first = step(app, true, &r1, &k2, &c2);
        // A second recovery with the same key and new words, and one with a new key: a pin from before both follows them.
        for to in [&k2, &k3] {
            let second = step(app, true, &r2, to, &c3);
            let chain = with(std::slice::from_ref(&first), &second);
            assert_eq!(chain, [first.clone(), second.clone()]);
            assert_eq!(with(&chain, &second), chain, "made twice, it is there once");
            let new = trust(to, &c3, chain);
            assert_eq!(follow(app, &from(&k1, &c1), &new).unwrap(), 2);
            assert_eq!(follow(app, &from(&k2, &c2), &new).unwrap(), 1);
        }
        // The steps of the root before a recovery (of a thief, maybe) go: the recovery starts from every pin with that commitment.
        let root = step(app, false, &k1, &k2, &c1);
        let taken_back = step(app, true, &r1, &k3, &c2);
        assert_eq!(
            with(std::slice::from_ref(&root), &taken_back),
            std::slice::from_ref(&taken_back)
        );
        let new = trust(&k3, &c2, vec![taken_back.clone()]);
        for pin in [&k1, &k2] {
            assert_eq!(follow(app, &from(pin, &c1), &new).unwrap(), 1);
        }
        // The root goes on from where the steps ended; steps that end elsewhere, or do not hold, are left out.
        let on = step(app, false, &k2, &k3, &c1);
        assert_eq!(
            with(std::slice::from_ref(&root), &on),
            [root.clone(), on.clone()]
        );
        let elsewhere = step(app, false, &k1, &k3, &c1);
        assert_eq!(with(&[elsewhere], &on), std::slice::from_ref(&on));
        let mut bad = root;
        bad.sig = "00".repeat(64);
        assert_eq!(with(&[bad], &on), [on]);
        // A key that comes back: an app that pins any of the three goes on.
        let round = [
            step(app, false, &k1, &k2, &c1),
            step(app, false, &k2, &k1, &c1),
        ];
        let chain = with(&round, &step(app, false, &k1, &k3, &c1));
        assert_eq!(chain.len(), 3);
        let new = trust(&k3, &c1, chain);
        for pin in [&k1, &k2] {
            assert!(follow(app, &from(pin, &c1), &new).is_ok());
        }
    }

    #[test]
    fn the_steps_of_a_thief_do_not_stop_a_recovery() {
        let app = "org.example.app";
        let (k1, k3, thief, r1, r_thief) = (key(1), key(3), key(4), key(11), key(14));
        let c = |k: &SigningKey| commitment_of(&k.verifying_key());
        let (c1, c2, c_thief) = (c(&r1), c(&key(12)), c(&r_thief));
        // With the key of the author, his own and a recovery key of his own: steps that name the commitment of the author at the end, and another one on the way.
        let of_thief = [
            step(app, false, &k1, &thief, &c_thief),
            step(app, false, &thief, &thief, &c_thief),
            step(app, true, &r_thief, &thief, &c1),
            step(app, false, &thief, &thief, &c1),
        ];
        let back = step(app, true, &r1, &k3, &c2);
        let chain = with_step(app, &of_thief, back);
        assert!(chain.iter().all(|s| s.by == "recovery"), "{chain:?}");
        let new = trust(&k3, &c2, chain);
        for root in [&k1, &thief] {
            let pin = Pin {
                root: pubkey(root),
                recovery: c1.clone(),
            };
            assert_eq!(follow(app, &pin, &new).unwrap(), 1);
        }
    }

    #[test]
    fn the_same_keys_need_no_chain_and_other_keys_need_one_that_starts_at_the_pin() {
        let (a, b, c) = (key(1), key(2), key(3));
        let rec_sk = key(9);
        let rec = commitment_of(&rec_sk.verifying_key());
        let pin = Pin {
            root: pubkey(&a),
            recovery: rec.clone(),
        };
        assert_eq!(
            follow("org.x.app", &pin, &trust(&a, &rec, vec![])).unwrap(),
            0
        );
        // Another root with no chain: refused.
        assert!(follow("org.x.app", &pin, &trust(&b, &rec, vec![])).is_err());
        // a to b by the root: followed, one step. A second step b to c is followed from a pin at b, and skipped as history from a pin at a... no: from a it is two steps.
        let s1 = step("org.x.app", false, &a, &b, &rec);
        let s2 = step("org.x.app", false, &b, &c, &rec);
        assert_eq!(
            follow("org.x.app", &pin, &trust(&b, &rec, vec![s1.clone()])).unwrap(),
            1
        );
        assert_eq!(
            follow(
                "org.x.app",
                &pin,
                &trust(&c, &rec, vec![s1.clone(), s2.clone()])
            )
            .unwrap(),
            2
        );
        let at_b = Pin {
            root: pubkey(&b),
            recovery: rec.clone(),
        };
        assert_eq!(
            follow(
                "org.x.app",
                &at_b,
                &trust(&c, &rec, vec![s1.clone(), s2.clone()])
            )
            .unwrap(),
            1,
            "the step before the pin is history"
        );
        // A chain that does not end at the key of the package, a step of another app, a chain that starts elsewhere.
        assert!(follow("org.x.app", &pin, &trust(&c, &rec, vec![s1.clone()])).is_err());
        assert!(follow("org.y.app", &pin, &trust(&b, &rec, vec![s1.clone()])).is_err());
        assert!(follow("org.x.app", &pin, &trust(&c, &rec, vec![s2.clone()])).is_err());
    }

    #[test]
    fn the_root_cannot_change_the_recovery_commitment_and_the_recovery_key_can() {
        let (a, b, c) = (key(1), key(2), key(3));
        let (rec_sk, new_rec_sk) = (key(9), key(10));
        let rec = commitment_of(&rec_sk.verifying_key());
        let new_rec = commitment_of(&new_rec_sk.verifying_key());
        let pin = Pin {
            root: pubkey(&a),
            recovery: rec.clone(),
        };
        // A thief with the root makes a succession to his own key and a commitment of his own: refused.
        let theft = step("org.x.app", false, &a, &b, &new_rec);
        assert!(follow("org.x.app", &pin, &trust(&b, &new_rec, vec![theft])).is_err());
        // The person reveals the recovery key: a new root and a new commitment. Valid from the pin, and also from a pin that the thief moved to b.
        let fix = step("org.x.app", true, &rec_sk, &c, &new_rec);
        assert_eq!(
            follow("org.x.app", &pin, &trust(&c, &new_rec, vec![fix.clone()])).unwrap(),
            1
        );
        let moved = Pin {
            root: pubkey(&b),
            recovery: rec.clone(),
        };
        assert_eq!(
            follow("org.x.app", &moved, &trust(&c, &new_rec, vec![fix])).unwrap(),
            1,
            "the recovery succession wins over the root that was stolen"
        );
        // A recovery step signed by a key that is not the committed one.
        let wrong = step("org.x.app", true, &key(11), &c, &new_rec);
        assert!(follow("org.x.app", &pin, &trust(&c, &new_rec, vec![wrong])).is_err());
    }

    #[test]
    fn a_tampered_signature_and_the_old_bare_form_are_not_a_succession() {
        let (a, b) = (key(1), key(2));
        let rec = commitment_of(&key(9).verifying_key());
        let pin = Pin {
            root: pubkey(&a),
            recovery: rec.clone(),
        };
        let mut s = step("org.x.app", false, &a, &b, &rec);
        let first = if &s.sig[0..2] == "00" { "ff" } else { "00" };
        s.sig.replace_range(0..2, first);
        assert!(follow("org.x.app", &pin, &trust(&b, &rec, vec![s])).is_err());
        // The first version of the format signed the 32 bytes of the new key and nothing else.
        let mut bare = step("org.x.app", false, &a, &b, &rec);
        bare.sig = crate::hex(&a.sign(b.verifying_key().as_bytes()).to_bytes());
        assert!(follow("org.x.app", &pin, &trust(&b, &rec, vec![bare])).is_err());
        // A step of the recovery kind signed as if it were the root's, and the other way round: the kind is in the message.
        let mut wrong = step("org.x.app", false, &a, &b, &rec);
        wrong.by = "recovery".into();
        assert!(follow("org.x.app", &pin, &trust(&b, &rec, vec![wrong])).is_err());
        // A signature that `check` would refuse is an error of `follow` too, never a panic: too short (the fuzz finding of 2026-12-14: 22
        // bytes), too long, and of 128 bytes with a character of two bytes (a slice in the middle of it would panic).
        for sig in [
            "0".repeat(22),
            "0".repeat(130),
            format!("\u{e9}{}", "0".repeat(126)),
        ] {
            let mut bad = step("org.x.app", false, &a, &b, &rec);
            bad.sig = sig;
            assert!(follow("org.x.app", &pin, &trust(&b, &rec, vec![bad])).is_err());
        }
    }

    #[test]
    fn the_phrase_is_bip39() {
        // The published test vectors of BIP-39 for 256 bits, and the list itself.
        let zeros = phrase_of(&[0u8; 32]).join(" ");
        assert_eq!(zeros, format!("{}art", "abandon ".repeat(23)));
        let ones = phrase_of(&[0xff; 32]).join(" ");
        assert_eq!(ones, format!("{}vote", "zoo ".repeat(23)));
        assert_eq!(secret_of(&zeros).unwrap(), [0u8; 32]);
        assert_eq!(WORDS.lines().count(), 2048);
        use sha2::Digest;
        assert_eq!(
            crate::hex(&sha2::Sha256::digest(WORDS.as_bytes())),
            "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda"
        );
    }

    #[test]
    fn the_chain_file_keeps_each_app_apart() {
        let d = std::env::temp_dir().join(format!("panpak-chain-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("k.chain");
        let _ = std::fs::remove_file(&f);
        assert!(read_chain(&f, "org.a.app").is_empty());
        let st = Step {
            by: "root".into(),
            from: "ed25519:aa".into(),
            to: "ed25519:bb".into(),
            recovery: "blake3:cc".into(),
            sig: "dd".into(),
        };
        write_chain(&f, "org.a.app", &[st.clone(), st.clone()]).unwrap();
        write_chain(&f, "org.b.app", &[st]).unwrap();
        assert_eq!(read_chain(&f, "org.a.app").len(), 2);
        assert_eq!(read_chain(&f, "org.b.app").len(), 1);
        write_chain(&f, "org.a.app", &[]).unwrap();
        assert!(read_chain(&f, "org.a.app").is_empty());
        assert_eq!(read_chain(&f, "org.b.app")[0].to, "ed25519:bb");
        std::fs::remove_file(&f).unwrap();
        std::fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn the_phrase_gives_the_key_back_and_a_wrong_word_is_caught() {
        let secret = [0x5au8; 32];
        let words = phrase_of(&secret);
        assert_eq!(words.len(), 24);
        assert!(words.iter().all(|w| w.is_ascii()));
        assert_eq!(secret_of(&words.join(" ")).unwrap(), secret);
        assert_eq!(secret_of(&words.join("\n").to_uppercase()).unwrap(), secret);
        let mut other = words.clone();
        other.swap(3, 4);
        assert!(secret_of(&other.join(" ")).is_err());
        assert!(secret_of(&words[..23].join(" ")).is_err());
        let mut bad = words.clone();
        bad[0] = "xxxx".into();
        assert!(secret_of(&bad.join(" ")).is_err());
        // 2048 distinct words.
        let all: std::collections::HashSet<&str> = (0..2048).map(word).collect();
        assert_eq!(all.len(), 2048);
    }

    #[test]
    fn the_state_round_trips_and_keeps_what_it_does_not_know() {
        let text = "# x\nroot=ed25519:aa\nroot=ed25519:bb\nrecovery=blake3:cc\nfloor=4\nseen_revision=9\ninstalled=7\nfuture=1\nswitch_note=rev 3\n";
        let s = State::parse(text);
        assert_eq!(s.installed, 7);
        assert_eq!(s.roots.len(), 2);
        assert_eq!(
            (s.floor, s.seen_revision, s.source.as_str()),
            (4, 9, "author")
        );
        let again = State::parse(&s.render());
        assert_eq!(again, s);
        assert!(s.render().contains("future=1") && s.render().contains("switch_note=rev 3"));
        assert!(s.pin().is_some());
        assert!(State::parse("floor=1\n").pin().is_none());
    }

    fn code(e: anyhow::Error) -> ErrorCode {
        crate::code_of(&e, ErrorCode::E2000)
    }

    #[test]
    fn a_key_of_a_new_type_is_of_a_newer_panpak_and_a_badly_written_one_is_damaged() {
        let hex = "ab".repeat(32);
        for new in [
            format!("ed448:{hex}"),
            "ml-dsa-65:AbC+/=_".into(),
            "x:1".into(),
        ] {
            assert_eq!(
                code(crate::parse_pubkey(&new).unwrap_err()),
                ErrorCode::E0002,
                "{new}"
            );
            assert_eq!(
                code(parse_commitment(&new).unwrap_err()),
                ErrorCode::E0002,
                "{new}"
            );
        }
        for bad in [
            String::new(),
            format!("ed25519:{}", &hex[1..]),
            format!("ed25519:{}zz", &hex[2..]),
            format!("ed25519:{}", hex.to_uppercase()),
            format!("Ed25519:{hex}"),
            format!("ed25519{hex}"),
            format!("9d:{hex}"),
            format!(":{hex}"),
            "ed448:".into(),
            "ed448:a b".into(),
            "ed448:\u{e8}".into(),
            format!("{}:1", "a".repeat(33)),
        ] {
            let e = crate::parse_pubkey(&bad).unwrap_err();
            assert_ne!(code(e), ErrorCode::E0002, "{bad}");
        }
    }

    #[test]
    fn a_package_of_a_key_of_a_new_type_asks_for_a_newer_panpak() {
        let rec = commitment_of(&key(9).verifying_key());
        let mut man: crate::Manifest =
            toml::from_str("[app]\nid=\"org.x.app\"\nname=\"T\"\nversion=\"1\"\nentry=\"x\"\n")
                .unwrap();
        let mut with = |t: Trust| {
            man.trust = Some(t);
            code(check(&man).unwrap_err())
        };
        let mut t = trust(&key(1), &rec, vec![]);
        t.root = vec!["ed448:aa".into()];
        assert_eq!(with(t), ErrorCode::E0002);
        let mut t = trust(&key(1), &rec, vec![]);
        t.root = vec!["ed25519:aa".into()];
        assert_eq!(with(t), ErrorCode::E0003);
        assert_eq!(with(trust(&key(1), "sha3:aa", vec![])), ErrorCode::E0002);
        let mut s = step("org.x.app", false, &key(1), &key(2), &rec);
        s.to = "ed448:aa".into();
        let t = trust(&key(1), &rec, vec![s]);
        let pin = Pin {
            root: pubkey(&key(1)),
            recovery: rec.clone(),
        };
        let mut new = t.clone();
        new.root = vec!["ed448:aa".into()];
        assert_eq!(
            code(follow("org.x.app", &pin, &new).unwrap_err()),
            ErrorCode::E0002
        );
        assert_eq!(with(t), ErrorCode::E0002);
    }

    #[test]
    fn the_file_says_its_format_and_a_newer_one_is_neither_read_nor_changed() {
        let d = std::env::temp_dir().join(format!("panpak-trust-format-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (root, rec) = (pubkey(&key(1)), commitment_of(&key(9).verifying_key()));
        let body = format!("root={root}\nrecovery={rec}\nfloor=4\nseen_revision=9\n");
        let put = |s: &str| std::fs::write(d.join(FILE), s).unwrap();
        // The files from before the line, and the ones with it.
        for whole in [
            body.clone(),
            format!("# x\nformat=1\n{body}"),
            format!("{body}format=1\n"),
        ] {
            put(&whole);
            assert_eq!(read_to_start(&d).unwrap().floor, 4, "{whole}");
            assert_eq!(read(&d).unwrap().floor, 4);
        }
        modify(&d, |s| s.floor = 5).unwrap();
        let now = std::fs::read_to_string(d.join(FILE)).unwrap();
        assert_eq!(now.matches("format=").count(), 1);
        assert_eq!(now.lines().nth(1), Some("format=1"));
        // Data that are not the first ones of the id: the format of before must stop there, and this one reads it.
        modify(&d, |s| {
            s.space = Some("org.example.a@0123456789abcdef".into())
        })
        .unwrap();
        let now = std::fs::read_to_string(d.join(FILE)).unwrap();
        assert_eq!(now.lines().nth(1), Some("format=2"));
        assert_eq!(format_of(now.as_bytes(), 1), FormatLine::Newer);
        assert_eq!(read_to_start(&d).unwrap().floor, 5);
        for lost in [
            now.replace("space=", "spice="),
            now.replace("format=2", "format=1"),
            now.replace("space=org.example.a@0123456789abcdef", "space="),
        ] {
            put(&lost);
            assert_eq!(
                code(read_known(&d).unwrap_err()),
                ErrorCode::E1004,
                "{lost}"
            );
        }
        // A newer one, whole or cut, with lines that this panpak would take for its own.
        for newer in [
            format!("format=3\n{body}"),
            format!("{body}format=3\n"),
            format!("format=1\nformat=4\n{body}"),
            "format=3\nroot=".into(),
            format!("{body}format=3"),
            "format=99999999999999999999999999\n".into(),
            format!("root={root}\nroot=ed448:aa\nrecovery={rec}\nfloor=4\nseen_revision=9\n"),
            format!("root={root}\nrecovery=sha3:aa\nfloor=4\nseen_revision=9\n"),
        ] {
            put(&newer);
            for e in [
                read_known(&d).unwrap_err(),
                read_pinned(&d).unwrap_err(),
                read_to_start(&d).unwrap_err(),
                modify(&d, |s| s.floor = 9).unwrap_err(),
            ] {
                assert!(!e.to_string().contains("panpak remove"), "{newer}: {e}");
                assert_eq!(code(e), ErrorCode::E0002, "{newer}");
            }
            assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), newer);
        }
        // Damaged: also a line of the format that is no number, one that was cut, and a second floor.
        for bad in [
            format!("format=\n{body}"),
            format!("format=0\n{body}"),
            format!("format=+2\n{body}"),
            format!("format=x\n{body}"),
            format!("{body}format=1"),
            format!("{body}floor=x\n"),
            format!("{body}floor=2\n"),
            format!("{body}floor =\n"),
            format!("{body}seen_revision=9\n"),
            format!("root={root}\nrecovery={rec}\nfloor=x\nseen_revision=9\n"),
            format!("root={root}\nroot=ed448:aa\nrecovery=blake3:zz\nfloor=4\nseen_revision=9\n"),
            format!("root={root}\nfloor=4\nseen_revision=9\n"),
            format!("recovery={rec}\nfloor=4\nseen_revision=9\n"),
        ] {
            put(&bad);
            assert_eq!(
                code(read_to_start(&d).unwrap_err()),
                ErrorCode::E1004,
                "{bad}"
            );
        }
        std::fs::remove_file(d.join(FILE)).unwrap();
        assert_eq!(code(read_to_start(&d).unwrap_err()), ErrorCode::E1004);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_pin_is_compared_with_the_installed_version() {
        let rec = commitment_of(&key(9).verifying_key());
        let installed = trust(&key(1), &rec, vec![]);
        let mut s = State {
            roots: vec![pubkey(&key(1))],
            recovery: Some(rec.clone()),
            ..State::default()
        };
        assert!(pins(&s, &installed));
        s.recovery = Some(commitment_of(&key(8).verifying_key()));
        assert!(pins(&s, &installed), "after a rollback it is the later one");
        // While a key is replaced either is the pin.
        s.roots.push(pubkey(&key(2)));
        assert!(pins(&s, &installed));
        assert!(!pins(&s, &trust(&key(3), &rec, vec![])));
        s.roots = vec![pubkey(&key(2))];
        assert!(!pins(&s, &installed));
    }
}
