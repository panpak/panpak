// SPDX-License-Identifier: MIT OR Apache-2.0
// panpak CLI: pack a tree into an executable .panpak file (stub + payload).

// `pack` allocates and frees a buffer for every chunk (chunker output, reads);
// the musl allocator returns each large block to the system, which costs an
// mmap/munmap pair and fresh page faults per chunk. mimalloc reuses the memory
// (CLI only; the stub keeps the default allocator).
#[cfg(test)]
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod app_icon;
mod background;
mod dialog;
mod domaincheck;
mod families;
mod files;
mod floorcheck;
mod frontend;
mod gc;
mod happy;
mod helper_install;
mod icons;
mod image;
mod json;
mod kept;
mod outfile;
mod phrase;
mod protected;
mod question;
mod ranges;
mod remove;
mod source;
mod treewriter;
mod unfinished;
mod update_all;
mod webengine;
use anyhow::{bail, ensure, Context, Result};
use app_icon::IconInput;
use panpak_core::desktop::{
    self as dsk, desktop_is_ours, desktop_path, launcher_is_ours, legacy_desktop_path, sh_quote,
};
use panpak_core::record::Look;
use panpak_core::space::Space;
use panpak_core::{bail_code, coded, ensure_code, ErrorCode};
use panpak_core::{
    encode_footer, encode_index, parse_secret, Chunk, Entry, Footer, Kind, Manifest, CDC_AVG,
    CDC_MAX, CDC_MIN, ZSTD_LEVEL, ZSTD_LEVEL_CONVERT,
};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn usage() -> &'static str {
    "usage:\n  panpak key new [-o <secret-file>]   (makes the signing key, the recovery commitment and the 24 words of the recovery key; never made by itself)\n  panpak keygen -o <secret-file>      (the same, for a script)\n  panpak licenses [package]\n  (secret key: --secret-file <f> or PANPAK_SECRET_FILE=<f>, else ~/.config/panpak/secret.key; file mode 0600; its recovery commitment is the file <key>.recovery, or --recovery / PANPAK_RECOVERY; a key is never made by itself: `panpak key new`)\n  panpak pack <folder> --stub <stub> [--secret-file <f>] [--rotate-from-file <f> | --rotate-from-command <cmd> --rotate-from-key <old key> | --recover | --recover-with <words-file>] [--recovery blake3:<hash>] [--sign-command <cmd> --public-key <key> --recovery <hash>] [--previous <package>] [--level <1-22>] [-o <out.panpak>]\n  panpak convert <app.AppImage> --id <reverse-dns> --stub <stub> [--secret-file <f>] [--name N] [--version V] [--entry E] [--icon <file.png|file.svg>] [--permissions <file.toml>] [--wm-class <window class>] [--append <path in the tree>=<file>] [--update-url <url>] [--update-info <type|fields>] [--previous <package>] [--level <1-22>] [-o <out.panpak>]\n  panpak resign <package> --secret-file <f> [--id I] [--version V] [--revision N] [--update-url U] [--recovery <hash>] -o <out>   (the same files as a release of another identity, signed with your key: for tests and benchmarks)\n  panpak sbom [--export] <package | app id | https URL> [--allow-insecure-http] [--timeout <s>]   (the software bill of materials of a package, CycloneDX 1.6 JSON; --export completes it with the name, id and version, a serial number and the time, for a scanner; from a URL only the parts of the package that hold it are downloaded)\n  panpak init [folder]\n  panpak build [folder] [--secret-file <f>] [--stub <stub>] [-o <out.panpak>] [--update-lock]\n  panpak install-runtime <stub> --allow-unsigned      (not needed in the usual way: `install` installs the panpak-stub that comes with this program, and `build` embeds it; this is for another build)
  panpak install-runtime <release.tar.gz> --release-key <ed25519:...> [--allow-downgrade]
  panpak release [--official] [--app-package <f>] --version V [--secret-file <f>] [--target T] [--out-dir D]\n  panpak install [--expect-key <key> | --trust-first-key] [--show-key] [--use-existing-data] [--offline] [--despite-domain-mismatch] [--yes] [--accept-new-permissions] [--allow-downgrade] [--switch-channel] [--force-host] [--runtime <stub>] [--allow-insecure-http] [--timeout N] <package | https URL>   (from an address, only the files that are not already on this computer are downloaded; the first install of an app says whom it trusts: the domain of the author confirms the key, or the key the author published, or the key of the file; --yes alone does not, unless the domain confirms)\n  panpak update [--stage] [--offline] [--despite-domain-mismatch] [--yes] [--accept-new-permissions] [--allow-downgrade] [--switch-channel] [--force-host] [--allow-insecure-http] [--timeout N] <app-id>\n  panpak update --all [--stage] [--yes] [--offline] [--allow-insecure-http] [--timeout N]   (every installed app; an app whose new version asks for new permissions is staged and waits: accept it with panpak update <app-id>)\n  panpak apply [--yes] [--accept-new-permissions] [--at-start] <app-id>\n  panpak gc [--dry-run]   (take out of the store what no installed version reaches)\n  panpak config [show] | config set <background.updates|background.verify_mb|network.ca_file|trust.confirm_domain|translations.languages> <value>\n  panpak background [--force] [--exit] [--allow-insecure-http] <app-id>   (the check and the verification of one app; the stub starts it once a day, and with --exit when the last copy ends)\n  panpak list [--json]\n  panpak protected-action <update|internet-on|internet-off> [--accept-new-permissions] <app-id>   (the actions of protected mode, for a front end: one line of JSON)\n  panpak protected [--json] [<app-id>]   (the apps in protected mode: an installed version below the floor of its author)\n  panpak allow-internet [--undo] [--yes] <app-id>   (for scripts: turn the internet back on for an app in protected mode, or cancel it)\n  panpak remove [--purge-data] [--yes] <app-id>\n  panpak remove --ask <app-id>   (asks in a dialog; used by the menu action)\n  panpak data <app-id>   (every set of data of this id, and whose they are)\n  panpak data path [--space <name>] <app-id>\n  panpak data clear [--yes] [--unknown-owner] [--space <name>] <app-id>\n  panpak data unlock [--space <name>] <app-id>\n  panpak rollback <app-id>   (back to the last version that worked; else to the previous one)\n  panpak keep-previous [--off] <app-id>   (always keep the previous version, not only until the current one has worked)\n  panpak repair [--from <package>] [--allow-insecure-http] [--timeout N] <app-id>\n  panpak verify [--json] <app-id>   (read every file of the installed app against the signed index, now; changes nothing)
  panpak open <app-id> [file] [--read-only | --write-rename]\n  panpak inspect [--json] <package or app id>   (with --json a package goes after --)\n  panpak version --json | icon --json <app-id> | start --json <app-id> | check --json <app-id>   (for a front end: docs/JSON.md)\n  panpak permissions [--markdown]\n  panpak doctor [--fix] [--details] [package or app id]\n  panpak hide <app-id>\n  panpak show <app-id>\n  panpak allow <app-id>\n  panpak deny <app-id>\n  panpak allow-unsafe-versions [--yes] <app-id>   (remove the warning of the author about versions with a serious problem)\n  panpak allow-own-programs [--undo] [--yes] <app-id>   (an app converted from an AppImage may start the programs that it downloads or makes)\n  panpak dbus-rules <package>\n  panpak desktop-integration install|remove\n  panpak dump-index <package> <out.raw>\n  panpak dump-manifest <package> <out.toml>"
}

/// `network.ca_file` of the settings replaces the built-in list of authorities; a file that cannot be used stops the download (it never falls back to the list).
fn settings_tls() -> Result<Option<ureq::tls::TlsConfig>> {
    let Some(file) = panpak_core::config::load().ca_file else {
        return Ok(None);
    };
    let pem = fs::read(&file).with_context(|| format!("network.ca_file: cannot read {file}"))?;
    let certs: Vec<ureq::tls::Certificate<'static>> = ureq::tls::parse_pem(&pem)
        .filter_map(|i| match i {
            Ok(ureq::tls::PemItem::Certificate(c)) => Some(c),
            _ => None,
        })
        .collect();
    ensure!(
        !certs.is_empty(),
        "network.ca_file: {file} holds no certificate"
    );
    Ok(Some(
        ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::new_with_certs(&certs))
            .build(),
    ))
}

fn agent_for(url: &str, allow_insecure: bool, timeout_secs: u64) -> Result<ureq::Agent> {
    let uri: http::Uri = url.parse().context("invalid URL")?;
    match uri.scheme_str() {
        // Always HTTPS anyway; redirects stay in https (ureq) and max 3.
        Some("https") => {
            let mut builder = ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(3)
                .http_status_as_error(false)
                .timeout_global(Some(std::time::Duration::from_secs(timeout_secs)));
            if let Some(tls) = settings_tls()? {
                builder = builder.tls_config(tls);
            }
            let config = builder.build();
            // The address is chosen the way Happy Eyeballs does it: an unreachable IPv6 address does not stall the download (see `happy`).
            Ok(ureq::Agent::with_parts(
                config,
                kept::connector(),
                happy::HappyEyeballs,
            ))
        }
        // HTTP only for localhost/test WITH an explicit flag, and with no redirect
        // (max 0: a 3xx is never followed, fail on the expected 206).
        Some("http") if allow_insecure && is_localhost(uri.host().unwrap_or_default()) => {
            let config = ureq::Agent::config_builder()
                .https_only(false)
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(std::time::Duration::from_secs(timeout_secs)))
                .build();
            Ok(ureq::Agent::with_parts(
                config,
                kept::connector(),
                ureq::unversioned::resolver::DefaultResolver::default(),
            ))
        }
        Some("http") => bail_code!(
            ErrorCode::E4002,
            "HTTPS only (localhost/test require --allow-insecure-http)"
        ),
        _ => anyhow::bail!("unsupported scheme (HTTPS only, HTTP on localhost with flag)"),
    }
}

fn is_localhost(host: &str) -> bool {
    matches!(
        host,
        "localhost" | "localhost." | "127.0.0.1" | "::1" | "[::1]"
    )
}

fn read_body(body: ureq::Body, expected: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    // Read limited to expected+1: a lying/hostile server cannot make us
    // allocate more than one byte past what was agreed.
    let mut buf = Vec::new();
    body.into_reader()
        .take(expected.saturating_add(1))
        .read_to_end(&mut buf)
        .context("reading body")
        .map_err(network)?;
    if buf.len() as u64 != expected {
        return Err(network(anyhow::anyhow!(
            "truncated or excess body: {} vs {expected} bytes",
            buf.len()
        )));
    }
    Ok(buf)
}

/// GET with Range, only 206 with coherent Content-Range (else error).
/// Readable network error: what, why (one line), what to do.
/// Never `{e:?}`: ureq internals do not help the user.
fn net_err(op: &str, url: &str, e: ureq::Error) -> anyhow::Error {
    network(anyhow::anyhow!(
        "{op} on {url} failed ({e}): check the connection and URL, then retry"
    ))
}

/// An answer that is an HTTP error: a busy server (429, 503) is a `ranges::Throttled` with its `Retry-After`, the others are the readable network error.
fn http_failure(op: &str, url: &str, resp: &http::Response<ureq::Body>) -> Option<anyhow::Error> {
    let status = resp.status().as_u16();
    match status {
        429 | 503 => {
            let retry_after = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| ranges::parse_retry_after(v, std::time::SystemTime::now()));
            Some(
                anyhow::Error::new(ranges::Throttled {
                    status,
                    retry_after,
                })
                .context(format!("{op} on {url}")),
            )
        }
        400..=599 => {
            let e = anyhow::anyhow!("{op} on {url} failed (http status: {status}): check the connection and URL, then retry");
            // A server in trouble may be well later; one that does not have the file will not.
            Some(if status >= 500 { network(e) } else { e })
        }
        _ => None,
    }
}

fn http_range(agent: &ureq::Agent, url: &str, start: u64, end: u64) -> Result<(Vec<u8>, u64)> {
    ensure!(
        end >= start,
        "empty or reversed range {start}-{end} (the remote file describes itself wrongly)"
    );
    let op = format!("GET Range {start}-{end}");
    let resp =
        kept::get(agent, url, &format!("bytes={start}-{end}")).map_err(|e| net_err(&op, url, e))?;
    if let Some(e) = http_failure(&op, url, &resp) {
        return Err(e);
    }
    let (body, total) = check_range(resp, start, end, url)?;
    Ok((body, total))
}

/// A package read by ranges from an address (`update`, and `install` of an address): its footer, its manifest and its signature block. The sizes that the
/// footer gives are checked against the layout and the caps before any range is asked for; nothing that comes is trusted until it is verified (the
/// signature by the caller, with the key that it trusts; the index by its hash; each chunk by its hash when the stub uses it).
struct Remote {
    agent: ureq::Agent,
    url: String,
    total: u64,
    ft: panpak_core::Footer,
    man_b: Vec<u8>,
    sig_b: Vec<u8>,
    /// The bytes that came so far: the footer, the manifest, the signature block, then the index and the chunks.
    downloaded: std::sync::atomic::AtomicU64,
}

impl Remote {
    fn open(url: &str, allow_insecure: bool, timeout_secs: u64) -> Result<Remote> {
        json::stop_if_asked()?;
        let agent = agent_for(url, allow_insecure, timeout_secs)?;
        let (foot, total) = http_suffix(&agent, url, panpak_core::FOOTER_LEN)?;
        let ft = panpak_core::parse_footer(total, &foot)?;
        // The same layout rules as for a file on disk, before any range is asked for: nothing the footer says is used until it closes.
        panpak_core::check_layout(total, &ft)?;
        ensure!(
            ft.man_len <= panpak_core::MAX_MANIFEST_TOML,
            "remote manifest too large"
        );
        ensure!(
            ft.index_len <= panpak_core::MAX_INDEX_COMP,
            "remote index too large"
        );
        let mut r = Remote {
            agent,
            url: url.to_string(),
            total,
            ft,
            man_b: Vec::new(),
            sig_b: Vec::new(),
            downloaded: std::sync::atomic::AtomicU64::new(foot.len() as u64),
        };
        r.man_b = r.range(r.ft.man_off, r.ft.man_off + r.ft.man_len)?;
        r.sig_b = r.range(r.ft.man_off + r.ft.man_len, total - panpak_core::FOOTER_LEN)?;
        Ok(r)
    }

    /// The bytes `[start, end)` of the package; the package must not change between two requests.
    fn range(&self, start: u64, end: u64) -> Result<Vec<u8>> {
        json::stop_if_asked()?;
        let (bytes, total) = http_range(&self.agent, &self.url, start, end - 1)?;
        ensure!(
            total == self.total,
            "file changed during download ({} vs {total})",
            self.total
        );
        self.downloaded
            .fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(bytes)
    }

    /// The manifest of an update, parsed and with the checks that come before its signature (the format, the fields). `pin` is the key of
    /// the installed version: a manifest that does not read is said to need a newer panpak only when that key signed it.
    fn manifest(&self, pin: &str) -> Result<panpak_core::Manifest> {
        let man = panpak_core::read_update_manifest(&self.ft, &self.man_b, &self.sig_b, pin)?;
        panpak_core::require_format(&man)?;
        panpak_core::validate_manifest(&man)?;
        Ok(man)
    }

    /// The compressed index, and the index checked against the root hash that the signature covers.
    fn index(&self) -> Result<(Vec<u8>, Vec<u8>)> {
        let comp = self.range(self.ft.index_off, self.ft.index_off + self.ft.index_len)?;
        let raw = panpak_core::decode_capped(&comp, panpak_core::MAX_INDEX_RAW)?;
        ensure_code!(blake3::hash(&raw).as_bytes() == &self.ft.root, ErrorCode::E0004, "remote root hash mismatch: corrupt or tampered download, retry; if it persists do not trust the file");
        Ok((comp, raw))
    }

    /// The chunks into `staging` (ranges, see `ranges::fetch_chunks`); the number of chunks and their bytes.
    fn fetch(&self, staging: &Path, needed: &[panpak_core::Chunk]) -> Result<(u64, u64)> {
        let (agent, url, want) = (&self.agent, self.url.as_str(), self.total);
        // What came with a download that was stopped is not asked for again: the numbers begin there.
        let here = |c: &&panpak_core::Chunk| {
            fs::metadata(staging.join(panpak_core::hex(&c.hash)))
                .is_ok_and(|m| m.len() == u64::from(c.comp))
        };
        let sum = |bytes: &mut dyn Iterator<Item = &panpak_core::Chunk>| {
            bytes.map(|c| u64::from(c.comp)).sum::<u64>()
        };
        let all = sum(&mut needed.iter());
        let came = std::sync::atomic::AtomicU64::new(if json::asked() {
            sum(&mut needed.iter().filter(here))
        } else {
            0
        });
        let (n, bytes) = ranges::fetch_chunks(
            staging,
            needed,
            self.ft.index_off,
            ranges::Policy::default(),
            &|start, end| {
                json::stop_if_asked()?;
                let (b, total) = http_range(agent, url, start, end - 1)?;
                ensure!(total == want, "file changed during download");
                // A range may hold a few bytes between two chunks: never more than all.
                let n = b.len() as u64;
                let done = came.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
                json::downloaded(done.min(all), all);
                Ok(b)
            },
        )?;
        self.downloaded
            .fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
        Ok((n, bytes))
    }
}

/// The chunks that `chunks_to_fetch` left out for the store or for the patches (not those of the installed version): for a second try when the stub
/// found a blob damaged, or a patch that did not work out.
fn chunks_left_out(
    chunks: &[panpak_core::Chunk],
    entries: &[Entry],
    fetched: &[panpak_core::Chunk],
    have: &std::collections::HashSet<([u8; 32], u32)>,
) -> Vec<panpak_core::Chunk> {
    // Only the chunks of the files that the tree will have (the groups of translations that it leaves out are not downloaded).
    let mut used = vec![false; chunks.len()];
    for e in entries {
        if let Kind::File { chunks: ids } = &e.kind {
            for &i in ids {
                used[i as usize] = true;
            }
        }
    }
    let mut done: std::collections::HashSet<([u8; 32], u32)> =
        fetched.iter().map(|c| (c.hash, c.raw)).collect();
    chunks
        .iter()
        .enumerate()
        .filter(|(i, _)| used[*i])
        .map(|(_, c)| c)
        .filter(|c| !have.contains(&(c.hash, c.raw)) && done.insert((c.hash, c.raw)))
        .cloned()
        .collect()
}

/// What has to be downloaded of a package: the chunks of the files whose blob is not in `blobs/` of the store (of any app: two files with the same
/// chunks and mode are one blob), less the chunks in `have` (read from the files of the installed version) and those whose index is in `skip` (the
/// patches stand for them). Returns the chunks, once each, and the files that the store gives that the installed version does not have (how many, how
/// many bytes). The stub reads every blob
/// that it reuses against the signed index, so a blob that is here is not trusted for being here.
fn chunks_to_fetch(
    blobs: &Path,
    chunks: &[panpak_core::Chunk],
    entries: &[Entry],
    have: &std::collections::HashSet<([u8; 32], u32)>,
    skip: &std::collections::HashSet<u32>,
) -> (Vec<panpak_core::Chunk>, u64, u64) {
    let mut wanted = vec![false; chunks.len()];
    let (mut from_store, mut store_bytes) = (0u64, 0u64);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for e in entries {
        let Kind::File { chunks: ids } = &e.kind else {
            continue;
        };
        // A file whose chunks the installed version has already costs nothing to download: it is not counted as given by the store.
        if ids
            .iter()
            .all(|&i| have.contains(&(chunks[i as usize].hash, chunks[i as usize].raw)))
        {
            continue;
        }
        let name = panpak_core::blob_name(chunks, ids, e.mode);
        if fs::symlink_metadata(blobs.join(&name)).is_ok() {
            if seen.insert(name) {
                from_store += 1;
                store_bytes += ids
                    .iter()
                    .map(|&i| chunks[i as usize].raw as u64)
                    .sum::<u64>();
            }
            continue;
        }
        for &i in ids {
            wanted[i as usize] = true;
        }
    }
    let mut once: std::collections::HashSet<([u8; 32], u32)> = std::collections::HashSet::new();
    let needed = chunks
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            wanted[*i]
                && !have.contains(&(c.hash, c.raw))
                && !skip.contains(&(*i as u32))
                && once.insert((c.hash, c.raw))
        })
        .map(|(_, c)| c.clone())
        .collect();
    (needed, from_store, store_bytes)
}

/// The address of the patches file of a package: the address of the package and `.patches` (PANPAK-FORMAT.md §4.1). None for an address that has a query or a fragment.
fn patches_url(url: &str) -> Option<String> {
    (!url.contains('?') && !url.contains('#')).then(|| format!("{url}.patches"))
}

/// The patches of an update that can be used here, downloaded into `staging/patches/<hash>` and checked against the hash that the signed index gives: a
/// patch is used for a file only when the file that it starts from is in the installed tree (the hash of that file is the one the index gives) and
/// there is memory for it. Anything that goes wrong (no patches file, a short answer, a hash that does not match) leaves the file to its chunks. Returns
/// the paths of the files that will be rebuilt by a patch (their index in `entries`) and the bytes that came.
#[allow(clippy::too_many_arguments)]
fn fetch_patches(
    agent: &ureq::Agent,
    url: &str,
    staging: &Path,
    old_tree: &Path,
    old_entries: &[Entry],
    entries: &[Entry],
    chunks: &[panpak_core::Chunk],
    have: &std::collections::HashSet<([u8; 32], u32)>,
) -> (std::collections::HashSet<usize>, u64) {
    use panpak_core::patch;
    let none = (std::collections::HashSet::new(), 0);
    let Some(purl) = patches_url(url) else {
        return none;
    };
    // The files that a patch could start from; their BLAKE3 is checked below, on several threads.
    let mut candidates: Vec<(usize, patch::PatchRef, PathBuf, u64)> = Vec::new();
    let old_files: std::collections::HashSet<&Path> = old_entries
        .iter()
        .filter(|e| matches!(e.kind, Kind::File { .. }))
        .map(|e| e.path.as_path())
        .collect();
    let old_names = patch::libraries_by_name(old_files.iter().copied());
    // The installed tree is read below its root, whatever its links are (`treefs`); without it no patch is used.
    let Ok(old_tree) = panpak_core::treefs::Tree::open(old_tree) else {
        return none;
    };
    for (i, e) in entries.iter().enumerate() {
        let (Some(p), Kind::File { chunks: ids }) = (e.info.patch, &e.kind) else {
            continue;
        };
        if !ids
            .iter()
            .any(|&id| !have.contains(&(chunks[id as usize].hash, chunks[id as usize].raw)))
        {
            continue;
        }
        let size: u64 = ids.iter().map(|&id| chunks[id as usize].raw as u64).sum();
        let Some(base_rel) = patch::locate_base(&e.path, &|q| old_files.contains(q), &old_names)
        else {
            continue;
        };
        let Ok(meta) = old_tree.symlink_metadata(&base_rel) else {
            continue;
        };
        if !meta.file_type().is_file()
            || patch::window_log(meta.len(), size).is_none()
            || !patch::enough_memory(meta.len(), size, patch::available_memory())
        {
            continue;
        }
        candidates.push((i, p, base_rel, meta.len()));
    }
    let wanted: Vec<(&Path, u64, [u8; 32])> = candidates
        .iter()
        .map(|(_, p, b, len)| (b.as_path(), *len, p.base))
        .collect();
    let matches = bases_that_match(&old_tree, &wanted, panpak_core::work_threads());
    let plan: Vec<(usize, patch::PatchRef)> = candidates
        .into_iter()
        .zip(matches)
        .filter(|(_, ok)| *ok)
        .map(|((i, p, _, _), _)| (i, p))
        .collect();
    if panpak_core::debug_enabled() {
        let with_patch = entries.iter().filter(|e| e.info.patch.is_some()).count();
        eprintln!("panpak: debug: patches: {} files have one in the index, {} can be used here ({} bytes of patches)", with_patch, plan.len(), plan.iter().map(|(_, p)| p.len as u64).sum::<u64>());
    }
    if plan.is_empty() {
        return none;
    }
    let dir = staging.join("patches");
    // A patch that is longer than one response (a chunk is never) is asked for in pieces and put together; the others go the way the chunks do.
    const PIECE: u64 = 4 << 20;
    let (large, small): (Vec<_>, Vec<_>) = plan.iter().partition(|(_, p)| p.len as u64 > PIECE);
    let wanted: Vec<panpak_core::Chunk> = small
        .iter()
        .map(|(_, p)| panpak_core::Chunk {
            hash: p.hash,
            off: p.off,
            comp: p.len,
            raw: 0,
        })
        .collect();
    let fetched = ranges::fetch_chunks(
        &dir,
        &wanted,
        u64::MAX,
        ranges::Policy::default(),
        &|start, end| {
            json::stop_if_asked()?;
            Ok(http_range(agent, &purl, start, end - 1)?.0)
        },
    );
    let Ok((_, mut bytes)) = fetched else {
        // Cancelled: what came stays for the next time.
        if json::stop_if_asked().is_ok() {
            let _ = fs::remove_dir_all(&dir);
        }
        return none;
    };
    for (_, p) in &large {
        let file = dir.join(panpak_core::hex(&p.hash));
        if fs::metadata(&file).is_ok_and(|m| m.len() == p.len as u64) {
            continue;
        }
        let got = in_pieces(
            &|from, to| {
                json::stop_if_asked()?;
                http_range(agent, &purl, from, to).map(|(b, _)| b)
            },
            p.off,
            p.len as u64,
            PIECE,
        );
        let (ok, whole) = (got.is_some(), got.unwrap_or_default());
        if ok {
            bytes += whole.len() as u64;
            let tmp = file.with_extension("part");
            if fs::write(&tmp, &whole)
                .and_then(|_| fs::rename(&tmp, &file))
                .is_err()
            {
                let _ = fs::remove_file(&tmp);
            }
        }
    }
    let mut used = std::collections::HashSet::new();
    for (i, p) in plan {
        let f = dir.join(panpak_core::hex(&p.hash));
        if fs::read(&f)
            .is_ok_and(|b| b.len() == p.len as usize && blake3::hash(&b).as_bytes() == &p.hash)
        {
            used.insert(i);
        } else {
            let _ = fs::remove_file(&f);
        }
    }
    if panpak_core::debug_enabled() {
        eprintln!(
            "panpak: debug: patches: {} downloaded and checked, {} bytes came",
            used.len(),
            bytes
        );
    }
    (used, bytes)
}

/// The bytes `off..off+len` of a remote file, asked for in pieces of at most `piece` bytes (`get(first, last)` takes the first and the last byte, as an HTTP range does) and put
/// together. `None` when a piece does not come, or comes short.
fn in_pieces(
    get: &dyn Fn(u64, u64) -> Result<Vec<u8>>,
    off: u64,
    len: u64,
    piece: u64,
) -> Option<Vec<u8>> {
    let mut whole: Vec<u8> = Vec::with_capacity(len as usize);
    let (mut at, end) = (off, off + len);
    while at < end {
        let n = (end - at).min(piece);
        match get(at, at + n - 1) {
            Ok(b) if b.len() as u64 == n => whole.extend_from_slice(&b),
            _ => return None,
        }
        at += n;
    }
    Some(whole)
}

/// For each (file of `tree`, length, BLAKE3), whether the file has that hash: read in pieces (never whole in memory) on `threads` threads, in the
/// order given. The file is opened below the root of the tree (`treefs`), without following a link at its last name and without blocking, must still be a regular file of the length seen before, and no
/// more than that length is read; a file that cannot be read, or that changed, does not match. An update checks with it the installed files
/// that its patches start from: one after the other they cost 1.4-1.9 s for the 661 patches of Kdenlive on a cold disk (measured 2026-12-01).
fn bases_that_match(
    tree: &panpak_core::treefs::Tree,
    files: &[(&Path, u64, [u8; 32])],
    threads: usize,
) -> Vec<bool> {
    use std::io::Read;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let hash_is = |path: &Path, len: u64, want: &[u8; 32]| -> bool {
        let Ok(f) = tree.open_regular_nofollow(path) else {
            return false;
        };
        if !f
            .metadata()
            .is_ok_and(|m| m.file_type().is_file() && m.len() == len)
        {
            return false;
        }
        let mut h = blake3::Hasher::new();
        std::io::copy(&mut f.take(len.saturating_add(1)), &mut h).is_ok_and(|n| n == len)
            && h.finalize().as_bytes() == want
    };
    let next = AtomicUsize::new(0);
    let work = || {
        let mut mine = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some((path, len, want)) = files.get(i) else {
                break;
            };
            mine.push((i, hash_is(path, *len, want)));
        }
        mine
    };
    let threads = threads.clamp(1, 64).min(files.len().max(1));
    let found: Vec<Vec<(usize, bool)>> = std::thread::scope(|sc| {
        // A thread that the system does not give is left out; with none, this thread does the work.
        let workers: Vec<_> = (0..threads)
            .filter_map(|_| std::thread::Builder::new().spawn_scoped(sc, work).ok())
            .collect();
        if workers.is_empty() {
            return vec![work()];
        }
        // A worker that panicked gives nothing: its files do not match, and the update downloads their chunks.
        workers
            .into_iter()
            .map(|w| w.join().unwrap_or_default())
            .collect()
    });
    let mut out = vec![false; files.len()];
    for (i, ok) in found.into_iter().flatten() {
        out[i] = ok;
    }
    out
}

/// The chunks that are not downloaded because a patch rebuilds the files that need them: the chunks of those files that no other file needs.
fn chunks_replaced_by_patches(
    entries: &[Entry],
    patched: &std::collections::HashSet<usize>,
) -> std::collections::HashSet<u32> {
    let mut skip = std::collections::HashSet::new();
    let mut keep = std::collections::HashSet::new();
    for (i, e) in entries.iter().enumerate() {
        if let Kind::File { chunks: ids } = &e.kind {
            let set = if patched.contains(&i) {
                &mut skip
            } else {
                &mut keep
            };
            set.extend(ids.iter().copied());
        }
    }
    skip.retain(|id| !keep.contains(id));
    skip
}

/// Suffix-range: last `n` bytes (for the footer).
fn http_suffix(agent: &ureq::Agent, url: &str, n: u64) -> Result<(Vec<u8>, u64)> {
    let resp =
        kept::get(agent, url, &format!("bytes=-{n}")).map_err(|e| net_err("GET suffix", url, e))?;
    if let Some(e) = http_failure("GET suffix", url, &resp) {
        return Err(e);
    }
    ensure!(resp.status() == 206, "server without Range support (status {}): the update URL must point to a Range-served file", resp.status());
    let cr = resp
        .headers()
        .get("content-range")
        .context("missing Content-Range")?
        .to_str()
        .context("Content-Range")?
        .to_string();
    let (range, total) = cr
        .strip_prefix("bytes ")
        .and_then(|r| r.split_once('/'))
        .context("unreadable Content-Range")?;
    let (s, e) = range.split_once('-').context("unreadable Content-Range")?;
    let (s, e, total): (u64, u64, u64) = (
        s.parse().context("Content-Range")?,
        e.parse().context("Content-Range")?,
        total.parse().context("Content-Range")?,
    );
    ensure!(
        e.checked_add(1) == Some(total)
            && e.checked_sub(s).and_then(|v| v.checked_add(1)) == Some(n),
        "inconsistent Content-Range {cr} (expected last {n} bytes)"
    );
    ensure!(total <= 1 << 33, "file too large: {total} bytes");
    let body = read_body(resp.into_body(), n)?;
    Ok((body, total))
}

fn check_range(
    resp: http::Response<ureq::Body>,
    start: u64,
    end: u64,
    url: &str,
) -> Result<(Vec<u8>, u64)> {
    ensure!(resp.status() == 206, "server without Range support (status {}): the update URL must point to a Range-served file", resp.status());
    let cr = resp
        .headers()
        .get("content-range")
        .context("missing Content-Range")?
        .to_str()
        .context("Content-Range")?
        .to_string();
    // An empty or reversed range is an error, never "no limit".
    let want = end
        .checked_sub(start)
        .and_then(|n| n.checked_add(1))
        .context("empty range")?;
    let body = read_body(resp.into_body(), want)?;
    let total = panpak_core::check_range_parts(start, end, &cr, body.len())
        .with_context(|| format!("for {url}"))?;
    Ok((body, total))
}

/// The installed release of an app as the checks of `panpak_core::release` need it: its revision, channel and signed hash, the highest floor
/// seen, and (when `with_history`) the history file of its tree.
fn installed_release(
    store: &Path,
    appdir: &Path,
    record: &Path,
    man: &Manifest,
    root: &[u8; 32],
    with_history: bool,
) -> Result<panpak_core::release::Installed> {
    let rel = man.release.as_ref().context("the installed version has no [release]: it was made with a test version of panpak; remove the app and install it again")?;
    // Without the files (they are missing) the hash in the signed manifest stands for the history, so an install can put them back.
    let tree = store.join("trees").join(panpak_core::hex(root));
    let history = if with_history && tree.join(".complete").try_exists().unwrap_or(true) {
        panpak_core::release::read_tree_history(&tree, rel)
            .map_err(panpak_core::of_this_computer)?
    } else {
        None
    };
    Ok(panpak_core::release::Installed {
        revision: rel.revision,
        channel: rel.channel.clone(),
        signed: panpak_core::record::signed_hash_of(record)?,
        history,
        history_hash: rel.history.clone(),
        floor: panpak_core::release::seen_floor(appdir)
            .max(panpak_core::release::unless_waived(appdir, rel.floor)),
    })
}

/// What `cmd_update` did to one app (`update --all` says it in one line).
#[derive(Debug, Clone, PartialEq)]
enum UpdateOutcome {
    /// The installed version is the latest.
    UpToDate { version: String },
    /// The new version is installed.
    Updated { old: String, new: String },
    /// The new version is staged: it is applied at the next start of the app, when no copy runs.
    Ready { old: String, new: String },
    /// The new version is staged and asks for permissions that the installed one does not have: only the person can accept them.
    NeedsOk { old: String, new: String },
}

/// `panpak update <app-id>`. `quiet` is for `update --all`: the lines of the details (the isolation of the new version, the chunks, the bytes) are not
/// printed, and a version that asks for new permissions is staged and never applied, with no question.
#[allow(clippy::too_many_arguments)]
fn cmd_update(
    app_id: &str,
    yes: bool,
    accept_new: bool,
    allow: panpak_core::release::Allow,
    allow_insecure: bool,
    timeout_secs: u64,
    stage_only: bool,
    quiet: bool,
) -> Result<UpdateOutcome> {
    panpak_core::validate_app_id(app_id)?;
    remove::recover();
    let store = store_dir()?;
    // The lock of the app is held while the installed state is read and changed, and let go while the chunks come (it can take a while, and a start,
    // `remove` or another command may want the app): after the download the state is read again and must be the one that this update started from.
    // The store lock, shared, until the update (or its staging) ends: a collection never sees it half done. Then the lock of the app.
    let store_guard = panpak_core::applock::store_shared(&store, patience())?;
    let mut first_lock = Some(panpak_core::applock::lock_for(&store, app_id, patience())?);
    let appdir = store.join("apps").join(app_id);
    // Refuse before downloading if the launcher cannot be replaced.
    let launcher = dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(app_id);
    check_replaceable(&launcher, "launcher", &|s| launcher_is_ours(s, app_id))?;
    // The installed version is its record (the signed index and manifest) and its tree. It is read before the pin: of a version made with a newer Panpak only that is said, since
    // its key record may be one that this Panpak does not read.
    let current_link = appdir.join("current");
    let current = match panpak_core::durable::resolve_link(&current_link) {
        Ok(p) => Some(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).context("the link to the installed version cannot be read"),
    };
    let old = current
        .as_deref()
        .map(|p| panpak_core::record::open_installed(p, app_id))
        .transpose()?;
    say_finished_key_change(app_id, &appdir).map_err(panpak_core::of_this_computer)?;
    let pin = pinned(&appdir)?;
    let (current_pkg, old) = current.zip(old).context("missing current: reinstall")?;
    let (old_ft, old_man, old_raw) = (old.footer, old.manifest, old.raw_index);
    let (old_chunks0, old_entries0) = panpak_core::parse_index(&old_raw)?;
    let url = old_man
        .update
        .as_ref()
        .and_then(|u| u.url.clone())
        .context("manifest without [update].url")?;
    // Footer, manifest and signature block via Range, with total coherence and caps BEFORE allocating (the footer declares untrusted lengths).
    let mut remote = asked_once(Remote::open(&url, allow_insecure, timeout_secs))?;
    let ft = remote.ft.clone();
    let (man_b, sig_b) = (remote.man_b.clone(), remote.sig_b.clone());
    let man = before_the_signature(remote.manifest(&pin.root))?;
    // The key MUST be the pin OR a succession signed by the pin.
    // The pin only changes when the version is applied (`cmd_apply` checks the succession again).
    let new_trust = panpak_core::trust::require(&man)?;
    let new_key = new_trust
        .root
        .first()
        .context("[trust] has no root")?
        .trim()
        .to_string();
    let (followed, recovered) = panpak_core::trust::follow_steps(app_id, &pin, new_trust)?;
    ensure_code!(
        man.app.id == app_id,
        ErrorCode::E1004,
        "remote id differs from the installed app"
    );
    let signed = panpak_core::package_message(ft.version, ft.flags, &ft.root, &man_b);
    let sig = ed25519_dalek::Signature::from_bytes(&panpak_core::parse_sig_block(&sig_b)?);
    panpak_core::parse_pubkey(&new_key)?
        .verify_strict(&signed, &sig)
        .map_err(|_| coded(ErrorCode::E1001, "invalid remote signature: update refused"))?;
    json::about_version(panpak_core::version_said(&man));
    // What a reader must know; an update that needs a newer panpak is marked as such (`NeedsNewer`), for the background job.
    panpak_core::check_reader(&man)?;
    panpak_core::trust::check(&man)?;
    // A new key is asked of the domain of the author before any of the body is downloaded.
    if followed > 0 {
        ask_domain_of_a_new_key(
            &store,
            &man,
            &new_key,
            panpak_core::messages::DOMAIN_CONTRA_REFUSED_UPDATE,
        )?;
    }
    // Old and new are told by the revision, never by the version text. The floor is kept even when the update goes no further.
    let rel = man
        .release
        .as_ref()
        .context("the remote manifest has no [release]")?;
    panpak_core::release::note_release(
        &appdir,
        rel.floor,
        rel.revision,
        panpak_core::version_said(&man),
    )?;
    // The floor may have put the installed version in protected mode (or taken it out): the mark and the menu follow.
    if panpak_core::release::sync_protected(
        &appdir,
        old_man.release.as_ref().map_or(0, |r| r.revision),
    )? {
        refresh_menu_entry(app_id);
    }
    let standing = {
        let mut installed =
            installed_release(&store, &appdir, &current_pkg, &old_man, &old_ft.root, false)?;
        if recovered {
            installed.floor = rel.floor; // see `cmd_apply`
        }
        let remote_signed =
            panpak_core::release::signed_hash(ft.version, ft.flags, &ft.root, &man_b);
        panpak_core::release::check_entering(&installed, rel, &remote_signed, allow)?
    };
    if standing == panpak_core::release::Standing::Same {
        if !quiet {
            println!(
                "{} already at version {} (revision {})",
                app_id,
                panpak_core::version_label(&man),
                rel.revision
            );
        }
        let _ = current_pkg;
        panpak_core::bgstate::forget_refusal(&appdir);
        return Ok(UpdateOutcome::UpToDate {
            version: panpak_core::version_label(&man),
        });
    }
    let (index_comp, index_raw) = asked_once(remote.index())?;
    if frontend::checking() {
        // A server that says nothing holds up the other apps only while it is asked whether there is something new.
        remote.agent = agent_for(&url, allow_insecure, frontend::DOWNLOAD_SECONDS)?;
    }
    let (chunks, entries) = panpak_core::parse_index(&index_raw)?;
    panpak_core::check_glibc_family(&man, &entries)?;
    let root_hex = panpak_core::hex(&ft.root);
    // The files of the installed version are what the unchanged chunks are taken from: they must be there.
    let old_tree = store.join("trees").join(panpak_core::hex(&old_ft.root));
    ensure_code!(
        old_tree.join(".complete").exists(),
        ErrorCode::E2007,
        "the files of the installed version are missing from the store: install the app again (its data stays): `panpak install {}`",
        sh_quote(&url)
    );
    check_host(
        &man,
        allow.force_host || panpak_core::trust::read(&appdir).is_some_and(|t| t.forced_host),
    )?;
    // This version may already be staged (a background check, or an update that waited for a copy of the app to end): then nothing is downloaded.
    // The same version is the same record, byte for byte (two versions can have one root: the root is the hash of the files, not of the manifest).
    let root_hex_check = panpak_core::hex(&ft.root);
    let want_record = panpak_core::record::record_bytes(&index_comp, &man_b, &sig_b, ft.root);
    let already_staged = panpak_core::pending::staged_record(&appdir)
        .and_then(|r| fs::read(r).ok())
        .is_some_and(|b| b == want_record)
        && store
            .join("trees")
            .join(&root_hex_check)
            .join(".complete")
            .exists();
    let added = panpak_core::permissions::added(&old_man, &man);
    // `update --all` never asks: a version with new permissions is staged for the person to accept, one app at a time.
    // A front end does not ask either, but the person may have said yes to this very version while the app was open: then it enters now.
    let said_yes = json::operation()
        && already_staged
        && panpak_core::pending::read_state(&appdir).is_some_and(|s| s.accepted);
    // What only the files of the new version tell (`opens_more_sockets`): now for one that is staged, else once its tree is made.
    let mut sockets = already_staged && staged_opens_more_sockets(&appdir);
    let mut stage_only = stage_only || (quiet && (!added.is_empty() || sockets) && !said_yes);
    let (old_v, new_v) = (
        panpak_core::version_said(&old_man).to_string(),
        panpak_core::version_said(&man).to_string(),
    );
    let (old_shown, new_shown) = (
        panpak_core::version_label(&old_man),
        panpak_core::version_label(&man),
    );
    let (mut n_reused, mut n_fetched, mut downloaded) = (0u64, 0u64, 0u64);
    let mut n_from_store = 0u64;
    if already_staged {
        if !quiet {
            println!("version {new_shown} of {app_id} is already staged");
        }
    } else {
        // New permissions need a yes before anything is downloaded (current stays on a no). A staging for later (`--stage`: the background job, with no
        // one to ask) downloads and prepares all the same and leaves the question to whoever applies it.
        if !quiet {
            let x11 = x11_sign(
                &man,
                Some(&entries),
                &mut read_from_store_tree(store.join("trees").join(&root_hex)),
            );
            print_isolation(&man, x11);
        }
        if !stage_only {
            accept_new_permissions(&old_man, &man, false, yes, accept_new, "update")?;
        }
        // The groups of translations: those of the installed tree and those of the person now (PANPAK-FORMAT.md §7.8).
        let old_langs = tree_langs(&old_tree);
        let langs = old_langs.union(&panpak_core::langs::current_user_langs());
        let old_kept = kept_entries(&old_entries0, &old_langs);
        let entries_kept = kept_entries(&entries, &langs);
        // What has to be downloaded: the chunks that the installed version does not have (in the files that its tree has).
        let mut have: std::collections::HashSet<([u8; 32], u32)> = std::collections::HashSet::new();
        for e in &old_kept {
            if let Kind::File { chunks: ids } = &e.kind {
                have.extend(
                    ids.iter()
                        .map(|&i| (old_chunks0[i as usize].hash, old_chunks0[i as usize].raw)),
                );
            }
        }
        let staging = store.join("staging").join(app_id).join(&root_hex);
        drop(first_lock.take());
        if stage_only {
            // With nobody to see it, a download that cannot come in would fill the disk and stay there: the new files, unpacked and as they are downloaded.
            let files = panpak_core::writable::new_bytes(&store, &chunks, entries_kept.iter());
            let no_patch = Default::default();
            let (new, ..) = chunks_to_fetch(
                &store.join("blobs"),
                &chunks,
                &entries_kept,
                &have,
                &no_patch,
            );
            let packed: u64 = (new.iter().filter(|c| !ranges::is_there(&staging, c)))
                .map(|c| u64::from(c.comp))
                .sum();
            let end = panpak_core::messages::WRITE_NOT_INSTALLED;
            panpak_core::writable::room(&store, files.saturating_add(packed), end)?;
        }
        json::phase("download", panpak_core::messages::STEP_DOWNLOAD);
        // Files that changed and have a patch from the installed file: the patch is downloaded instead of the chunks that only that file needs.
        let (patched_files, patch_bytes) = fetch_patches(
            &remote.agent,
            &url,
            &staging,
            &old_tree,
            &old_kept,
            &entries_kept,
            &chunks,
            &have,
        );
        json::stop_if_asked()?;
        let skip = chunks_replaced_by_patches(&entries_kept, &patched_files);
        if panpak_core::debug_enabled() {
            let skipped: u64 = skip.iter().map(|&i| chunks[i as usize].comp as u64).sum();
            eprintln!(
                "panpak: debug: the chunks that the patches replace: {} chunks, {} bytes",
                skip.len(),
                skipped
            );
        }
        // What the store has already, of this app or of another, is not downloaded either (the stub reads each blob that it reuses against the index).
        let (needed, n_store, _) =
            chunks_to_fetch(&store.join("blobs"), &chunks, &entries_kept, &have, &skip);
        n_from_store = n_store;
        n_reused = (chunks.len() - needed.len()) as u64;
        let (nf, _) = remote.fetch(&staging, &needed)?;
        n_fetched = nf;
        downloaded = remote.downloaded.load(std::sync::atomic::Ordering::Relaxed) + patch_bytes;
        background::downloaded();
        panpak_core::failpoint!("update.chunks_fetched");
        json::phase("prepare", panpak_core::messages::STEP_PREPARE);
        let _app_lock = panpak_core::applock::lock_for(&store, app_id, patience())?;
        ensure_code!(
            panpak_core::durable::resolve_link(&current_link).ok().as_deref() == Some(current_pkg.as_path()),
            ErrorCode::E2008,
            "the app changed while the update was downloaded (another panpak command ran): run `panpak update {app_id}` again; what was downloaded is kept"
        );
        // The record of the new version, then the tree and the resolution, then the link that stages it.
        let packages = store.join("packages");
        fs::create_dir_all(&packages)?;
        let record = panpak_core::record::record_bytes(&index_comp, &man_b, &sig_b, ft.root);
        let dest =
            panpak_core::record::place(&packages, app_id, &man.app.version, &root_hex, &record)?;
        ensure!(dest.starts_with(&packages), "path outside the store");
        // A record that was here already (of the version before, after a rollback) is not ours to take away.
        let was_here = dest.exists();
        panpak_core::durable::write_file(&dest, &record, 0o644)?;
        panpak_core::failpoint!("stage.record_written");
        let stub_for_prepare = stable_stub_link(&store)?;
        let langs_arg = langs.to_arg();
        let prepare = || {
            run_prepare(
                &stub_for_prepare,
                &[
                    dest.as_os_str(),
                    "--chunks".as_ref(),
                    staging.as_os_str(),
                    "--from-record".as_ref(),
                    current_pkg.as_os_str(),
                    "--languages".as_ref(),
                    langs_arg.as_ref(),
                ],
            )
        };
        let mut prepared = prepare();
        // A patch that did not work out, or a blob of the store that is damaged (the stub takes it out of `blobs/`, and finds the chunks of the file
        // missing): the chunks that were left to the patches and to the store are downloaded, and it is tried again. So it is never worse than
        // downloading them in the first place.
        if prepared.is_err()
            && json::stop_if_asked().is_ok()
            && (!patched_files.is_empty() || n_from_store > 0)
        {
            let _ = fs::remove_dir_all(staging.join("patches"));
            let rest = chunks_left_out(&chunks, &entries_kept, &needed, &have);
            if remote.fetch(&staging, &rest).is_ok() {
                downloaded =
                    remote.downloaded.load(std::sync::atomic::Ordering::Relaxed) + patch_bytes;
                prepared = prepare();
            }
        }
        // From here on the version is staged: too late to cancel.
        if let Err(e) = prepared.and_then(|()| json::last_chance_to_stop()) {
            // The record is not named by any link yet: it goes, and so does what was downloaded (a chunk that came damaged would be found there
            // again by the next try; the stub checks every chunk against its hash only now).
            if !was_here {
                let _ = fs::remove_file(&dest);
            }
            // Cancelled: what came stays for the next time.
            if e.is::<json::Cancelled>() {
                return Err(e);
            }
            let _ = fs::remove_dir_all(store.join("staging").join(app_id));
            // If the installed files themselves are damaged, say so: that is `repair`, not another update.
            let (installed_idx, installed_entries) = panpak_core::parse_index(&old_raw)?;
            // A check that cannot run (the tree cannot be opened: `PANPAK-E2010`, or the folder itself) leaves the error of the prepare as it is.
            let (bad, _) =
                verify_tree(&old_tree, &installed_idx, &installed_entries).unwrap_or_default();
            if !bad.is_empty() {
                bail_code!(ErrorCode::E2007, "the files of the installed version are damaged ({} file(s) do not match the signed index, for example {}): run `panpak repair {app_id}`, then update again", bad.len(), bad[0].display());
            }
            return Err(e);
        }
        panpak_core::failpoint!("stage.prepared");
        // The history of the new version, read from its tree now that it is there, must continue the installed one (a fork is refused and the
        // record goes, as for a failed prepare).
        let new_tree = store.join("trees").join(&root_hex);
        if standing == panpak_core::release::Standing::Newer {
            let continued = panpak_core::release::read_tree_history(&new_tree, rel).and_then(|h| {
                let installed =
                    installed_release(&store, &appdir, &current_pkg, &old_man, &old_ft.root, true)?;
                panpak_core::release::check_continuity(&installed, rel.revision, h.as_deref())
            });
            if let Err(e) = continued {
                if !was_here {
                    let _ = fs::remove_file(&dest);
                }
                let _ = fs::remove_dir_all(store.join("staging").join(app_id));
                return Err(e);
            }
        }
        // The icons of the new version, from its tree, are checked before anything is staged.
        icons::read_from_tree(&new_tree, &man)?;
        sockets = opens_more_sockets(
            &store,
            (&old_man, &old_ft.root, &old_raw),
            (&man, &ft.root, &index_raw),
        );
        stage_only |= quiet && sockets;
        if sockets && !stage_only {
            // The rest was asked before the download.
            let asked = accept_new_permissions(&man, &man, true, yes, accept_new, "update");
            if let Err(e) = asked {
                if !was_here {
                    let _ = fs::remove_file(&dest);
                }
                let _ = fs::remove_dir_all(store.join("staging").join(app_id));
                return Err(e);
            }
        }
        // Staged: the state first, then the link (the link is what an apply looks for), and the yes last: a stop between them leaves a version that asks.
        panpak_core::pending::write_state(
            &appdir,
            !added.is_empty() || sockets,
            is_security_update(&dest, &old_man),
            frontend::checking() && !panpak_core::config::load().updates,
        )?;
        panpak_core::failpoint!("stage.state_written");
        panpak_core::durable::replace_symlink(&dest, &panpak_core::pending::link_path(&appdir))?;
        // Asked above.
        if !stage_only && (!added.is_empty() || sockets) {
            panpak_core::pending::accept(&appdir)?;
        }
        panpak_core::failpoint!("stage.pending_linked");
        let _ = fs::remove_dir_all(store.join("staging").join(app_id));
    }
    panpak_core::bgstate::forget_refusal(&appdir);
    if already_staged && !frontend::checking() {
        let _app_lock = match first_lock.take() {
            Some(l) => l,
            None => panpak_core::applock::lock_for(&store, app_id, patience())?,
        };
        panpak_core::pending::asked_for(&appdir)?;
        drop(_app_lock);
    }
    if stage_only {
        // The person may have said yes to this version already: then the next start applies it.
        let ready = added.is_empty() && !sockets
            || panpak_core::pending::read_state(&appdir).is_some_and(|s| s.accepted);
        if !quiet {
            if ready {
                println!("staged {app_id} {old_shown} -> {new_shown} (reused chunks {n_reused}, fetched chunks {n_fetched}); it is applied at the next start of the app when no copy runs, or by `panpak apply {app_id}`");
            } else {
                println!("staged {app_id} {old_shown} -> {new_shown}: it can do more than {old_shown}: it needs your yes: `panpak update --accept-new-permissions {app_id}`");
            }
        }
        panpak_core::pending::staged_record(&appdir).context("the staged version is gone")?;
        warn_if_built_without_view(&man, &ft.root, &index_raw);
        return Ok(if ready {
            UpdateOutcome::Ready {
                old: old_v,
                new: new_v,
            }
        } else {
            UpdateOutcome::NeedsOk {
                old: old_v,
                new: new_v,
            }
        });
    }
    drop(first_lock.take());
    json::last_chance_to_stop()?;
    json::phase("apply", panpak_core::messages::STEP_APPLY);
    match cmd_apply(app_id, yes, accept_new, false, allow)? {
        Applied::Done { dest, best_abi } => {
            // What the new version made unreachable (the version before the one that was `previous`) goes now, with this command's locks let go.
            drop(store_guard);
            gc::after(&store, &[]);
            // The cache of the app can be made again, and some caches only see files that are newer than themselves (PANPAK-FORMAT.md section 6.9).
            if let Err(e) = app_space(app_id).and_then(|s| panpak_core::cachewipe::after_change(&s))
            {
                eprintln!(
                    "panpak: the cache of {app_id} was not emptied: {}",
                    panpak_core::err_text(&e)
                );
            }
            if !quiet {
                println!("updated {app_id}: {old_shown} -> {new_shown} (reused chunks {n_reused}, fetched chunks {n_fetched}, runtime {best_abi})");
                println!("downloaded bytes: {downloaded}");
                if n_from_store > 0 {
                    println!("{n_from_store} files were already on this computer");
                }
            }
            let _ = dest;
            warn_if_built_without_view(&man, &ft.root, &index_raw);
            Ok(UpdateOutcome::Updated {
                old: old_v,
                new: new_v,
            })
        }
        // An operation says that the version waits only when that is so.
        Applied::Skipped(why) if json::operation() => bail_code!(ErrorCode::E2000, "{why}"),
        Applied::Open(why) | Applied::Skipped(why) => {
            if !quiet {
                println!("{app_id} {new_shown} is staged and not applied yet: {why}");
            }
            panpak_core::pending::staged_record(&appdir).context("the staged version is gone")?;
            warn_if_built_without_view(&man, &ft.root, &index_raw);
            Ok(UpdateOutcome::Ready {
                old: old_v,
                new: new_v,
            })
        }
    }
}

/// Whether the record at `dest` is a security update over the installed version `old`.
fn is_security_update(dest: &Path, old: &panpak_core::Manifest) -> bool {
    panpak_core::record::open_verified(dest).is_ok_and(|o| {
        panpak_core::record::security_mark(&o, old.release.as_ref().map_or(0, |r| r.revision))
    })
}

/// What `apply` did.
enum Applied {
    Done {
        dest: PathBuf,
        best_abi: u32,
    },
    /// Nothing was changed; the reason is the answer to "why not now".
    Skipped(String),
    /// Nothing was changed because a copy of the app is open: the version stays staged, and the next start applies it.
    Open(String),
}

/// `panpak apply [--yes] [--accept-new-permissions] <app-id>`: move `current` to the staged version. The stub runs it at the start of an app that has one
/// (`at_start`: it asks nothing, waits for nothing, and when a copy runs or the version asks for new permissions it leaves it for later).
fn cmd_apply(
    app_id: &str,
    yes: bool,
    accept_new: bool,
    at_start: bool,
    allow: panpak_core::release::Allow,
) -> Result<Applied> {
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    let skip = |why: &str| -> Result<Applied> { Ok(Applied::Skipped(why.to_string())) };
    if panpak_core::pending::staged_record(&appdir).is_none() {
        return skip("no update is staged");
    }
    let by_hand = panpak_core::pending::read_state(&appdir)
        .is_some_and(|s| s.by_hand && !s.enters_by_itself(panpak_core::config::load().updates));
    if at_start && by_hand {
        return skip("the person looked for it by hand, and puts it in place by hand");
    }
    // At a start nobody is asked to wait: another command on the app means "later".
    // A start does not wait: a collection that is running means "later".
    let _store_lock = match panpak_core::applock::store_shared(
        &store,
        if at_start {
            std::time::Duration::from_millis(300)
        } else {
            patience()
        },
    ) {
        Ok(l) => l,
        Err(_) if at_start => return skip("the store is being cleaned"),
        Err(e) => return Err(e),
    };
    let lock = if at_start {
        panpak_core::applock::lock_for(&store, app_id, std::time::Duration::from_millis(300))
    } else {
        panpak_core::applock::lock_for(&store, app_id, patience())
    };
    let _app_lock = match lock {
        Ok(l) => l,
        Err(e) if at_start && panpak_core::code_of(&e, ErrorCode::E2000) == ErrorCode::E2008 => {
            return skip("another panpak command is working on the app")
        }
        Err(e) => return Err(e),
    };
    if !at_start {
        // With a copy open it enters later, by itself.
        panpak_core::pending::asked_for(&appdir)?;
    }
    apply_staged(&store, app_id, yes, accept_new, at_start, allow, None)
}

/// `cmd_apply` for a command that already holds the lock of the store and the one of the app (`install` over an installed app). `seen_protected`: whether the app was in
/// protected mode before that command saw the floor of the new version; `None` when this is the first to see it.
fn apply_staged(
    store: &Path,
    app_id: &str,
    yes: bool,
    accept_new: bool,
    at_start: bool,
    allow: panpak_core::release::Allow,
    seen_protected: Option<bool>,
) -> Result<Applied> {
    let appdir = store.join("apps").join(app_id);
    let skip = |why: &str| -> Result<Applied> { Ok(Applied::Skipped(why.to_string())) };
    let Some(staged) = panpak_core::pending::staged_record(&appdir) else {
        return skip("no update is staged");
    };
    say_finished_key_change(app_id, &appdir).map_err(panpak_core::of_this_computer)?;
    let state = panpak_core::pending::read_state(&appdir);
    let current_link = appdir.join("current");
    let current_rec =
        panpak_core::durable::resolve_link(&current_link).context("missing current: reinstall")?;
    let old = panpak_core::record::open_installed(&current_rec, app_id)?;
    let new =
        match panpak_core::record::look(&staged) {
            Look::Readable(n) if n.is_record => *n,
            // Not readable by this panpak, or not now: it stays staged, for the panpak that reads it.
            Look::Newer(_) => return skip(
                "the staged version was made with a newer Panpak: update Panpak; it stays staged",
            ),
            Look::NotRead(e) => {
                return skip(&format!(
                    "the staged version could not be read now ({}); it stays staged",
                    panpak_core::err_text(&e)
                ))
            }
            _ => {
                panpak_core::pending::clear(&appdir)?;
                return skip(
                    "the staged record is not usable; it was taken away: run `panpak update` again",
                );
            }
        };
    let new_root = panpak_core::hex(&new.footer.root);
    // The same record as the installed one (not only the same files: a new version can have the same root).
    if fs::read(&staged)? == fs::read(&current_rec)? {
        panpak_core::pending::clear(&appdir)?;
        return skip("the staged version is the installed one");
    }
    if !store
        .join("trees")
        .join(&new_root)
        .join(".complete")
        .try_exists()?
    {
        panpak_core::pending::clear(&appdir)?;
        return skip("the files of the staged version are missing; it was taken away: run `panpak update` again");
    }
    ensure!(
        new.manifest.app.id == app_id,
        "the staged record is of another app"
    );
    let old_man = &old.manifest;
    let man = &new.manifest;
    // The key of the staged version is the pin or a succession that the pin signed: checked again here, not trusted from the staging.
    let pin = pinned(&appdir)?;
    let new_trust = panpak_core::trust::require(man)?;
    let (followed, recovered) = panpak_core::trust::follow_steps(app_id, &pin, new_trust)?;
    // Set when the keys change: the root and the recovery commitment that the app pins from now on.
    let rotated_to: Option<(String, String)> = (followed > 0).then(|| {
        (
            new_trust.root[0].trim().to_string(),
            new_trust.recovery.clone(),
        )
    });
    // The staged version enters over the installed one by the same rules as when it was staged (the floor may have risen since): a refusal takes
    // the staging away, so that it is not tried again at every start.
    let mut switch_note: Option<String> = None;
    // The staged version enters only because the person said so with an option of this command, which the next start would not have.
    let mut by_option = false;
    // Whether the app was in protected mode before this command saw the floor of the staged version: the end of the mode is told only then.
    let mut was_protected = false;
    {
        let rel = man
            .release
            .as_ref()
            .context("the staged record has no [release]")?;
        let checked = (|| -> Result<panpak_core::release::Standing> {
            was_protected = seen_protected
                .unwrap_or_else(|| panpak_core::release::is_marked_protected(&appdir));
            panpak_core::release::note_release(
                &appdir,
                rel.floor,
                rel.revision,
                panpak_core::version_said(man),
            )?;
            if panpak_core::release::sync_protected(
                &appdir,
                old_man.release.as_ref().map_or(0, |r| r.revision),
            )? {
                refresh_menu_entry(app_id);
            }
            let mut installed = installed_release(
                store,
                &appdir,
                &current_rec,
                old_man,
                &old.footer.root,
                true,
            )?;
            // The author took the app back with the recovery key: the floors before it may be of the thief (one above every version would close the app to its
            // author), the one that the installed version carries too. The one of the new package counts, and it is the one kept below, with the new key.
            if recovered {
                installed.floor = rel.floor;
            }
            let standing = panpak_core::release::check_entering(
                &installed,
                rel,
                &panpak_core::record::signed_hash_of(&staged)?,
                allow,
            )?;
            if standing == panpak_core::release::Standing::Newer {
                let h = panpak_core::release::read_tree_history(
                    &store.join("trees").join(&new_root),
                    rel,
                )?;
                panpak_core::release::check_continuity(&installed, rel.revision, h.as_deref())?;
            }
            by_option = matches!(
                standing,
                panpak_core::release::Standing::Older
                    | panpak_core::release::Standing::Switch { .. }
            );
            Ok(standing)
        })();
        match checked {
            Ok(panpak_core::release::Standing::Switch {
                same_revision: true,
            }) => {
                switch_note = Some(format!(
                    "{} to {} at revision {}",
                    old_man.release.as_ref().map_or("?", |r| r.channel.as_str()),
                    rel.channel,
                    rel.revision
                ));
            }
            Ok(_) => {}
            Err(e) => {
                if matches!(
                    panpak_core::code_of(&e, ErrorCode::E2000),
                    ErrorCode::E4001
                        | ErrorCode::E4003
                        | ErrorCode::E4004
                        | ErrorCode::E4005
                        | ErrorCode::E4006
                ) {
                    panpak_core::pending::clear(&appdir)?;
                }
                return Err(e);
            }
        }
    }
    let added = panpak_core::permissions::added(old_man, man);
    // The person may have accepted the new permissions of this version already (at the terminal, or in the dialog of protected mode) while a copy of the app ran: nobody asks
    // again, and the next start applies it.
    let accepted = state.is_some_and(|s| s.accepted);
    // The files are looked at again: the person may have gone back to another version since this one was staged, or the libxcb of the system may have changed.
    let sockets = opens_more_sockets(
        store,
        (&old.manifest, &old.footer.root, &old.raw_index),
        (&new.manifest, &new.footer.root, &new.raw_index),
    );
    if (!added.is_empty() || sockets) && !accepted {
        if at_start {
            return skip("it can do more than the installed version: it needs your yes: `panpak update --accept-new-permissions`");
        }
        let new_entries = panpak_core::parse_index(&new.raw_index)
            .map(|(_, e)| e)
            .ok();
        let x11 = x11_sign(
            man,
            new_entries.as_deref(),
            &mut read_from_store_tree(store.join("trees").join(&new_root)),
        );
        print_isolation(man, x11);
        accept_new_permissions(old_man, man, sockets, yes, accept_new, "update")?;
        // A copy may be running (below): the yes is kept with the versions it was given for.
        panpak_core::pending::accept(&appdir)?;
    }
    let launcher = dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(app_id);
    if let Err(e) = check_replaceable(&launcher, "launcher", &|s| launcher_is_ours(s, app_id)) {
        if at_start {
            return skip(&format!("{e:#}"));
        }
        return Err(e);
    }
    // No copy of the app may be running: two versions of one app must not run at once.
    let _copies = match remove::lock_no_copies(app_id, "the update") {
        Ok(l) => l,
        Err(e) if panpak_core::code_of(&e, ErrorCode::E2000) != ErrorCode::E2002 => return Err(e),
        // `--allow-downgrade` and `--switch-channel` are a choice of now: later it would be refused.
        Err(e) if by_option => {
            panpak_core::pending::clear(&appdir)?;
            return Err(e);
        }
        Err(_) if std::env::var_os("XDG_RUNTIME_DIR").is_none() => {
            return skip("XDG_RUNTIME_DIR is not set, so Panpak cannot tell whether a copy of the app is running; it is applied at the next start when none is")
        }
        Err(_) => {
            return Ok(Applied::Open(
                "a copy of the app is running; it is applied at the next start when none is"
                    .to_string(),
            ))
        }
    };
    let new_tree = store.join("trees").join(&new_root);
    icons::read_from_tree(&new_tree, man)?;

    // A key that is being replaced is in the pin file with the old one for the time between the two links, so that a stop at any point leaves a start that
    // works (the stub accepts either line).
    if let Some((k, _)) = &rotated_to {
        panpak_core::trust::modify(&appdir, |st| st.roots = vec![pin.root.clone(), k.clone()])?;
        panpak_core::failpoint!("apply.pin_both");
    }
    // Before the version is in place, and shown only when the installed version has the new address: a stop here, or a rollback, leaves nothing that is not true.
    let host = |m: &panpak_core::Manifest| {
        let url: http::Uri = m.update.as_ref()?.url.as_ref()?.parse().ok()?;
        Some(url.host()?.to_ascii_lowercase()).filter(|h| !h.contains([' ', '=']))
    };
    if let (Some(before), Some(now)) = (host(old_man), host(man)) {
        if before != now {
            panpak_core::trust::modify(&appdir, |st| {
                st.host_changed = Some((panpak_core::bgstate::now(), before, now));
            })?;
        }
    }
    // Before the version is in place: a stop here leaves a warning that holds, never one that was set aside for a version that is gone.
    if let Some(rel) = &man.release {
        panpak_core::release::entered(&appdir, rel.floor)?;
    }
    if !panpak_core::fullaccess::asks(man) {
        panpak_core::fullaccess::end_yes(&appdir)?;
    }
    panpak_core::durable::replace_symlink(&current_rec, &appdir.join("previous"))?;
    panpak_core::failpoint!("apply.previous_linked");
    panpak_core::durable::replace_symlink(&staged, &current_link)?;
    panpak_core::starts::reset_failed(&appdir);
    panpak_core::failpoint!("apply.current_linked");
    // The version is in: a copy that cannot be written is no error of the update.
    let _ = write_update_url(&appdir, man);
    if rotated_to.is_none() {
        panpak_core::trust::modify(&appdir, |st| st.switch_note = switch_note.clone())?;
    }
    if let Some((k, rec)) = &rotated_to {
        panpak_core::trust::modify(&appdir, |st| {
            take_key(st, k, rec, recovered, man);
            st.switch_note = switch_note.clone();
        })?;
        tell_new_key(man, *rec != pin.recovery);
    }
    panpak_core::pending::clear(&appdir)?;
    panpak_core::failpoint!("apply.pending_removed");
    protected::mode_ended(&appdir, man, was_protected);
    let (best_abi, _) = best_runtime(store)?;
    let stub = stable_stub_link(store)?;
    ensure_stable_panpak(store)?;
    // The user folders and the URL schemes of the new version.
    let (xdg_found, xdg_problems) = resolve_xdg_dirs(man);
    // (`install` has shown them.)
    if seen_protected.is_none() {
        print_xdg_dirs(&xdg_found, &xdg_problems);
    }
    write_xdg_pin(&appdir, &xdg_found)?;
    let desktop = desktop_path(app_id)?;
    let schemes = manifest_schemes(man);
    let mimes = manifest_mime_types(man);
    if desktop.exists()
        || legacy_desktop_path(app_id)?.exists()
        || !schemes.is_empty()
        || !mimes.is_empty()
    {
        fs::create_dir_all(desktop.parent().unwrap())?;
        let twin = twin_state(man);
        // The stable link names the icon of the new tree before the entry is written (the entry itself does not change when only the version does).
        let new_icon = panpak_core::desktop::point_icon(store, app_id, &new_tree, man)
            .unwrap_or_else(|e| {
                eprintln!(
                    "panpak: the icon of {app_id} was not linked: {}",
                    panpak_core::err_text(&e)
                );
                None
            });
        let text = entry_text(
            store,
            app_id,
            &man.app.name,
            &launcher,
            &schemes,
            &mimes,
            manifest_wm_class(man),
            new_icon.as_deref(),
            twin,
            panpak_core::fullaccess::no_files(&appdir, man),
        )?;
        let before = fs::read_to_string(&desktop).ok();
        write_replacing(&desktop, &text, 0o644, "desktop entry", &|s| {
            desktop_is_ours(s, app_id, &launcher)
        })?;
        note_stale_menu(before.as_deref(), &text);
        let moved = remove_legacy_desktop(app_id, &launcher)?;
        if !schemes.is_empty() || !mimes.is_empty() || moved {
            refresh_desktop_database(desktop.parent().unwrap());
        }
        // The entry names the icon of the new tree now: the copies that an earlier panpak made in the user's hicolor are no longer used.
        icons::forget_legacy_told(store, app_id);
    }
    // The launcher after the entry (when the update writes one), as at the install.
    write_replacing(
        &launcher,
        &dsk::launcher_sh(app_id, &stub, &current_link)?,
        0o755,
        "launcher",
        &|s| launcher_is_ours(s, app_id),
    )?;
    if at_start {
        eprintln!(
            "panpak: {app_id} updated from {} to {} (it was staged)",
            panpak_core::version_label(old_man),
            panpak_core::version_label(man)
        );
    }
    Ok(Applied::Done {
        dest: staged,
        best_abi,
    })
}

/// The copy of the address of the updates that the commands read without opening the record: of the version that is installed now. Empty when it has none.
fn write_update_url(appdir: &Path, man: &panpak_core::Manifest) -> Result<()> {
    let url = man.update.as_ref().and_then(|u| u.url.as_deref());
    let line = format!("{}\n", url.unwrap_or_default());
    panpak_core::durable::write_file(&appdir.join("update.url"), line.as_bytes(), 0o644)
}

/// How long a command waits for another one that works on the same app or store: a person at a window sees that something else is at work sooner.
fn patience() -> std::time::Duration {
    if json::operation() {
        std::time::Duration::from_secs(5)
    } else {
        panpak_core::applock::WAIT
    }
}

/// An error of the connection or of a server that has no answer now: for a front end it is one of the network (try again). Every other error of a download is not.
pub(crate) fn network(e: anyhow::Error) -> anyhow::Error {
    if json::operation() {
        coded(ErrorCode::E4000, panpak_core::err_text(&e))
    } else {
        e
    }
}

/// A server that is busy, where it is not asked again: the chunks are (`ranges`), the manifest and the index are not.
fn asked_once<T>(r: Result<T>) -> Result<T> {
    r.map_err(|e| {
        if e.is::<ranges::Throttled>() {
            network(e)
        } else {
            e
        }
    })
}

/// An error of the reading of a manifest whose signature was not checked yet, for a front end: a sentence of Panpak only, since the text of a parser has pieces of the file.
fn before_the_signature<T>(r: Result<T>) -> Result<T> {
    r.map_err(|e| {
        if !json::operation() || panpak_core::needs_newer(&e).is_some() {
            return e;
        }
        coded(
            panpak_core::code_of(&e, ErrorCode::E0001),
            "the package at the address of the updates cannot be read",
        )
    })
}

/// Run `panpak-stub prepare <args>` (the stub of the installed runtime): it makes the tree and the resolution of a version, with the code that a
/// start uses. Its messages are shown as they are.
fn run_prepare(stub: &Path, args: &[&std::ffi::OsStr]) -> Result<()> {
    let st = std::process::Command::new(stub)
        .arg("prepare")
        .args(args)
        .stdin(std::process::Stdio::null())
        .spawn()
        .and_then(|mut child| {
            // The person may cancel: the child is stopped, and waited for before any lock goes.
            while json::operation() {
                if let Some(st) = child.try_wait()? {
                    return Ok(st);
                }
                if json::stop_if_asked().is_err() {
                    let _ = child.kill();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            child.wait()
        })
        .with_context(|| format!("run {}", stub.display()))?;
    json::stop_if_asked()?;
    // (A runtime from before that status says it only in words.)
    let full = st.code() == Some(panpak_core::EXIT_NO_SPACE)
        || json::said().contains("out of space: free disk space");
    if !st.success() && full {
        return Err(
            anyhow::Error::new(std::io::Error::from_raw_os_error(libc::ENOSPC))
                .context("making the app ready failed; nothing was installed"),
        );
    }
    ensure!(
        st.success(),
        "making the app ready failed ({st}); nothing was installed"
    );
    Ok(())
}

/// The groups of translations of a tree of the store (`trees/<root>.langs`); every group for a tree without the list, or a path that is not a tree.
fn tree_langs(tree: &Path) -> panpak_core::langs::Langs {
    match (tree.parent(), tree.file_name().and_then(|n| n.to_str())) {
        (Some(trees), Some(root)) => panpak_core::langs::read_tree_langs(trees, root),
        _ => panpak_core::langs::Langs::All,
    }
}

/// The entries of an index that a tree with the groups `langs` has.
fn kept_entries(entries: &[Entry], langs: &panpak_core::langs::Langs) -> Vec<Entry> {
    entries
        .iter()
        .filter(|e| langs.keeps_entry(&e.path, matches!(e.kind, Kind::File { .. })))
        .cloned()
        .collect()
}

/// What is wrong with a tree compared with the signed index of its version: the files that are missing, of another size, with another content, or
/// of another kind, and the hashes of the chunks that are right (a damaged file may still hold some). The tree is read, never changed.
fn verify_tree(
    tree: &Path,
    chunks: &[panpak_core::Chunk],
    entries: &[panpak_core::Entry],
) -> Result<(Vec<PathBuf>, std::collections::HashSet<[u8; 32]>)> {
    verify_tree_with(tree, chunks, entries, false)
}

/// `verify_tree`; `gently` leaves the page cache as it found it (the daily verification of the background job, PANPAK-FORMAT.md §6.7): the pages of a
/// file that were not in the cache before the read are dropped after it, and those that were (an app may use them) stay.
/// The tree is opened through `treefs` (`PANPAK-E2010` when the system refuses `openat2`: the check stops, it does not call every file bad).
fn verify_tree_with(
    tree: &Path,
    chunks: &[panpak_core::Chunk],
    entries: &[panpak_core::Entry],
    gently: bool,
) -> Result<(Vec<PathBuf>, std::collections::HashSet<[u8; 32]>)> {
    let tree_fs = panpak_core::treefs::Tree::open(tree)?;
    // The groups of translations that the tree left out are not downloaded, not missing (PANPAK-FORMAT.md §7.8).
    let langs = tree_langs(tree);
    Ok(verify_entries(
        tree, &tree_fs, &langs, chunks, entries, gently,
    ))
}

/// `verify_tree_with` on a tree already open: every file is read below the root of the tree, whatever its links are (`treefs`).
fn verify_entries(
    tree: &Path,
    tree_fs: &panpak_core::treefs::Tree,
    langs: &panpak_core::langs::Langs,
    chunks: &[panpak_core::Chunk],
    entries: &[panpak_core::Entry],
    gently: bool,
) -> (Vec<PathBuf>, std::collections::HashSet<[u8; 32]>) {
    use panpak_core::Kind;
    use std::io::Read;
    let mut bad = Vec::new();
    let mut good = std::collections::HashSet::new();
    for e in entries {
        let path = tree.join(&e.path);
        // A file of a group that the list does not name is skipped only when it is not there: a file that is there is checked like any other, so a
        // wrong list (it is not signed) never hides a changed file.
        if !langs.keeps_entry(&e.path, matches!(e.kind, Kind::File { .. }))
            && fs::symlink_metadata(&path).is_err()
        {
            continue;
        }
        let ok = match &e.kind {
            Kind::Dir => fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()),
            Kind::Link(t) => fs::read_link(&path).is_ok_and(|l| l.to_str() == Some(t.as_str())),
            Kind::File { chunks: ids } => (|| -> Result<bool> {
                let meta = fs::symlink_metadata(&path)?;
                let want: u64 = ids.iter().map(|&i| chunks[i as usize].raw as u64).sum();
                let mut all = meta.file_type().is_file()
                    && meta.len() == want
                    && (meta.permissions().mode() & 0o111 != 0) == (e.mode & 0o111 != 0);
                if !meta.file_type().is_file() {
                    return Ok(false);
                }
                let mut f = tree_fs.open_regular_nofollow(&e.path)?;
                let cached = if gently {
                    pages_in_cache(&f, meta.len())
                } else {
                    None
                };
                let mut drop = cached.map(|c| DropAfterRead {
                    fd: std::os::unix::io::AsRawFd::as_raw_fd(&f),
                    cached: c,
                    done: 0,
                });
                let mut buf = Vec::new();
                let mut at = 0u64;
                for &id in ids {
                    let c = &chunks[id as usize];
                    buf.clear();
                    let n = (&mut f).take(c.raw as u64).read_to_end(&mut buf)?;
                    at += n as u64;
                    // Chunk by chunk: a big file never comes into the cache whole.
                    if let Some(d) = drop.as_mut() {
                        d.upto(at);
                    }
                    if n == c.raw as usize && panpak_core::verify_chunk(c, &buf).is_ok() {
                        good.insert(c.hash);
                    } else {
                        all = false;
                    }
                }
                Ok(all)
            })()
            .unwrap_or(false),
        };
        if !ok {
            bad.push(e.path.clone());
        }
    }
    (bad, good)
}

/// Which pages of a file are in the page cache now (`mincore` on a mapping that is never touched, so nothing is read in), one byte per page. `None` when
/// it cannot be known: then nothing is dropped. Only for a file of this user: for another one the kernel says only what this process mapped.
fn pages_in_cache(f: &File, len: u64) -> Option<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;
    if f.metadata().ok()?.uid() != unsafe { libc::geteuid() } {
        return None;
    }
    if len == 0 {
        return Some(Vec::new());
    }
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
        .ok()?
        .max(1);
    let size = usize::try_from(len).ok()?;
    let mut v = vec![0u8; usize::try_from(len.div_ceil(page)).ok()?];
    // SAFETY: a read-only shared mapping of a file that this function owns for its length; it is never read through, and unmapped before returning.
    let p = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ,
            libc::MAP_SHARED,
            f.as_raw_fd(),
            0,
        )
    };
    if p == libc::MAP_FAILED {
        return None;
    }
    let r = unsafe { libc::mincore(p, size, v.as_mut_ptr()) };
    unsafe { libc::munmap(p, size) };
    (r == 0).then_some(v)
}

/// `posix_fadvise(DONTNEED)` on each run of pages that were not in the cache before the read (`pages_in_cache`): for the whole pages read so far
/// (`upto`, after each chunk), and for the rest when it is dropped. Advice only: a failure changes nothing that was verified. It holds the descriptor of a
/// file that is declared before it, so it is dropped while the file is open.
struct DropAfterRead {
    fd: std::os::unix::io::RawFd,
    cached: Vec<u8>,
    /// The pages before this one are done.
    done: usize,
}

impl DropAfterRead {
    fn page() -> u64 {
        u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
            .unwrap_or(4096)
            .max(1)
    }
    /// Drop the pages that are whole below `bytes` and were not cached.
    fn upto(&mut self, bytes: u64) {
        let end = usize::try_from(bytes / Self::page())
            .unwrap_or(usize::MAX)
            .min(self.cached.len());
        self.drop_pages(end);
    }
    fn drop_pages(&mut self, end: usize) {
        let page = Self::page() as libc::off_t;
        let mut i = self.done;
        while i < end {
            if self.cached[i] & 1 != 0 {
                i += 1;
                continue;
            }
            let start = i;
            while i < end && self.cached[i] & 1 == 0 {
                i += 1;
            }
            unsafe {
                libc::posix_fadvise(
                    self.fd,
                    start as libc::off_t * page,
                    (i - start) as libc::off_t * page,
                    libc::POSIX_FADV_DONTNEED,
                );
            }
        }
        self.done = self.done.max(end);
    }
}

impl Drop for DropAfterRead {
    fn drop(&mut self) {
        // Once more over the whole file: a page that read-ahead was still bringing in when its chunk was done is locked then, and the kernel keeps it.
        self.done = 0;
        self.drop_pages(self.cached.len());
    }
}

/// What is in a tree and not in the signed index: a file or a folder that nobody signed. The marks of the store at the top (`.complete`, the `.farm` link, `.panpak-*`) are the
/// store's own and are left out. The tree is read, never changed, and a link is not followed.
fn extras_in_tree(tree: &Path, entries: &[panpak_core::Entry]) -> Vec<PathBuf> {
    let known: std::collections::HashSet<&Path> =
        entries.iter().map(|e| e.path.as_path()).collect();
    let mut extra = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(rd) = fs::read_dir(tree.join(&rel)) else {
            continue;
        };
        for e in rd.flatten() {
            let r = rel.join(e.file_name());
            let name = e.file_name();
            let name = name.to_string_lossy();
            if rel.as_os_str().is_empty()
                && (name == ".complete"
                    || name == panpak_core::libpath::FARM_LINK
                    || name.starts_with(".panpak-"))
            {
                continue;
            }
            if !known.contains(r.as_path()) {
                extra.push(r);
            } else if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(r);
            }
        }
    }
    extra.sort();
    extra
}

/// `panpak verify [--json] <app-id>`: read every file of the installed version of an app against the signed index, now, and say what differs (a file that is missing,
/// changed or of another kind, and a file that nobody signed). It changes nothing. It is a diagnosis of a damaged disk or of a change made on this machine, after the
/// fact; it is not a guarantee up to the moment the app runs (the files are not read again at a start, KL-18 of THREAT-MODEL.md). `repair` makes the files right again.
fn cmd_verify(app_id: &str, json: bool) -> Result<()> {
    #[derive(serde::Serialize)]
    struct Verified<'a> {
        id: &'a str,
        version: String,
        root: String,
        files: usize,
        bytes: u64,
        ok: bool,
        modified: Vec<String>,
        extra: Vec<String>,
    }

    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let _store_lock = panpak_core::applock::store_shared(&store, panpak_core::applock::WAIT)?;
    let _app_lock = panpak_core::applock::lock(&store, app_id)?;
    let appdir = store.join("apps").join(app_id);
    let rec_path = panpak_core::durable::resolve_link(&appdir.join("current"))
        .with_context(|| format!("{app_id} is not installed (see `panpak list`)"))?;
    let rec = panpak_core::record::open_installed(&rec_path, app_id)?;
    ensure!(
        rec.is_record,
        "the installed version is not kept as a record: reinstall the app"
    );
    let (chunks, entries) = panpak_core::parse_index(&rec.raw_index)?;
    let tree = store.join("trees").join(panpak_core::hex(&rec.footer.root));
    ensure_code!(
        tree.join(".complete").exists(),
        ErrorCode::E2007,
        "the files of the app are missing from the store: run `panpak repair {app_id}`"
    );
    let (bad, _) = verify_tree(&tree, &chunks, &entries)?;
    let extra = extras_in_tree(&tree, &entries);
    let files = entries
        .iter()
        .filter(|e| matches!(e.kind, panpak_core::Kind::File { .. }))
        .count();
    let bytes: u64 = chunks.iter().map(|c| c.raw as u64).sum();
    let names = |v: &[PathBuf]| {
        v.iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
    };
    if json {
        json::print(Verified {
            id: app_id,
            version: json::third_party(panpak_core::version_said(&rec.manifest)),
            root: panpak_core::hex(&rec.footer.root),
            files,
            bytes,
            ok: bad.is_empty() && extra.is_empty(),
            modified: names(&bad).iter().map(|n| json::third_party(n)).collect(),
            extra: names(&extra).iter().map(|n| json::third_party(n)).collect(),
        })?;
    } else if bad.is_empty() && extra.is_empty() {
        println!(
            "{app_id} {}: the signature of the record is good and all {files} files ({bytes} bytes) match the signed index (root {}).\nThis is a check of the files in the store now: it does not prove that they stay as they are until the app runs.",
            panpak_core::version_label(&rec.manifest),
            &panpak_core::hex(&rec.footer.root)[..16]
        );
    } else {
        for (what, v) in [
            ("missing, changed or of another kind", &bad),
            ("not in the signed index", &extra),
        ] {
            if !v.is_empty() {
                println!(
                    "{app_id}: {} file(s) {what}, for example {}",
                    v.len(),
                    names(v)
                        .iter()
                        .take(5)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }
    ensure_code!(
        bad.is_empty() && extra.is_empty(),
        ErrorCode::E2007,
        "{} file(s) of {app_id} do not match the signed index: a damaged disk or a change made on this machine; run `panpak repair {app_id}` to make them right",
        bad.len() + extra.len()
    );
    Ok(())
}

/// Remove a tree of the store: its folders are not writable, so they are made writable first.
fn remove_store_tree(path: &Path) -> Result<()> {
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755))?;
            for e in fs::read_dir(&p)? {
                stack.push(e?.path());
            }
        }
    }
    fs::remove_dir_all(path).with_context(|| format!("remove {}", path.display()))
}

/// `panpak repair [--from <package>] [--allow-insecure-http] [--timeout N] <app-id>`: make the files of the installed version right again. The tree is
/// compared with the signed index; the chunks that the intact files hold are kept, the others come from the update URL of the app (the same version:
/// refused if the server now serves another) or from the package file named by `--from`. A copy that runs stops the repair.
fn cmd_repair(
    app_id: &str,
    from: Option<&Path>,
    allow_insecure: bool,
    timeout_secs: u64,
) -> Result<()> {
    panpak_core::validate_app_id(app_id)?;
    remove::recover();
    let store = store_dir()?;
    let _store_lock = panpak_core::applock::store_shared(&store, panpak_core::applock::WAIT)?;
    let _app_lock = panpak_core::applock::lock(&store, app_id)?;
    let appdir = store.join("apps").join(app_id);
    let rec_path = panpak_core::durable::resolve_link(&appdir.join("current"))
        .with_context(|| format!("{app_id} is not installed (see `panpak list`)"))?;
    let rec = panpak_core::record::open_installed(&rec_path, app_id)?;
    ensure!(
        rec.is_record,
        "the installed version is not kept as a record: reinstall the app"
    );
    let (chunks, entries) = panpak_core::parse_index(&rec.raw_index)?;
    let root_hex = panpak_core::hex(&rec.footer.root);
    let tree = store.join("trees").join(&root_hex);
    let complete = tree.join(".complete").exists();
    // The groups of translations of the tree, and those of the person now: a language that the person uses and the tree left out comes with the
    // repair (the background job runs it when the language changes, PANPAK-FORMAT.md §7.8).
    let had = tree_langs(&tree);
    let langs = had.union(&panpak_core::langs::current_user_langs());
    let (bad, good) = if complete {
        verify_tree(&tree, &chunks, &entries)?
    } else {
        (Vec::new(), good_from_tree(&tree, &chunks, &entries))
    };
    let present = panpak_core::langs::groups_in(
        entries
            .iter()
            .map(|e| (e.path.as_path(), matches!(e.kind, Kind::File { .. }))),
    );
    let added = had.missing(&langs, &present);
    let new_langs = !added.is_empty();
    let entries = kept_entries(&entries, &langs);
    if complete && bad.is_empty() && !new_langs {
        println!(
            "{app_id} {}: the files match the signed index; nothing to repair",
            panpak_core::version_label(&rec.manifest)
        );
        clear_damaged(&appdir);
        // The menu entry names the stable icon link, moved to the icon of the tree; the copies that an earlier panpak made in the user's hicolor go (nothing else is touched).
        refresh_menu_entry(app_id);
        icons::forget_legacy_told(&store, app_id);
        return Ok(());
    }
    if complete && bad.is_empty() {
        println!(
            "{}: translations added for {}",
            rec.manifest.app.name,
            added.iter().cloned().collect::<Vec<_>>().join(", ")
        );
    } else if complete {
        println!("{app_id}: {} file(s) of the tree are missing or do not match the signed index, for example {}", bad.len(), bad.iter().take(3).map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
    } else {
        println!(
            "{app_id}: the files of the installed version ({}) are not in the store",
            panpak_core::version_label(&rec.manifest)
        );
    }
    // Held to the end: no copy starts on a tree that is half made, and the cache is emptied under it.
    let _lock = remove::lock_no_copies(app_id, "the repair")?;
    // The chunks that no intact file holds, of the files that the tree will have.
    let mut used = vec![false; chunks.len()];
    for e in &entries {
        if let Kind::File { chunks: ids } = &e.kind {
            for &i in ids {
                used[i as usize] = true;
            }
        }
    }
    let needed: Vec<panpak_core::Chunk> = chunks
        .iter()
        .enumerate()
        .filter(|(i, c)| used[*i] && !good.contains(&c.hash))
        .map(|(_, c)| c.clone())
        .collect();
    let staging = store.join("staging").join(app_id).join(&root_hex);
    let (n, bytes) = match from {
        Some(pkg) => {
            let mut pf = File::open(pkg).with_context(|| format!("open {}", pkg.display()))?;
            let pft = panpak_core::read_footer(&mut pf)?;
            let (_pman, praw) = panpak_core::verify(&mut pf, &pft)?;
            ensure!(pft.root == rec.footer.root, "{} is not the installed version (another root hash): repair needs the package of the same version", pkg.display());
            // The same root hash means the same index, so the offsets of the chunks in the record's index are the offsets in this file.
            let _ = praw;
            // A file here: one read at a time, nothing in between.
            use std::os::unix::fs::FileExt;
            ranges::fetch_chunks(
                &staging,
                &needed,
                pft.index_off,
                ranges::Policy::local(),
                &|start, end| {
                    let mut v = vec![0u8; (end - start) as usize];
                    pf.read_exact_at(&mut v, start)
                        .context("read the package")?;
                    Ok(v)
                },
            )?
        }
        None => {
            let url = fs::read_to_string(appdir.join("update.url"))
                .ok()
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty());
            let url = url.context("the app has no update URL: give the package of the same version with --from <package>")?;
            let agent = agent_for(&url, allow_insecure, timeout_secs)?;
            let (foot, total) = http_suffix(&agent, &url, panpak_core::FOOTER_LEN)?;
            let rft = panpak_core::parse_footer(total, &foot)?;
            panpak_core::check_layout(total, &rft)?;
            ensure!(rft.root == rec.footer.root, "the update URL serves another version now (another root hash): install that one with `panpak install {}`, or give the package of the installed version with --from <package>", sh_quote(&url));
            ranges::fetch_chunks(
                &staging,
                &needed,
                rft.index_off,
                ranges::Policy::default(),
                &|start, end| {
                    let (b, t) = http_range(&agent, &url, start, end - 1)?;
                    ensure!(t == total, "file changed during download");
                    Ok(b)
                },
            )?
        }
    };
    println!("fetched {n} chunk(s), {bytes} bytes");
    panpak_core::failpoint!("repair.fetched");
    // The cache of the app can be made again, and some caches only see files that are newer than themselves (PANPAK-FORMAT.md section 6.9).
    // Before the tree is made right: after a stop later than that, the next repair finds nothing to do.
    if let Err(e) = app_space(app_id).and_then(|s| panpak_core::cachewipe::while_locked(&s)) {
        eprintln!(
            "panpak: the cache of {app_id} was not emptied: {}",
            panpak_core::err_text(&e)
        );
    }
    // Before anything moves: an error here leaves the tree where it is.
    let stub = stable_stub_link(&store)?;
    // The damaged tree moves aside; the new one is made from its intact files and the chunks; only when it is there does the old one go.
    let aside = tree.with_extension(format!("damaged{}", std::process::id()));
    let had_tree = fs::symlink_metadata(&tree).is_ok();
    if had_tree {
        fs::rename(&tree, &aside).context("move the damaged tree aside")?;
        let _ = fs::remove_file(tree.with_extension("readonly"));
    }
    panpak_core::failpoint!("repair.tree_moved_aside");
    let langs_arg = langs.to_arg();
    let mut args: Vec<&std::ffi::OsStr> = vec![
        rec_path.as_os_str(),
        "--chunks".as_ref(),
        staging.as_os_str(),
        "--languages".as_ref(),
        langs_arg.as_ref(),
    ];
    if had_tree {
        args.push("--from-tree".as_ref());
        args.push(aside.as_os_str());
    }
    if let Err(e) = run_prepare(&stub, &args) {
        if had_tree && !tree.exists() {
            let _ = fs::rename(&aside, &tree);
            // The list beside the tree names the groups of the tree that is back.
            let _ = panpak_core::durable::write_file(
                &panpak_core::langs::langs_path(&store.join("trees"), &root_hex),
                format!("{}\n", had.to_arg()).as_bytes(),
                0o644,
            );
        }
        return Err(e);
    }
    panpak_core::failpoint!("repair.prepared");
    if had_tree {
        remove_store_tree(&aside)?;
    }
    let _ = fs::remove_dir_all(store.join("staging").join(app_id));
    panpak_core::starts::clear_pending(&store.join("apps").join(app_id));
    println!(
        "repaired {app_id} {}",
        panpak_core::version_label(&rec.manifest)
    );
    clear_damaged(&appdir);
    refresh_menu_entry(app_id);
    icons::forget_legacy_told(&store, app_id);
    Ok(())
}

/// The background job noted damaged files: they are right now (or were never wrong), so the note goes.
pub(crate) fn clear_damaged(appdir: &Path) {
    let mut st = panpak_core::bgstate::read(appdir);
    if st.damaged != 0 {
        st.damaged = 0;
        st.damaged_first.clear();
        let _ = panpak_core::bgstate::write(appdir, &st);
    }
}

/// The chunks of a tree that is not marked complete (a tree that was never finished is not in the store under its name, so this is only for
/// a folder somebody left): none are trusted.
fn good_from_tree(
    _tree: &Path,
    _chunks: &[panpak_core::Chunk],
    _entries: &[panpak_core::Entry],
) -> std::collections::HashSet<[u8; 32]> {
    std::collections::HashSet::new()
}

/// The version that a rollback brings back.
pub(crate) struct Back {
    /// The record that is installed now, and the one that comes back.
    now: PathBuf,
    back: PathBuf,
    name: String,
    pub(crate) version: String,
    pub(crate) revision: u64,
    /// The last version that worked is damaged or missing, so the previous one comes back: said before anything changes.
    instead: bool,
}

/// The key record of an app, for a command that stops without it. The one of a version made with a newer Panpak may be one that this Panpak does not read: then only that is
/// said, and nobody is asked to remove the app.
fn known_key(appdir: &Path, app_id: &str) -> Result<Option<panpak_core::trust::State>> {
    panpak_core::trust::read_known(appdir).map_err(|e| {
        let current = panpak_core::durable::resolve_link(&appdir.join("current"));
        match current.map(|c| panpak_core::record::look(&c)) {
            Ok(l @ (Look::Newer(_) | Look::NotRead(_))) => {
                panpak_core::record::cannot_read(l, app_id, false)
            }
            _ => e,
        }
    })
}

/// Which version `panpak rollback` brings back, or why none: every rule of the command is here, so that a front end offers what the command would do. It changes
/// nothing.
pub(crate) fn rollback_target(store: &Path, appdir: &Path, app_id: &str) -> Result<Back> {
    let current = appdir.join("current");
    let previous = appdir.join("previous");
    let cur_t = panpak_core::durable::resolve_link(&current).context("missing current")?;
    // The version that came before and worked (`last_good`, PANPAK-FORMAT.md section 6.10) comes back when there is one that is not the installed one; else the
    // previous version, as before.
    // A version signed by another key than the pinned one (the author changed the key after it) would be refused at every start: the previous version is taken
    // instead when it is another one that can start, and else nothing is changed (below).
    // Not readable by this panpak is not "of another key": another version must not take its place without a word.
    let mut lost = false;
    // Only a link that is not there is "no such version".
    let mut good = match panpak_core::durable::resolve_link(&appdir.join(panpak_core::starts::LAST_GOOD)) {
        Ok(g) => Some(g).filter(|g| g != &cur_t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => bail_code!(ErrorCode::E2000, "the link to the last version of {app_id} that worked cannot be read; nothing was changed ({e})"),
    };
    if let Some(g) = good.clone() {
        match panpak_core::record::look(&g) {
            Look::Newer(_) => bail_code!(ErrorCode::E0002, "the last version of {app_id} that worked was made with a newer Panpak: update Panpak; nothing was changed"),
            Look::NotRead(e) => bail_code!(ErrorCode::E2000, "the last version of {app_id} that worked could not be read now; nothing was changed ({})", panpak_core::err_text(&e)),
            Look::Damaged(_) => lost = true,
            Look::Missing => {
                lost = true;
                good = None;
            }
            Look::Readable(_) => {}
        }
    }
    let signed_by_the_pin = |rec: &Path| {
        panpak_core::record::open_verified(rec)
            .is_ok_and(|o| panpak_core::trust::is_pinned_key(appdir, &o.manifest))
    };
    let good = match (good, panpak_core::durable::resolve_link(&previous)) {
        (Some(g), Ok(p)) if !signed_by_the_pin(&g) && p != cur_t && signed_by_the_pin(&p) => None,
        (g, _) => g,
    };
    let instead = lost && good.is_none();
    if lost && !instead {
        bail_code!(ErrorCode::E2007, "the last version of {app_id} that worked is damaged, and no other version can be used now; nothing was changed");
    }
    // The link that names it: the identity of the record is checked through that link (it must be a record of this app).
    let (prev_t, via) = match good {
        Some(g) => (g, appdir.join(panpak_core::starts::LAST_GOOD)),
        None => match panpak_core::durable::resolve_link(&previous) {
            Ok(t) => (t, previous.clone()),
            // The collection takes the link out with the version (PANPAK-FORMAT.md section 6.8): a version withdrawn by its author is said as such.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(floor) = panpak_core::starts::withdrawn_floor(appdir) {
                    bail_code!(ErrorCode::E4003, "the previous version was withdrawn by the author (its revision is below the floor {floor} that the author set for this app) and is not kept: a rollback to it is refused");
                }
                // Never updated, or the previous version was taken out by the collection: the same answer, true in both cases.
                let name: String = panpak_core::record::open_verified(&cur_t)
                    .map(|o| o.manifest.app.name)
                    .unwrap_or_else(|_| app_id.to_string())
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                return Err(panpak_core::told(
                    ErrorCode::E2000,
                    panpak_core::i18n::fill(
                        &panpak_core::i18n::tr(panpak_core::messages::ROLLBACK_NOTHING),
                        &[("name", name), ("id", app_id.to_string())],
                    ),
                ));
            }
            Err(e) => return Err(e).context("missing previous: no update to roll back"),
        },
    };
    // The previous version was taken out because it is below the floor of its author: say that, not that a file is missing.
    if fs::symlink_metadata(&prev_t).is_err() {
        if let Some(floor) = panpak_core::starts::withdrawn_floor(appdir) {
            bail_code!(ErrorCode::E4003, "the previous version was withdrawn by the author (its revision is below the floor {floor} that the author set for this app) and is not kept: a rollback to it is refused");
        }
    }
    // The files of the version that comes back must still be there.
    let pft = {
        let mut pf = File::open(&prev_t).with_context(|| format!("open {}", prev_t.display()))?;
        let (pft, is_record) = panpak_core::record::read_any_footer(&mut pf)?;
        // Nothing below the floor comes back, not even by a rollback.
        let (pman_for_floor, _) = panpak_core::verify(&mut pf, &pft)?;
        let prev_rev = pman_for_floor
            .release
            .as_ref()
            .context("the previous version has no [release]")?
            .revision;
        let installed_floor = panpak_core::record::open_verified(&cur_t)
            .ok()
            .and_then(|o| o.manifest.release.map(|r| r.floor))
            .map_or(0, |f| panpak_core::release::unless_waived(appdir, f));
        panpak_core::release::check_rollback(
            panpak_core::release::seen_floor(appdir).max(installed_floor),
            prev_rev,
        )?;
        // `previous` must be a record of this app, as the start asks of `current` (PP-01): otherwise the swap would leave the app with a record that it cannot start.
        if is_record {
            panpak_core::record::check_identity(
                &via,
                &pman_for_floor.app.id,
                &pman_for_floor.app.version,
                &panpak_core::hex(&pft.root),
            )?;
        }
        // The same for the key: the start refuses a version that the pinned key did not sign, so the refusal is said here, before a link moves. An app with no
        // trust record has no key to compare: it does not start with any version, and the start says why.
        let key = known_key(appdir, app_id)?;
        if key.is_some() && !panpak_core::trust::is_pinned_key(appdir, &pman_for_floor) {
            let clean = |s: &str| -> String { s.chars().filter(|c| !c.is_control()).collect() };
            let now = panpak_core::record::open_verified(&cur_t)?.manifest;
            let known = !panpak_core::version_is_made(&pman_for_floor)
                && !panpak_core::version_is_made(&now);
            return Err(panpak_core::told(
                ErrorCode::E1004,
                panpak_core::i18n::fill(
                    &panpak_core::i18n::tr(if known {
                        panpak_core::messages::ROLLBACK_KEY_CHANGED
                    } else {
                        panpak_core::messages::ROLLBACK_KEY_CHANGED_UNKNOWN
                    }),
                    &[
                        ("name", clean(&now.app.name)),
                        ("old", clean(&pman_for_floor.app.version)),
                        ("now", clean(&now.app.version)),
                    ],
                ),
            ));
        }
        (
            pft,
            pman_for_floor.app.name.clone(),
            panpak_core::version_said(&pman_for_floor).to_string(),
            prev_rev,
        )
    };
    let (pft, name, version, revision) = pft;
    ensure_code!(
        store
            .join("trees")
            .join(panpak_core::hex(&pft.root))
            .join(".complete")
            .exists(),
        ErrorCode::E2007,
        "the files of the previous version are missing from the store: no rollback"
    );
    Ok(Back {
        now: cur_t,
        back: prev_t,
        name,
        version,
        revision,
        instead,
    })
}

/// `asked`: the installed version that the question to the person was about; when another one is installed by now, nothing is changed.
fn cmd_rollback(app_id: &str, asked: Option<&Path>) -> Result<PathBuf> {
    panpak_core::validate_app_id(app_id)?;
    let _store_lock = panpak_core::applock::store_shared(&store_dir()?, patience())?;
    let _app_lock = panpak_core::applock::lock_for(&store_dir()?, app_id, patience())?;
    let appdir = store_dir()?.join("apps").join(app_id);
    let store = store_dir()?;
    say_finished_key_change(app_id, &appdir).map_err(panpak_core::of_this_computer)?;
    ensure!(
        asked.is_none_or(|a| {
            panpak_core::durable::resolve_link(&appdir.join("current")).is_ok_and(|c| c == a)
        }),
        "another version is installed now: nothing was changed"
    );
    let Back {
        now: cur_t,
        back: prev_t,
        name: back_name,
        version: back_version,
        instead,
        ..
    } = rollback_target(&store, &appdir, app_id)?;
    let (current, previous) = (appdir.join("current"), appdir.join("previous"));
    // Two versions of one app never run at once on the same data. Unlike an update, a rollback does not wait for the next start: it is asked for now, and a version that waits
    // must be newer (`release::check_entering`).
    let copies = remove::lock_no_copies(app_id, "the rollback").map_err(|e| {
        if !app_is_open(app_id) {
            return e;
        }
        let clean = |s: &str| -> String { s.chars().filter(|c| !c.is_control()).collect() };
        panpak_core::told(
            ErrorCode::E2002,
            panpak_core::i18n::fill(
                &panpak_core::i18n::tr(panpak_core::messages::for_version(
                    panpak_core::messages::ROLLBACK_RUNNING,
                    &back_version,
                )),
                &[("name", clean(&back_name)), ("old", clean(&back_version))],
            ),
        )
    })?;
    if instead {
        let clean = |s: &str| -> String { s.chars().filter(|c| !c.is_control()).collect() };
        println!(
            "{}",
            panpak_core::i18n::fill(
                &panpak_core::i18n::tr(panpak_core::messages::for_version(
                    panpak_core::messages::ROLLBACK_INSTEAD,
                    &back_version,
                )),
                &[("name", clean(&back_name)), ("old", clean(&back_version))],
            )
        );
    }
    // Full access ends with a version that does not ask for it, also when one goes back to it.
    if !panpak_core::record::open_verified(&prev_t)
        .is_ok_and(|o| panpak_core::fullaccess::asks(&o.manifest))
    {
        panpak_core::fullaccess::end_yes(&appdir)?;
    }
    // Swap current<->previous: two links, each replaced in one rename; a stop between them leaves both naming the old previous.
    panpak_core::durable::replace_symlink(&prev_t, &current)?;
    panpak_core::failpoint!("rollback.between_links");
    panpak_core::durable::replace_symlink(&cur_t, &previous)?;
    // A version that was installed with `--force-host`: it starts again, as it did.
    if let Ok(back) = panpak_core::record::open_verified(&prev_t) {
        let _ = write_update_url(&appdir, &back.manifest);
        if check_host(&back.manifest, true)? {
            panpak_core::trust::modify(&appdir, |st| st.forced_host = true)?;
        }
    }
    panpak_core::starts::reset_failed(&appdir);
    drop(copies); // `after_change` looks at the same lock
                  // The cache of the app can be made again, and some caches only see files that are newer than themselves (PANPAK-FORMAT.md section 6.9).
    if let Err(e) = app_space(app_id).and_then(|s| panpak_core::cachewipe::after_change(&s)) {
        eprintln!(
            "panpak: the cache of {app_id} was not emptied: {}",
            panpak_core::err_text(&e)
        );
    }
    // The entry names the icon in the tree of the version that is current: after a rollback that is the other tree, and the one that was left is
    // `previous`, which the next collection can take away.
    refresh_menu_entry(app_id);
    {
        use panpak_core::i18n::{fill, tr};
        let name: String = back_name.chars().filter(|c| !c.is_control()).collect();
        let old: String = back_version.chars().filter(|c| !c.is_control()).collect();
        println!(
            "{}",
            fill(
                &tr(panpak_core::messages::for_version(
                    panpak_core::messages::ROLLED_BACK,
                    &back_version,
                )),
                &[("name", name), ("old", old)]
            )
        );
    }
    Ok(prev_t)
}

/// The AppImage that a package was converted from, with the version that it said.
fn converted_from(man: &panpak_core::Manifest, o: &panpak_core::Origin) -> String {
    if panpak_core::version_is_made(man) {
        format!("{} (unknown version)", o.converted_from)
    } else {
        format!("{} (version {})", o.converted_from, o.version)
    }
}

/// The notification after "Go back": the title is the name of the app, the body says that it is back (`name`, `old`, empty when it is unknown), or that it could not go back and why. The reason is
/// the first line of the error, without control characters and at most 200 characters; it comes from Panpak, never from the app.
fn rollback_notice(
    name: &str,
    old: &str,
    done: std::result::Result<(), &anyhow::Error>,
) -> (String, String) {
    rollback_notice_in(
        panpak_core::i18n::current(),
        &hidden_folders(),
        name,
        old,
        done,
    )
}

/// The body of that notification when the app is open: nothing was changed, and the question comes back.
fn rollback_later(cat: Option<&panpak_core::i18n::Catalog>, name: &str, old: &str) -> String {
    panpak_core::i18n::fill(
        &panpak_core::i18n::tr_in(
            cat,
            panpak_core::messages::for_version(panpak_core::messages::ROLLBACK_LATER, old),
        ),
        &[
            ("name", crate::remove::markup_safe(name)),
            ("old", crate::remove::markup_safe(old)),
        ],
    )
}

/// `rollback_notice` in the language of the catalog `cat` (`None`: English), so that a test does not depend on the language of the machine.
fn rollback_notice_in(
    cat: Option<&panpak_core::i18n::Catalog>,
    hide: &[String],
    name: &str,
    old: &str,
    done: std::result::Result<(), &anyhow::Error>,
) -> (String, String) {
    use panpak_core::i18n::{fill, tr_in};
    use panpak_core::messages as m;
    // The body of a notification can be read as markup by the desktop: the characters that start it are written as entities (the name is chosen by the author of the app).
    let esc = |s: &str| crate::remove::markup_safe(s);
    let vals = |extra: Option<String>| {
        let mut v = vec![("name", esc(name)), ("old", esc(old))];
        if let Some(r) = extra {
            v.push(("reason", esc(&r)));
        }
        v
    };
    let body = match done {
        Ok(()) => fill(
            &tr_in(cat, m::for_version(m::ROLLBACK_DONE, old)),
            &vals(None),
        ),
        Err(e) => {
            // The first line of the error, without the paths of the store (they hold the name of the user), without control characters, at most 200 characters.
            let reason: String =
                without_paths(panpak_core::err_text(e).lines().next().unwrap_or(""), hide)
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect();
            fill(
                &tr_in(cat, m::for_version(m::ROLLBACK_FAILED, old)),
                &vals(Some(reason)),
            )
        }
    };
    (name.to_string(), body)
}

/// The text with the paths taken out. First the folders that are known (`hide`: the home of the person and the store, which can hold spaces) are replaced as a whole, then every
/// word that still holds a `/` is replaced by `...` (a path, a `file://` address, a relative path). What ends the word (`:`, `,`, `;`, `.`, a quote, a bracket) stays. An
/// error of the store names files in the home of the person, and the name of the user is in them.
fn without_paths(s: &str, hide: &[String]) -> String {
    let mut t = s.to_string();
    let mut known: Vec<&String> = hide.iter().filter(|h| h.len() > 1).collect();
    known.sort_by_key(|h| std::cmp::Reverse(h.len()));
    for h in known {
        t = t.replace(h.as_str(), "...");
    }
    t.split(' ')
        .map(|w| {
            if w.contains('/') {
                let head: String = w
                    .chars()
                    .take_while(|c| matches!(c, '(' | '[' | '<' | '\'' | '"' | '`'))
                    .collect();
                let tail: String = w
                    .chars()
                    .rev()
                    .take_while(|c| {
                        matches!(
                            c,
                            ':' | ',' | ';' | '.' | '\'' | '"' | ')' | ']' | '>' | '`'
                        )
                    })
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                format!("{head}...{tail}")
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The folders that a notification must not show: the home of the person and the store.
fn hidden_folders() -> Vec<String> {
    let mut v = Vec::new();
    if let Some(h) = std::env::var_os("HOME") {
        v.push(h.to_string_lossy().into_owned());
    }
    if let Ok(d) = store_dir() {
        v.push(d.to_string_lossy().into_owned());
    }
    v
}

/// Why the notice of an app that did not start is shown: the reason of a failed start (an error code, a crash, a stop), or the first line of an error of Panpak that stopped
/// the start before the app ran.
enum StartCause {
    Reason(panpak_core::starts::Reason),
    Blocked(String),
}

/// The reason that a start stopped by Panpak shows: the first line of its error, the paths taken out (the home and the store by name, then every word with a `/`), no control
/// characters, at most 200 characters. Panpak's own words: nothing of the app is in an error that stops the start before the app runs.
fn blocked_text(t: &str, hide: &[String]) -> String {
    without_paths(t.lines().next().unwrap_or(""), hide)
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}

/// How long the notice of an app that did not start waits for its button: a banner is on the screen for a few seconds, and a person who reaches for it can take longer.
const NOT_STARTED_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// `panpak start-failed <app-id> <reason>` (started detached by the stub, never by a person): the notification that the app did not start, with the reason in Panpak's
/// words and, when the log of the start is there, the button "Show details" that opens it. The notification is `transient` (not kept in the list). No notification
/// service: nothing is shown, and the log stays.
fn cmd_start_failed(app_id: &str, cause: StartCause) -> Result<()> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    panpak_core::validate_app_id(app_id)?;
    let appdir = store_dir()?.join("apps").join(app_id);
    // The name of the app from its verified record; when the record itself does not verify (a start that Panpak stopped for that) the id stands for it.
    let name: String = panpak_core::durable::resolve_link(&appdir.join("current"))
        .ok()
        .and_then(|cur| panpak_core::record::open_verified(&cur).ok())
        .map(|o| o.manifest.app.name)
        .unwrap_or_else(|| app_id.to_string())
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let title = fill(&tr(m::NOT_STARTED_TITLE), &[("name", name.clone())]);
    let mut with_button = String::new();
    // The button opens the log of the start that failed; a start that Panpak stopped before the app ran has no log of its own (an old one would mislead), so no button.
    let blocked = matches!(cause, StartCause::Blocked(_));
    let text = match cause {
        StartCause::Reason(panpak_core::starts::Reason::Exit(_)) => {
            with_button = tr(m::NOT_STARTED_WHERE).into_owned();
            fill(&tr(m::NOT_STARTED_CLOSED), &[("name", name)])
        }
        StartCause::Reason(r) => panpak_core::starts::reason_text(r),
        // The error text of Panpak (the first line), without the paths of the person's folders and without control characters, at most 200 characters.
        StartCause::Blocked(t) => blocked_text(&t, &hidden_folders()),
    };
    // The log of this start comes open, as the standard input (the stub opens it when it writes it). The file `last-start.log` is not looked up here: a start that
    // follows at once removes it (the log is the one of the last start), and this notice would lose its button.
    let held = if blocked { None } else { held_start_log() };
    let button = tr(m::NOT_STARTED_DETAILS);
    if crate::dialog::notice(
        &title,
        &text,
        &with_button,
        held.is_some().then_some(button.as_ref()),
        NOT_STARTED_WAIT,
    ) {
        // The file of the log, with the program of the desktop that opens a file of that kind.
        if let (Some(open), Some(log)) = (
            crate::remove::find_tool("xdg-open"),
            held.and_then(|f| start_log_to_open(&appdir, f)),
        ) {
            let _ = std::process::Command::new(open)
                .arg(&log)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }
    Ok(())
}

/// The most that the log of a start holds: the 16 KiB of the tail and Panpak's first line.
const START_LOG_MAX: u64 = 16 * 1024 + 1024;

/// The log of the start that failed, given open as the standard input by the stub: a regular file that is not empty and not over `START_LOG_MAX`; anything else
/// (no input, a terminal, a pipe) is no log.
fn held_start_log() -> Option<fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: dup of the standard input; the new descriptor is owned by the File.
    let fd = unsafe { libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 3) };
    if fd < 0 {
        return None;
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    let f = unsafe { fs::File::from_raw_fd(fd) };
    let md = f.metadata().ok()?;
    (md.is_file() && md.len() > 0 && md.len() <= START_LOG_MAX).then_some(f)
}

/// The path that "Show details" opens: `last-start.log` while it is still the log of this start (the same file), else a copy of this log in `shown-start.log`
/// (mode 0600, made new through a temporary file and a rename, never through a link), because the program that opens it needs a path.
fn start_log_to_open(appdir: &Path, mut held: fs::File) -> Option<PathBuf> {
    use std::io::{Read, Seek, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let log = appdir.join("last-start.log");
    let ours = held.metadata().ok()?;
    if fs::symlink_metadata(&log)
        .is_ok_and(|md| md.is_file() && md.dev() == ours.dev() && md.ino() == ours.ino())
    {
        return Some(log);
    }
    let mut text = Vec::new();
    held.rewind().ok()?;
    (&mut held)
        .take(START_LOG_MAX)
        .read_to_end(&mut text)
        .ok()?;
    let (tmp, copy) = (
        appdir.join(".shown-start.log.tmp"),
        appdir.join("shown-start.log"),
    );
    let _ = fs::remove_file(&tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(&text));
    if written.is_ok() && fs::rename(&tmp, &copy).is_ok() {
        Some(copy)
    } else {
        let _ = fs::remove_file(&tmp);
        None
    }
}

/// How long the answer "Go back" waits for an app that is open: a start that lasts longer did not fail (`panpak_core::starts`).
const ROLLBACK_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether a copy of the app runs, as far as Panpak can see.
fn app_is_open(app_id: &str) -> bool {
    std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|r| {
        app_space(app_id)
            .and_then(|s| panpak_core::stalelocks::copies_alive(Path::new(&r), &s))
            .unwrap_or(false)
    })
}

/// `panpak rollback --ask <app-id>`: the window that the stub opens when the installed version failed to start twice in a row (`panpak_core::starts`) and an
/// earlier version that worked is still there. "Go back" is `panpak rollback`; "Try again" starts the app again. No window tool, or no earlier version: nothing happens.
fn cmd_rollback_ask(app_id: &str, reason: Option<panpak_core::starts::Reason>) -> Result<()> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    let cur =
        panpak_core::durable::resolve_link(&appdir.join("current")).context("missing current")?;
    let Some(good) = panpak_core::starts::last_good_to_go_back(&appdir) else {
        // The situation of the question is gone (the version was proven, or there is nothing to go back to): a pending question is dropped.
        panpak_core::starts::clear_pending(&appdir);
        anyhow::bail!("no earlier version that worked");
    };
    let (now, before) = (
        panpak_core::record::open_verified(&cur)?.manifest,
        panpak_core::record::open_verified(&good)?.manifest,
    );
    let clean = |s: &str| -> String { s.chars().filter(|c| !c.is_control()).collect() };
    let known = !panpak_core::version_is_made(&now) && !panpak_core::version_is_made(&before);
    let (body_text, go_back) = if known {
        (m::NO_START_BODY, m::NO_START_GO_BACK)
    } else {
        (m::NO_START_BODY_UNKNOWN, m::NO_START_GO_BACK_UNKNOWN)
    };
    let vals = vec![
        ("name", clean(&now.app.name)),
        ("new", clean(&now.app.version)),
        ("old", clean(&before.app.version)),
    ];
    // The question is pending from now until a button or a window answers it. One process waits at a time: the lock is on the pending file.
    let Some(_waiting) = panpak_core::starts::hold_pending(
        &appdir,
        &cur.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ) else {
        return Ok(());
    };
    // The version may have been changed back between the look above and the lock (another process of the same question was answered): then there is nothing to ask.
    if panpak_core::durable::resolve_link(&appdir.join("current"))
        .ok()
        .as_ref()
        != Some(&cur)
    {
        panpak_core::starts::clear_pending(&appdir);
        return Ok(());
    }
    // The reason, when the stub gave one, goes in front of the sentence of the question (Panpak's words, never the output of the app).
    let body = match reason {
        Some(r) => format!(
            "{} {}",
            panpak_core::starts::reason_text(r),
            fill(&tr(body_text), &vals)
        ),
        None => fill(&tr(body_text), &vals),
    };
    let answer = crate::dialog::ask(
        app_id,
        &fill(&tr(m::NO_START_TITLE), &vals),
        &body,
        &fill(&tr(go_back), &vals),
        &tr(m::NO_START_TRY_AGAIN),
    );
    match answer {
        // Nobody answered: the file stays, and the next start of the app asks again.
        crate::dialog::Answer::Unanswered | crate::dialog::Answer::NoTool => return Ok(()),
        _ => {}
    }
    match answer {
        crate::dialog::Answer::Yes => {
            // The lock on the pending file is kept until the version is changed back, and the file is cleared after that: a second process that was started for the same failure finds
            // the lock and ends, instead of asking the same question again between the answer and the change.
            let refused = |d: &Result<PathBuf>| {
                d.as_ref()
                    .is_err_and(|e| panpak_core::code_of(e, ErrorCode::E2000) == ErrorCode::E2002)
            };
            let mut done = cmd_rollback(app_id, Some(&cur));
            // The start that made the question may still be ending, or a new one that fails like it: a short wait, longer than a failed start. A refusal is tried again also when
            // the copy has ended just after it: the answer must not be lost in between.
            let since = std::time::Instant::now();
            while refused(&done) && since.elapsed() < ROLLBACK_WAIT {
                if app_is_open(app_id) {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    continue;
                }
                done = cmd_rollback(app_id, Some(&cur));
                if !app_is_open(app_id) {
                    break;
                }
            }
            // The app is open: nothing was changed, the question stays, and the next start asks it again.
            let open = refused(&done) && app_is_open(app_id);
            if !refused(&done) {
                panpak_core::starts::clear_pending(&appdir);
            }
            // The lock is let go before the notification: a slow tool must not hold it.
            drop(_waiting);
            // The person pressed a button and sees a spinner: tell them how it ended (nothing is told after "Try again": the app itself is the answer). The version in the
            // text is the one that came back (`cmd_rollback` picks its own target and can fall back to `previous`), not the one that the question named.
            let said_before = remove::clean(panpak_core::version_said(&before));
            let restored: Option<String> = done
                .as_ref()
                .ok()
                .and_then(|p| panpak_core::record::open_verified(p).ok())
                .map(|o| remove::clean(panpak_core::version_said(&o.manifest)));
            let (title, mut body) = rollback_notice(
                &vals[0].1,
                restored.as_deref().unwrap_or(&said_before),
                done.as_ref().map(|_| ()),
            );
            if open {
                body = rollback_later(panpak_core::i18n::current(), &vals[0].1, &said_before);
            }
            crate::remove::notify(&title, &body);
            done?;
        }
        crate::dialog::Answer::No => {
            // "Try again": the failures so far are forgotten, so that the question comes back only after two new failures in a row (the start that follows is the first).
            panpak_core::starts::reset_failed(&appdir);
            panpak_core::starts::clear_pending(&appdir);
            use std::os::unix::process::CommandExt;
            let (_, runtime) = best_runtime(&store)?;
            let err = std::process::Command::new(&runtime)
                .arg("run")
                .arg(appdir.join("current"))
                .exec();
            anyhow::bail!("exec failed: {err}");
        }
        crate::dialog::Answer::NoTool | crate::dialog::Answer::Unanswered => {}
    }
    Ok(())
}

/// `panpak open <app> [file] [--read-only | --write-rename]`: open a file with the app, granting
/// the sandbox ONLY that file (read and write; read only with --read-only).
/// Without a file, ask the host picker (outside the sandbox).
fn cmd_open(app_id: &str, file: Option<&str>, readonly: bool, rename: bool) -> Result<()> {
    use std::os::unix::process::CommandExt;
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let current = store.join("apps").join(app_id).join("current");
    ensure!(
        fs::symlink_metadata(&current).is_ok(),
        "{app_id} not installed: run `panpak install` first"
    );
    let target: PathBuf = match file {
        Some(f) => std::fs::canonicalize(f)
            .context("check the path")
            .with_context(|| format!("unopenable file: {f}"))?,
        None => pick_host_file()
            .context("no file chosen (or no picker available: install zenity or kdialog)")?,
    };
    ensure!(
        target.is_file(),
        "open: not a regular file: {}",
        target.display()
    );
    let (best_abi, runtime) = best_runtime(&store)?;
    let _ = best_abi;
    let mut cmd = std::process::Command::new(&runtime);
    // The person names the file.
    cmd.env_remove(panpak_core::fullaccess::FROM_DESKTOP_ENV);
    // The link of the installed app, as its launcher gives it: this is a start like the one from the menu (the question of protected mode, the update that is
    // ready, the lock of the copies, the count of the starts).
    cmd.arg("run")
        .arg(&current)
        .arg("--panpak-open")
        .arg(&target);
    if readonly {
        cmd.arg("--panpak-open-readonly");
    }
    if rename {
        // The warning is the stub's, when it opens the folder (without the document portal); with the portal the flag is not used and the stub says so.
        cmd.arg("--panpak-open-rename");
    }
    cmd.arg(&target);
    let err = cmd.exec();
    anyhow::bail!("exec failed: {err}")
}

/// Host file picker, run OUTSIDE the sandbox (the CLI is not
/// confined). Returns the chosen path or an error if cancelled/missing.
fn pick_host_file() -> Result<PathBuf> {
    let home = dirs::home_dir().context("no home dir")?;
    let home_s = home.to_string_lossy().into_owned();
    for (bin, args) in [
        ("zenity", vec!["--file-selection".to_string()]),
        (
            "kdialog",
            vec!["--getopenfilename".to_string(), home_s.clone()],
        ),
    ] {
        let Some(program) = crate::remove::find_tool(bin) else {
            continue;
        };
        let out = std::process::Command::new(program)
            .args(&args)
            .env("HOME", &home)
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if !p.is_empty() {
                    return std::fs::canonicalize(&p)
                        .with_context(|| format!("chosen file not openable: {p}"));
                }
                anyhow::bail!("selection cancelled");
            }
        }
    }
    anyhow::bail!("no picker available: install zenity or kdialog, or pass the file")
}

/// Read DT_NEEDED from a little-endian ELF32/64. Non-ELF or static -> [].
/// Minimal bounds-checked parser (no external ELF crates).
fn elf_needs(path: &Path) -> Result<Vec<String>> {
    panpak_core::elf_needs(path)
}

/// The package of the Panpak app that goes with a release: whole, signed with the key that is in this panpak, and as `tests/window_package.py` of this source wants it (its permissions, the
/// licenses of what is inside). The CI does not make that package, so this is where nobody can forget it.
fn check_app_package(pkg: &Path) -> Result<()> {
    let mut f = File::open(pkg).with_context(|| format!("open {}", pkg.display()))?;
    let ft = panpak_core::read_footer(&mut f)?;
    let (man, _) = panpak_core::verify(&mut f, &ft)?;
    ensure!(
        man.app.id == panpak_core::panpakapp::ID && panpak_core::panpakapp::is_ours(&man),
        "{} is not the Panpak app signed with the key that is in this panpak; nothing was made",
        pkg.display()
    );
    let test = Path::new("tests/window_package.py");
    let ok = std::process::Command::new("python3")
        .arg("-I")
        .arg(test)
        .arg("--release")
        .arg(pkg)
        .status()
        .with_context(|| format!("run python3 {}", test.display()))?
        .success();
    ensure!(
        ok,
        "{} did not pass {} (run the release from the top of the source); nothing was made",
        pkg.display(),
        test.display()
    );
    Ok(())
}

/// Print license texts: the ones built into this binary, or those embedded
/// in a (verified) package.
fn cmd_licenses(pkg: Option<&Path>) -> Result<()> {
    let files: Vec<(String, Vec<u8>)> = match pkg {
        None => LICENSE_FILES
            .iter()
            .map(|(n, t)| (n.to_string(), t.as_bytes().to_vec()))
            .collect(),
        Some(p) => {
            let mut f = File::open(p).with_context(|| format!("open {}", p.display()))?;
            let ft = panpak_core::read_footer(&mut f)?;
            let (_man, raw_index) = panpak_core::verify(&mut f, &ft)?;
            let files = panpak_core::read_package_licenses(&mut f, &raw_index)?;
            ensure!(
                !files.is_empty(),
                "package has no embedded licenses (built by an older panpak?)"
            );
            files
        }
    };
    for (name, data) in files {
        println!("===== {name} =====");
        println!("{}", String::from_utf8_lossy(&data));
    }
    Ok(())
}

/// `panpak key new [-o <secret-file>]` (and `panpak keygen -o <f>`, the same): the signing key (the root, the "mother key") and the recovery key. The signing key is
/// written to the file (mode 0600, never overwritten) and the recovery commitment beside it (`<file>.recovery`, a public text). The recovery key itself is shown once, as
/// 24 words to print and keep somewhere else, and is not kept on this machine: it is what gets the app back from a thief of the signing key.
fn cmd_key_new(out: &Path) -> Result<()> {
    use std::io::Read;
    let (vk, _) = create_secret_file(out)?;
    let mut rec = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut rec)?;
    let rec_vk = ed25519_dalek::SigningKey::from_bytes(&rec).verifying_key();
    let commitment = panpak_core::trust::commitment_of(&rec_vk);
    let mut cf = out.as_os_str().to_owned();
    cf.push(".recovery");
    let cf = PathBuf::from(cf);
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&cf)
            .with_context(|| format!("create {} (it must not exist)", cf.display()))?;
        writeln!(f, "{commitment}")?;
        f.sync_all()?;
    }
    println!("secret key written to: {}", out.display());
    println!("key:    ed25519:{}", panpak_core::hex(vk.as_bytes()));
    println!(
        "fingerprint (TOFU, first 16 hex): {}",
        panpak_core::fingerprint(&vk)
    );
    println!(
        "recovery commitment written to: {} ({commitment})",
        cf.display()
    );
    println!();
    println!("RECOVERY PHRASE: write these 24 words on paper and keep them away from this computer. They are shown once and are not kept.");
    println!("They are what takes your apps back if the signing key is ever stolen or lost; anyone who has them can do that, so they are as secret as the key.");
    println!();
    println!("Panpak recovery phrase: this is not a wallet seed. Keep it on paper, offline; Panpak asks for it only when you run `panpak pack --recover`.");
    for line in panpak_core::trust::phrase_of(&rec).chunks(6) {
        println!("    {}", line.join(" "));
    }
    println!();
    Ok(())
}

/// Make a new key in `out` (O_EXCL, 0600 from the start: never overwrites, never world-readable). Returns the public key and the fingerprint.
fn create_secret_file(out: &Path) -> Result<(ed25519_dalek::VerifyingKey, String)> {
    use ed25519_dalek::SigningKey;
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut panpak = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut panpak)?;
    let sk = SigningKey::from_bytes(&panpak);
    let vk = sk.verifying_key();
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(out)
        .with_context(|| format!("create secret file {} (it must not exist)", out.display()))?;
    writeln!(f, "{}", panpak_core::hex(&panpak))?;
    f.sync_all()?;
    let fp = panpak_core::fingerprint(&vk);
    Ok((vk, fp))
}

/// Where the key of the person who builds is kept when no other is given: `$XDG_CONFIG_HOME/panpak/secret.key`.
fn default_secret_path() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("no config folder (set XDG_CONFIG_HOME or HOME)")?
        .join("panpak")
        .join("secret.key"))
}

/// The key that signs: `--secret-file`, `PANPAK_SECRET_FILE`, or the personal key of this account. A key is never made here: without one, the error names the command that makes it.
fn load_personal_secret(flag: Option<&str>) -> Result<(String, PathBuf)> {
    let explicit = flag.map(PathBuf::from).or_else(|| {
        std::env::var_os("PANPAK_SECRET_FILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    let path = match explicit {
        Some(p) => p,
        None => {
            let p = default_secret_path()?;
            ensure_code!(p.exists(), ErrorCode::E1000, "there is no signing key: make yours with `panpak key new` (it makes the key, the recovery commitment and the 24 words that take the app back if the key is lost), or give another with --secret-file; a key is never made by itself");
            p
        }
    };
    Ok((panpak_core::read_secret_file(&path)?, path))
}

/// Where the 24 words of the recovery key come from.
enum Recover {
    /// The person types them (`phrase::ask`).
    Terminal,
    /// A file, for a script.
    File(String),
}

/// What the package says about trust, for the key in `secret_path`: the recovery commitment (from `--recovery` or the file `<key>.recovery` that `key new` made), and the
/// succession to carry, if one is asked for.
fn trust_args(secret_path: &Path, recovery: Option<&str>, change: Change) -> Result<TrustArgs> {
    // The commitment: `--recovery`, else `PANPAK_RECOVERY` (like `PANPAK_SECRET_FILE`: for a script or a CI that signs with a key it holds), else the file that `key new` wrote.
    let from_env = std::env::var("PANPAK_RECOVERY")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let given = recovery.map(str::to_string).or(from_env);
    let recovery_given = given.is_some();
    let recovery = match given {
        Some(r) => r.trim().to_string(),
        None => {
            let mut f = secret_path.as_os_str().to_owned();
            f.push(".recovery");
            let f = PathBuf::from(f);
            fs::read_to_string(&f).map(|t| t.trim().to_string()).map_err(|_| {
                coded(ErrorCode::E1000, format!("{} has no recovery commitment ({} is missing): make your keys with `panpak key new`, or give --recovery blake3:<hash of your recovery key>", secret_path.display(), f.display()))
            })?
        }
    };
    panpak_core::trust::parse_commitment(&recovery)
        .map_err(|e| coded(ErrorCode::E1000, format!("the recovery commitment: {e}")))?;
    // The chain kept beside the key; for a succession from another key file, the chain kept beside that one when this one has none yet.
    Ok(TrustArgs {
        recovery,
        recovery_given,
        chain_file: Some(chain_beside(secret_path)),
        ..change.args()?
    })
}

fn chain_beside(secret: &Path) -> PathBuf {
    let mut f = secret.as_os_str().to_owned();
    f.push(".chain");
    PathBuf::from(f)
}

/// The change of key that is asked for: at most one way.
#[derive(Default)]
struct Change {
    /// `--rotate-from-file`.
    file: Option<String>,
    /// `--rotate-from-command`, and the key that it signs with (`--rotate-from-key`).
    command: Option<String>,
    key: Option<String>,
    recover: Option<Recover>,
}

impl Change {
    fn args(self) -> Result<TrustArgs> {
        let ways = [
            self.file.is_some(),
            self.command.is_some(),
            self.recover.is_some(),
        ];
        ensure_code!(
            ways.iter().filter(|w| **w).count() <= 1,
            ErrorCode::E5002,
            "--rotate-from-file, --rotate-from-command and --recover are ways to make a succession: give one"
        );
        ensure_code!(
            self.command.is_some() == self.key.is_some(),
            ErrorCode::E5002,
            "--rotate-from-command <command> and --rotate-from-key ed25519:<the key before, which the command signs with> go together"
        );
        let chain_file_old = self.file.as_deref().map(|f| chain_beside(Path::new(f)));
        let rotation = match (self.file, self.command.zip(self.key), self.recover) {
            (Some(f), ..) => Some(Rotation::Root(panpak_core::read_secret_file(Path::new(
                &f,
            ))?)),
            (_, Some((command, key)), _) => Some(Rotation::Command { command, key }),
            (.., Some(Recover::Terminal)) => {
                Some(Rotation::Recovery(panpak_core::hex(&phrase::ask()?)))
            }
            (.., Some(Recover::File(f))) => {
                // The name is not repeated: it may be a mistyped word.
                let text =
                    fs::read_to_string(&f).context("read the file given to --recover-with")?;
                Some(Rotation::Recovery(panpak_core::hex(
                    &panpak_core::trust::secret_of(&text)?,
                )))
            }
            _ => None,
        };
        Ok(TrustArgs {
            rotation,
            chain_file_old,
            ..Default::default()
        })
    }
}

/// Secret from `--secret-file` or, if absent, `PANPAK_SECRET_FILE` (a path,
/// never the key itself).
fn load_secret(flag: Option<&str>) -> Result<String> {
    let path = match (flag, std::env::var_os("PANPAK_SECRET_FILE")) {
        (Some(f), _) => PathBuf::from(f),
        (None, Some(v)) if !v.is_empty() => PathBuf::from(v),
        _ => bail_code!(
            ErrorCode::E5002,
            "--secret-file <f> or PANPAK_SECRET_FILE required\n{usage}",
            usage = usage()
        ),
    };
    panpak_core::read_secret_file(&path)
}

struct PayloadEntry {
    entry: Entry,
    /// The content is the one of this path in the files of the package (`files::Files`).
    in_tree: bool,
    embedded: Option<&'static str>, // In-memory content (license texts) instead of a file.
    data: Option<Vec<u8>>,          // In-memory content that replaces the file (a normalized icon).
}

/// License texts embedded in every package under `.panpak/licenses/` and
/// shown by `panpak licenses`: the stub is redistributed inside third-party
/// packages, so its notice and dependency licenses travel with it.
const LICENSE_FILES: [(&str, &str); 5] = [
    ("NOTICE", include_str!("../../NOTICE")),
    ("LICENSE-MIT", include_str!("../../LICENSE-MIT")),
    ("LICENSE-APACHE", include_str!("../../LICENSE-APACHE")),
    (
        "THIRD-PARTY-LICENSES",
        include_str!("../../THIRD-PARTY-LICENSES"),
    ),
    (
        "TOOLCHAIN-LICENSES",
        include_str!("../../TOOLCHAIN-LICENSES"),
    ),
];

/// Add `.panpak/licenses/*` to the payload. The `.panpak` top level is
/// reserved: a tree that already uses it is refused, except for the folder of the Wayland family that `panpak build` fills (PANPAK-FORMAT.md
/// §7.7, checked by `check_reserved_folders`).
fn add_license_entries(payload: &mut Vec<PayloadEntry>) -> Result<()> {
    let top = Path::new(panpak_core::RESERVED_TOP);
    ensure!(
        !payload.iter().any(|p| p.entry.path.starts_with(top)
            && p.entry.path != top
            && !panpak_core::abi::in_reserved(&p.entry.path)),
        "the top-level path {} is reserved for embedded licenses: rename it in the tree",
        panpak_core::RESERVED_TOP
    );
    // The folder itself, when the input has it (for `.panpak/wayland/`), must be a folder; it gets the mode pack gives it.
    ensure!(
        payload
            .iter()
            .filter(|p| p.entry.path == top)
            .all(|p| matches!(p.entry.kind, Kind::Dir)),
        "the top-level path {} is reserved for embedded licenses: rename it in the tree",
        panpak_core::RESERVED_TOP
    );
    let mut has_top = false;
    for p in payload.iter_mut().filter(|p| p.entry.path == top) {
        p.entry.mode = 0o755;
        has_top = true;
    }
    for dir in [panpak_core::RESERVED_TOP, panpak_core::LICENSES_DIR] {
        if dir == panpak_core::RESERVED_TOP && has_top {
            continue;
        }
        payload.push(PayloadEntry {
            entry: Entry {
                path: PathBuf::from(dir),
                mode: 0o755,
                kind: Kind::Dir,
                info: Default::default(),
            },
            in_tree: false,
            embedded: None,
            data: None,
        });
    }
    for (name, text) in LICENSE_FILES {
        payload.push(PayloadEntry {
            entry: Entry {
                path: Path::new(panpak_core::LICENSES_DIR).join(name),
                mode: 0o644,
                kind: Kind::File { chunks: Vec::new() },
                info: Default::default(),
            },
            in_tree: false,
            embedded: Some(text),
            data: None,
        });
    }
    // Same deterministic order as `payload_of`.
    payload.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
    Ok(())
}

/// Every name below the folder `root`, in the order of the paths.
pub(crate) fn list_folder(root: &Path) -> Result<Vec<(PathBuf, u32, files::Name)>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let abs = root.join(&rel);
        let meta = fs::symlink_metadata(&abs).with_context(|| format!("stat {}", abs.display()))?;
        let mode = meta.permissions().mode();
        if meta.is_dir() {
            for e in fs::read_dir(&abs)? {
                stack.push(rel.join(e?.file_name()));
            }
            if !rel.as_os_str().is_empty() {
                out.push((rel, mode, files::Name::Dir));
            }
        } else if meta.file_type().is_symlink() {
            let t = fs::read_link(&abs)?;
            let t = t.to_str().context("non-UTF-8 symlink target")?.to_string();
            out.push((rel, mode, files::Name::Link(t)));
        } else if meta.is_file() {
            out.push((rel, mode, files::Name::File));
        } else {
            out.push((rel, mode, files::Name::Other));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// The payload of a package: every name of `files`, in the order of the paths (a reproducible index).
fn payload_of(files: &dyn files::Files) -> Result<Vec<PayloadEntry>> {
    let mut out = Vec::new();
    let mut list = panpak_core::listfs::List::default();
    for (rel, mode, name) in files.list()? {
        let rel_s = rel.to_str().context("non-UTF-8 path in tree")?;
        if rel_s == "panpak.toml" {
            continue; // Pack input, not payload: the signed manifest is outside the tree.
        }
        let path = panpak_core::safe_path(rel_s)?;
        ensure!(mode & 0o6000 == 0, "setuid/setgid not allowed: {}", rel_s);
        use panpak_core::listfs::Node;
        let (kind, node) = match name {
            files::Name::Dir => (Kind::Dir, Node::Dir),
            files::Name::File => (Kind::File { chunks: Vec::new() }, Node::File),
            files::Name::Other => bail!("unsupported file type: {rel_s}"),
            files::Name::Link(t) => {
                ensure!(
                    !panpak_core::link_escapes(&path, &t),
                    "the link {rel_s} points to {t:?}, outside the package, and the runtime refuses such a link: replace it with a copy of the file or with a relative link inside the tree (for example `ln -sfn ../lib/x {rel_s}`), or delete it"
                );
                (Kind::Link(t.clone()), Node::Link(t))
            }
        };
        list.add(&path, node)?;
        out.push(PayloadEntry {
            in_tree: matches!(kind, Kind::File { .. }),
            entry: Entry {
                path,
                mode: mode & 0o777,
                kind,
                info: Default::default(),
            },
            embedded: None,
            data: None,
        });
    }
    // Each link again, as the kernel follows it below the root: two links that are each inside can lead out together
    // (`x/b -> ..` and `x/a -> b/../y`), and the runtime refuses such a package (PANPAK-FORMAT.md §5 point 6).
    for p in &out {
        if let Kind::Link(t) = &p.entry.kind {
            let rel_s = p.entry.path.display();
            // `.farm` is added to the root of every tree at install, and leads out of it: a link through it leads out too.
            let through_farm = || {
                list.first_missing(&p.entry.path)
                    .ok()
                    .flatten()
                    .is_some_and(|m| m == Path::new(panpak_core::libpath::FARM_LINK))
            };
            match list.link_leaves(&p.entry.path) {
                Ok(false) if !through_farm() => {}
                Ok(_) => bail!(
                    "the link {rel_s} points to {t:?}, outside the package, and the runtime refuses such a link: replace it with a copy of the file or with a relative link inside the tree (for example `ln -sfn ../lib/x {rel_s}`), or delete it"
                ),
                Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                    bail!("the link {rel_s} is part of a loop of links (or of a chain of more than 40): the runtime refuses it; replace it with a relative link to a file, or delete it")
                }
                Err(e) => return Err(anyhow::Error::new(e).context(format!("follow the link {rel_s}"))),
            }
        }
    }
    Ok(out)
}

/// The library path of the app is valid only for its own programs because each folder with a program has a link to the root
/// of the tree (`panpak_core::libpath`). A package with a program and a folder without the link is refused, with the commands
/// that make it. `.farm` and `.complete` in the root are kept by the runtime.
fn check_library_path_links(
    app_id: &str,
    payload: &[PayloadEntry],
    facts: &HashMap<PathBuf, files::Facts>,
) -> Result<()> {
    ensure!(
        !payload.iter().any(|p| p.entry.path == Path::new(panpak_core::libpath::FARM_LINK)),
        "`{}` in the root of the tree is kept by the runtime (the link to the farm of the app): rename it",
        panpak_core::libpath::FARM_LINK
    );
    ensure!(
        !payload.iter().any(|p| p.entry.path == Path::new(".complete")),
        "`.complete` in the root of the tree is kept by the runtime (its mark of a complete tree): rename it"
    );
    let dirs: std::collections::BTreeSet<PathBuf> = payload
        .iter()
        .filter(|p| p.in_tree && facts.get(&p.entry.path).is_some_and(|f| f.is_program))
        .map(|p| p.entry.path.parent().unwrap_or(Path::new("")).to_path_buf())
        .collect();
    let have = |path: &Path| -> Option<String> {
        payload
            .iter()
            .find(|p| p.entry.path == path)
            .and_then(|p| match &p.entry.kind {
                Kind::Link(t) => Some(t.clone()),
                _ => None,
            })
    };
    let missing = panpak_core::libpath::missing_links(app_id, &dirs, &have);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(panpak_core::libpath::missing_error(&missing))
    }
}

/// The release that a new package follows: where its revision starts and what its history lists.
#[derive(Clone, Copy)]
pub enum Previous<'a> {
    /// No earlier package: the revision is the one the input gives, or 1.
    None,
    /// A package file (`pack --previous`).
    File(&'a Path),
    /// The installed version of the same app, when it was made with this key (`convert` and `build`, which are run by the person who installs).
    Installed,
}

/// What `pack` needs of the earlier release of the same channel.
struct Prev {
    revision: u64,
    floor: u64,
    security: u64,
    channel: String,
    signed: [u8; 32],
    history: Option<Vec<panpak_core::release::Entry>>,
    /// The files of that release, to make patches from (none when they cannot be read).
    files: Option<PrevFiles>,
}

/// Where the content of the files of the earlier release is read from.
enum PrevSource {
    /// The package file (`pack --previous`): the chunks are decoded.
    Package(File),
    /// The tree of the installed version, read below its root whatever its links are (`treefs`).
    Tree(panpak_core::treefs::Tree),
}

/// The files of the earlier release, for patches: every file is read and checked against the chunk hashes of that release's index.
struct PrevFiles {
    source: PrevSource,
    chunks: Vec<Chunk>,
    ids: HashMap<PathBuf, Vec<u32>>,
    hashes: std::collections::HashSet<[u8; 32]>,
}

impl PrevFiles {
    fn new(source: PrevSource, raw_index: &[u8]) -> Option<Self> {
        let (chunks, entries) = panpak_core::parse_index(raw_index).ok()?;
        let hashes = chunks.iter().map(|c| c.hash).collect();
        let ids = entries
            .into_iter()
            .filter_map(|e| {
                if let Kind::File { chunks } = e.kind {
                    Some((e.path, chunks))
                } else {
                    None
                }
            })
            .collect();
        Some(Self {
            source,
            chunks,
            ids,
            hashes,
        })
    }

    /// The bytes of the file at `path` in the earlier release, or `None` when it is not a file there or does not match its chunks.
    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        use std::os::unix::fs::FileExt;
        let ids = self.ids.get(path)?;
        let mut out = Vec::new();
        let tree_file = match &self.source {
            // Below the root of the tree, whatever its links are (`treefs`), never through a link at its last name.
            PrevSource::Tree(tree) => Some(tree.open_regular_nofollow(path).ok()?),
            PrevSource::Package(_) => None,
        };
        let mut dec = panpak_core::ChunkDecoder::new().ok()?;
        let mut raw = Vec::new();
        let mut at = 0u64;
        for &id in ids {
            let c = self.chunks.get(id as usize)?;
            match (&self.source, tree_file.as_ref()) {
                (PrevSource::Package(f), _) => {
                    let mut comp = vec![0u8; c.comp as usize];
                    f.read_exact_at(&mut comp, c.off).ok()?;
                    dec.decode(&comp, c.raw as u64, &mut raw).ok()?;
                }
                (PrevSource::Tree(_), Some(f)) => {
                    raw.resize(c.raw as usize, 0);
                    f.read_exact_at(&mut raw, at).ok()?;
                    at += c.raw as u64;
                }
                _ => return None,
            }
            panpak_core::verify_chunk(c, &raw).ok()?;
            out.extend_from_slice(&raw);
        }
        Some(out)
    }
}

/// The earlier release, verified, from a package file.
fn previous_from_file(path: &Path, app_id: &str) -> Result<Prev> {
    let mut f = File::open(path).with_context(|| format!("open --previous {}", path.display()))?;
    let ft = panpak_core::read_footer(&mut f)?;
    let (man, raw_index) =
        panpak_core::verify(&mut f, &ft).context("--previous is not a good package")?;
    ensure!(
        man.app.id == app_id,
        "--previous is the package of {}, not of {app_id}",
        man.app.id
    );
    let rel = man
        .release
        .as_ref()
        .context("--previous has no [release]")?;
    let manifest = panpak_core::read_at(&mut f, ft.man_off, ft.man_len)?;
    Ok(Prev {
        revision: rel.revision,
        floor: rel.floor,
        security: rel.security,
        channel: rel.channel.clone(),
        signed: panpak_core::release::signed_hash(ft.version, ft.flags, &ft.root, &manifest),
        history: panpak_core::release::read_package_history(&mut f, &raw_index, rel)?,
        files: PrevFiles::new(PrevSource::Package(f.try_clone()?), &raw_index),
    })
}

/// What an earlier package of the app says of its keys (`--previous`).
fn trust_of_package(path: &Path, app_id: &str) -> Result<Option<panpak_core::trust::Trust>> {
    let mut f = File::open(path).with_context(|| format!("open --previous {}", path.display()))?;
    let ft = panpak_core::read_footer(&mut f)?;
    let (man, _) = panpak_core::verify(&mut f, &ft).context("--previous is not a good package")?;
    Ok(man.trust.filter(|_| man.app.id == app_id))
}

/// The same of the installed version of the app, for `build` and `convert`.
fn trust_of_installed(app_id: &str) -> Option<panpak_core::trust::Trust> {
    let current = store_dir().ok()?.join("apps").join(app_id).join("current");
    let rec = panpak_core::durable::resolve_link(&current).ok()?;
    let man = panpak_core::record::open_verified(&rec).ok()?.manifest;
    man.trust.filter(|_| man.app.id == app_id)
}

/// What to say when the package may leave behind an app that missed a change of key: a step of the earlier package (`before`) is not in it, or only the new step is. Not an error:
/// at the first change of key it is normal.
fn lost_steps_warning(
    trust: &TrustArgs,
    before: Option<&panpak_core::trust::Trust>,
    installed: bool,
    man: &panpak_core::Manifest,
) -> Option<String> {
    let now = man.trust.as_ref()?;
    let id = &man.app.id;
    let rotated = trust.rotation.is_some();
    let Some(b) = before else {
        let later = man.release.as_ref().is_some_and(|r| r.revision > 1);
        return if rotated {
            only_the_new_step(id, now, false)
        } else {
            (trust.command.is_some() && later).then(|| format!("with --sign-command the changes of the key of {id} come from the last package that you published: give it with --previous. If the key never changed, nothing is missing"))
        };
    };
    // `build` has no `--previous`.
    let (which, give) = if installed {
        ("the installed version", "")
    } else {
        (
            "the package given with --previous",
            ". Give the last package that you published",
        )
    };
    let pin = panpak_core::trust::Pin {
        root: b.root.join(" "),
        recovery: b.recovery.clone(),
    };
    if panpak_core::trust::follow(id, &pin, now).is_err() {
        // The same key, or a change that starts from it: only the commitment is wrong. Never "use the one of that package": it may be of a thief of the signing key.
        let key_is_right = b.root == now.root
            || (now.chain.last()).is_some_and(|s| s.by == "root" && b.root.contains(&s.from));
        return Some(if key_is_right {
            format!("an app that has {which} will refuse this one (PANPAK-E1005): the recovery commitment is another, and only the 24 words can change it. Compare {}, the one of that version, with the one of your own 24 words: only if it is the same, give it with --recovery or in PANPAK_RECOVERY{give}", b.recovery)
        } else {
            format!("an app that has {which} will refuse this one (PANPAK-E1005): that version is signed with another key ({}), and no change of key leads from it to yours{give}", b.root.join(" "))
        });
    }
    if panpak_core::trust::leaves_behind(id, b, now) {
        return Some(format!("changes of the key of {id} in {which} are not in this one: an app that still has an older key will refuse this update (PANPAK-E1005){give}"));
    }
    if rotated && now.chain.len() == 1 && b.chain.is_empty() {
        return only_the_new_step(id, now, true);
    }
    None
}

/// The package carries the change of key made now, and no other. `shown`: the package of before is there, and has no change.
fn only_the_new_step(id: &str, now: &panpak_core::trust::Trust, shown: bool) -> Option<String> {
    let [step] = &now.chain[..] else { return None };
    let by_recovery = step.by == "recovery";
    let earlier = if by_recovery {
        format!("If the 24 words of {id} were used before")
    } else {
        format!("If the key of {id} was changed before")
    };
    let what = if shown {
        "The package given with --previous shows no change before this one"
    } else {
        "Give the last package that you published with --previous"
    };
    // With no package before, nothing says which commitment the apps have.
    let same = if by_recovery || shown {
        String::new()
    } else {
        format!(". The recovery commitment ({}) has to be the one of the packages that you published, or every app refuses this one", now.recovery)
    };
    Some(format!("this package carries only the new change of key. {earlier}, an app that was not updated in between will refuse this update and the next ones (PANPAK-E1005). {what}. If this is the first change, nothing is missing{same}"))
}

/// The earlier release from the installed version of the app, if there is one and it carries the key that signs now.
fn previous_from_installed(app_id: &str, key: &str) -> Option<Prev> {
    let store = store_dir().ok()?;
    let rec = panpak_core::durable::resolve_link(&store.join("apps").join(app_id).join("current"))
        .ok()?;
    let o = panpak_core::record::open_verified(&rec).ok()?;
    if o.manifest.app.id != app_id || o.manifest.trust.as_ref()?.root.first()?.trim() != key.trim()
    {
        return None;
    }
    let rel = o.manifest.release.as_ref()?;
    let tree = store.join("trees").join(panpak_core::hex(&o.footer.root));
    Some(Prev {
        revision: rel.revision,
        floor: rel.floor,
        security: rel.security,
        channel: rel.channel.clone(),
        signed: panpak_core::record::signed_hash_of(&rec).ok()?,
        history: panpak_core::release::read_tree_history(&tree, rel).ok()?,
        files: PrevFiles::new(
            PrevSource::Tree(panpak_core::treefs::Tree::open(&tree).ok()?),
            &o.raw_index,
        ),
    })
}

/// The app pins the key `root` of the package of `man` from now on. After a step of the recovery key the floor starts again from this version: the one before may be of
/// a thief.
fn take_key(
    st: &mut panpak_core::trust::State,
    root: &str,
    recovery: &str,
    recovered: bool,
    man: &panpak_core::Manifest,
) {
    // A step of the recovery key may keep the key: `pin` is the first of the two while a key is replaced.
    if st.roots.first().is_some_and(|r| r.trim() != root.trim()) {
        st.key_changed = panpak_core::bgstate::now();
    }
    st.roots = vec![root.to_string()];
    st.recovery = Some(recovery.to_string());
    // The domain confirmed the key of before.
    st.confirmed = None;
    if let (true, Some(rel)) = (recovered, &man.release) {
        (st.floor, st.seen_revision, st.waived_floor) = (rel.floor, rel.revision, 0);
        st.floor_version = (rel.floor == rel.revision && !panpak_core::version_is_made(man))
            .then(|| remove::clean(&man.app.version));
    }
}

fn tell_new_key(man: &panpak_core::Manifest, new_commitment: bool) {
    eprintln!("panpak: {}", new_key_text(man, new_commitment));
}

fn new_key_text(man: &panpak_core::Manifest, new_commitment: bool) -> String {
    let msg = if new_commitment {
        panpak_core::messages::KEY_RECOVERED
    } else {
        panpak_core::messages::KEY_CHANGED
    };
    panpak_core::i18n::fill(
        &panpak_core::i18n::tr(msg),
        &[("name", man.app.name.clone())],
    )
}

/// End a change of the key that was stopped half way (PANPAK-FORMAT.md section 6.6): the trust record names the old key and the new one, so that a start works at any
/// point of the change, and neither may stay for longer than that. The installed version decides: signed by the new key, with a succession that leads to it from the
/// old one, the change is completed; signed by the old one with nothing staged, the new key never entered and goes away. With an installed version that cannot be
/// read nobody knows which key counts: an error, with the way out. In any other case nothing is changed. The caller holds the lock of the app. Returns what the person has to be
/// told: the name of the app and the text. `changed`: as in `record::cannot_read`.
pub(crate) fn finish_key_change(
    app_id: &str,
    appdir: &Path,
    changed: bool,
) -> Result<Option<(String, String)>> {
    // A record that is damaged, of a newer panpak or not given now is not touched: the command that needs it says so.
    let Ok(Some(st)) = panpak_core::trust::read_known(appdir) else {
        return Ok(None);
    };
    let (Some(pin), [old, new]) = (st.pin(), st.roots.as_slice()) else {
        return Ok(None);
    };
    use panpak_core::record::{cannot_read, look, Look};
    let current = match panpak_core::durable::resolve_link(&appdir.join("current")) {
        Ok(c) => look(&c),
        Err(_) => Look::Missing,
    };
    let current = match current {
        Look::Readable(o) => o,
        // Another panpak, or another moment, can read it.
        other @ (Look::Newer(_) | Look::NotRead(_)) => return Err(cannot_read(other, app_id, changed)),
        Look::Missing | Look::Damaged(_) => bail_code!(
            ErrorCode::E1004,
            "a change of the author's key of {app_id} was stopped half way, and the installed version is damaged, so Panpak cannot tell which key counts{}. To go on, remove the app with `panpak remove {app_id}`, {}",
            panpak_core::record::unchanged(changed),
            panpak_core::trust::REMOVE_AND_TRUST_AGAIN
        ),
    };
    let man = &current.manifest;
    let trust = panpak_core::trust::require(man)?;
    let Some(key) = trust.root.first().map(|k| k.trim()) else {
        return Ok(None);
    };
    // The succession first: a step of the recovery key may keep the key and change only the commitment.
    let steps = panpak_core::trust::follow_steps(app_id, &pin, trust).ok();
    if let Some((_, recovered)) = steps.filter(|(n, _)| *n > 0 && key == new.trim()) {
        let mut done = st.clone();
        take_key(&mut done, key, &trust.recovery, recovered, man);
        panpak_core::trust::write(appdir, &done)?;
        // The floor of a thief went away with the key: so does what the person chose for the protected mode that it made.
        protected::mode_ended(appdir, man, false);
        let text = new_key_text(man, trust.recovery != pin.recovery);
        return Ok(Some((man.app.name.clone(), text)));
    } else if key == old.trim() && panpak_core::pending::staged_record(appdir).is_none() {
        let mut done = st.clone();
        done.roots = vec![old.clone()];
        panpak_core::trust::write(appdir, &done)?;
    }
    Ok(None)
}

/// `finish_key_change` of a command, which tells the person on the standard error.
pub(crate) fn say_finished_key_change(app_id: &str, appdir: &Path) -> Result<()> {
    if let Some((_, text)) = finish_key_change(app_id, appdir, false)? {
        eprintln!("panpak: {text}");
    }
    Ok(())
}

/// The root and the recovery commitment that an installed app pins, from its trust record.
fn pinned(appdir: &Path) -> Result<panpak_core::trust::Pin> {
    let st = panpak_core::trust::read_pinned(appdir)
        .map_err(panpak_core::of_this_computer)?
        .context("app not installed")?;
    st.pin().context(
        "the trust record of the app has no key or no recovery commitment: install the app again",
    )
}

/// What a package says about trust beside the signing key: the recovery commitment (from the first package on), a succession to carry, and an external signer.
#[derive(Default)]
pub struct TrustArgs {
    /// `blake3:<hash of the recovery public key>`.
    pub recovery: String,
    /// The author gave it, so it is not only the one that `key new` left beside the key.
    pub recovery_given: bool,
    /// A succession that leads from an older key to this one, to carry in the package.
    pub rotation: Option<Rotation>,
    /// `--sign-command`: a command that gets the bytes to sign on its standard input and writes the 64 bytes of the signature; the key it signs with.
    pub command: Option<(String, String)>,
    /// The file beside the key where its successions are kept (`<key>.chain`), and the one beside the key a succession starts from, read when the first has none.
    pub chain_file: Option<PathBuf>,
    pub chain_file_old: Option<PathBuf>,
}

/// Who authorizes the new root in a succession: the old root (its secret, hex) or the recovery key (its secret, hex: the phrase, decoded).
pub enum Rotation {
    Root(String),
    Recovery(String),
    /// The old root is in a token or in another program: the command that signs with it, and the key.
    Command {
        command: String,
        key: String,
    },
}

/// A domain as an author writes it, in the form that goes into the package: NFC, lowercase, NFC again (lowercasing can undo the first), then the labels that have other
/// characters than ASCII as Punycode. Not NFKC: a fullwidth letter is another character, and it ends as `xn--`, which is how a reader sees that it is not plain.
fn normalized_domain(d: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let nfc: String = d
        .trim()
        .nfc()
        .collect::<String>()
        .to_lowercase()
        .nfc()
        .collect();
    panpak_core::domain::ascii_form(&nfc)
}

/// The folders of the Wayland and glibc families (PANPAK-FORMAT.md §7.7): their members as regular files with their names, `libwayland-client.so.0`,
/// and the loader and `libc.so.6`, among them,
/// and nothing else (`PANPAK-E0013`).
fn check_reserved_folders(payload: &[PayloadEntry]) -> Result<()> {
    use panpak_core::abi::{
        is_carried_glibc_name, loader_name, GLIBC_DIR, WAYLAND_DIR, WAYLAND_FAMILY,
    };
    let wayland = |n: &str| WAYLAND_FAMILY.contains(&n);
    type Family<'a> = (&'a str, &'a str, &'a dyn Fn(&str) -> bool, Vec<&'a str>);
    let families: [Family; 2] = [
        (WAYLAND_DIR, "Wayland", &wayland, vec![WAYLAND_FAMILY[0]]),
        (
            GLIBC_DIR,
            "glibc",
            &is_carried_glibc_name,
            vec![loader_name(), "libc.so.6"],
        ),
    ];
    for (folder, family, is_member, required) in families {
        let dir = Path::new(folder);
        let mut found: Vec<&str> = Vec::new();
        for p in payload.iter().filter(|p| p.entry.path.starts_with(dir)) {
            let path = &p.entry.path;
            if path == dir {
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let member = path.parent() == Some(dir) && is_member(name);
            if !member || !matches!(p.entry.kind, Kind::File { .. }) {
                return Err(panpak_core::coded(
                    panpak_core::ErrorCode::E0013,
                    format!("{}: {folder}/ holds only the {family} libraries, as files with their names", path.display()),
                ));
            }
            found.push(name);
        }
        let has_dir = payload.iter().any(|p| p.entry.path.starts_with(dir));
        if let Some(missing) = required.iter().find(|n| has_dir && !found.contains(n)) {
            return Err(panpak_core::coded(
                panpak_core::ErrorCode::E0013,
                format!("{folder}/ has no {missing}"),
            ));
        }
    }
    Ok(())
}

/// The main programs of a package (PANPAK-FORMAT.md §7.2): the ones that its entry runs, read from the files of the payload (a start script, and the files
/// that are not ELF files it names, are read as text, never run).
fn main_programs_of(
    tree: &mut dyn files::Files,
    payload: &[PayloadEntry],
    elfs: &[panpak_core::modules::ElfFile],
    entry: &str,
) -> Vec<String> {
    let programs: Vec<String> = elfs
        .iter()
        .filter(|e| e.is_program)
        .map(|e| e.path.clone())
        .collect();
    let mut files: Vec<&str> = Vec::new();
    let mut links: HashMap<String, String> = HashMap::new();
    let mut by_path: HashMap<&str, &PayloadEntry> = HashMap::new();
    for p in payload {
        let Some(path) = p.entry.path.to_str() else {
            continue;
        };
        match &p.entry.kind {
            Kind::File { .. } => {
                files.push(path);
                by_path.insert(path, p);
            }
            Kind::Link(t) => {
                files.push(path);
                links.insert(path.to_string(), t.clone());
            }
            Kind::Dir => {}
        }
    }
    let mut read_text = |path: &str| -> Option<Vec<u8>> {
        let p = by_path.get(path)?;
        let mut head = match (&p.data, p.embedded, p.in_tree) {
            (Some(d), _, _) => d.clone(),
            (None, Some(e), _) => e.as_bytes().to_vec(),
            (None, None, true) => {
                // An ELF file is known by its first bytes and not read further.
                if tree.start_of(&p.entry.path, 4).ok()? == b"\x7fELF" {
                    return None;
                }
                tree.start_of(&p.entry.path, panpak_core::modules::MAX_SCRIPT)
                    .ok()?
            }
            _ => return None,
        };
        head.truncate(panpak_core::modules::MAX_SCRIPT);
        (!head.starts_with(b"\x7fELF")).then_some(head)
    };
    panpak_core::modules::main_programs(entry, &programs, &files, &links, &mut read_text)
}

#[allow(clippy::too_many_arguments)]
fn cmd_pack(
    dir: &Path,
    stub: &Path,
    secret: &str,
    trust: &TrustArgs,
    out: Option<&Path>,
    extra_icons: Vec<IconInput>,
    previous: Previous<'_>,
    level: i32,
    converted: bool,
) -> Result<PathBuf> {
    pack_files(
        &mut files::Folder(dir.to_path_buf()),
        stub,
        secret,
        trust,
        out,
        extra_icons,
        previous,
        level,
        converted,
    )
}

/// `cmd_pack` of files that may be in no folder.
#[allow(clippy::too_many_arguments)]
fn pack_files(
    tree: &mut dyn files::Files,
    stub: &Path,
    secret: &str,
    trust: &TrustArgs,
    out: Option<&Path>,
    extra_icons: Vec<IconInput>,
    previous: Previous<'_>,
    level: i32,
    converted: bool,
) -> Result<PathBuf> {
    // From here on, a file that was read to decide something has to hold the same when it is written.
    use files::Files as _;
    let tree = &mut files::Checked::new(tree);
    let input_toml = tree
        .start_of(Path::new("panpak.toml"), usize::MAX)
        .map_err(|e| anyhow::anyhow!("{}", e.root_cause()))
        .and_then(|b| Ok(String::from_utf8(b)?))
        .context("read <folder>/panpak.toml")?;
    // Strict schema in pack: future keys must not silently disappear.
    panpak_core::check_panpak_toml_schema(&input_toml)?;
    let mut man: Manifest = toml::from_str(&input_toml).context("invalid panpak.toml")?;
    // The pictures that the icon is made from are not the icons that the signed manifest names.
    let pictures = man.desktop.as_mut().and_then(|d| d.icons.take());
    let pictures = pictures.unwrap_or_default();
    panpak_core::icon_paths(&pictures, &[".png", ".svg", ".svgz"])?;
    panpak_core::validate_manifest(&man)?;
    ensure_code!(
        man.app.id != panpak_core::panpakapp::ID || panpak_core::panpakapp::asks_little(&man),
        ErrorCode::E5001,
        "[permissions]: the window of Panpak never has full access or the internet (PANPAK-FORMAT.md section 9.11)"
    );
    // Only `convert` writes `[origin]`: without the isolated view it is what lets a package start, without isolation and after the person allowed it
    // (PANPAK-FORMAT.md §7.9), so a package packed by hand may not say it was converted. It is no barrier against a modified tool: a signer that
    // writes it gets only what a converted AppImage gets.
    ensure_code!(
        converted || man.origin.is_none(),
        ErrorCode::E0007,
        "[origin] is written only by `panpak convert`: a package packed by hand cannot say that it was converted from an AppImage"
    );
    let entry_rel = panpak_core::safe_path(&man.app.entry).context("unsafe app.entry")?;
    // [permissions] coherence: ports without network=true refused (fail-closed
    // in pack, not at runtime); sockets with valid syntax (absolute or $VAR).
    if let Some(perm) = &man.permissions {
        let nets = perm.network.unwrap_or(false);
        ensure!(
            nets || perm
                .network_allow_tcp
                .as_ref()
                .map(|v| v.is_empty())
                .unwrap_or(true),
            "network_allow_tcp without network=true"
        );
        ensure!(
            nets || perm
                .network_bind_tcp
                .as_ref()
                .map(|v| v.is_empty())
                .unwrap_or(true),
            "network_bind_tcp without network=true"
        );
        for s in perm.sockets_allow.as_ref().unwrap_or(&Vec::new()) {
            ensure!(
                s.starts_with('/')
                    || s.starts_with("$XDG_RUNTIME_DIR")
                    || s.starts_with("${XDG_RUNTIME_DIR}")
                    || s.starts_with("$HOME")
                    || s.starts_with("${HOME}"),
                "sockets_allow must be absolute or $VAR: {s}"
            );
        }
    }
    // The key must already be valid here: fail in pack, not at runtime. It is the signing secret, or the public key of an external signer.
    let (sk, derived) = match &trust.command {
        Some((_, public)) => {
            panpak_core::parse_pubkey(public).context("--public-key")?;
            (None, public.clone())
        }
        None => {
            let sk = parse_secret(secret)?;
            let d = format!(
                "ed25519:{}",
                panpak_core::hex(sk.verifying_key().as_bytes())
            );
            (Some(sk), d)
        }
    };
    // The key of a package is `[trust].root`: an `[update].key` in the input is accepted (older inputs have it) when it is the signing key, and is not written.
    if let Some(u) = man.update.as_mut() {
        if let Some(k) = u.key.take() {
            ensure!(k == derived, "update.key must match the signing secret");
        }
    }
    // The author gives the domain; the rest of [trust] is made here.
    // A domain that the author writes with other characters is kept in the form that a browser shows and that the id is checked against (`xn--...`).
    let domain = man
        .trust
        .take()
        .and_then(|t| t.domain)
        .map(|d| normalized_domain(&d));
    // The chain: the successions kept beside the key that lead to this key, and the one asked for now.
    let beside = match &trust.chain_file {
        Some(f) => panpak_core::trust::read_chain(f, &man.app.id),
        None => Vec::new(),
    };
    let before = match &previous {
        Previous::File(p) => trust_of_package(p, &man.app.id)?,
        Previous::Installed => trust_of_installed(&man.app.id),
        Previous::None => None,
    };
    let earlier = |step: Option<&panpak_core::trust::Step>| {
        (before.as_ref()).map_or(&[][..], |b| panpak_core::trust::steps_of(b, &derived, step))
    };
    let mut chain;
    let mut keep_beside = None;
    if let Some(rot) = &trust.rotation {
        let new_vk = panpak_core::parse_pubkey(&derived)?;
        let new_rec = panpak_core::trust::parse_commitment(&trust.recovery)?;
        let id = &man.app.id;
        let key_of = |sk: &ed25519_dalek::SigningKey| {
            let k = panpak_core::hex(sk.verifying_key().as_bytes());
            format!("ed25519:{k}")
        };
        let by_recovery = matches!(rot, Rotation::Recovery(_));
        let from = match rot {
            Rotation::Root(h) | Rotation::Recovery(h) => key_of(&parse_secret(h)?),
            Rotation::Command { key, .. } => key.clone(),
        };
        ensure_code!(
            by_recovery || from != derived,
            ErrorCode::E5002,
            "the old key is the key that signs the package: nothing would change"
        );
        // Only the 24 words can change the commitment, so no app would follow a change with another one: no package is made. What the apps have is in the file beside the old
        // key, or in the package of before when the old key signed it. One of the two can be of before a recovery, so the author's word decides between them.
        if !by_recovery {
            let of_file = (trust.chain_file_old.as_ref())
                .and_then(|f| panpak_core::trust::commitment_beside(f, id, &from))
                .map(|c| (c, "the file of the changes beside the old key"));
            let of_package = (before.as_ref())
                .filter(|b| b.root.contains(&from))
                .map(|b| (b.recovery.clone(), "the package given with --previous"));
            let known: Vec<(String, &str)> = of_file.into_iter().chain(of_package).collect();
            let other = known.iter().find(|(c, _)| *c != trust.recovery);
            if let Some((expected, place)) = other {
                ensure_code!(known.iter().any(|(c, _)| *c == trust.recovery), ErrorCode::E5002, "a change of key keeps the recovery commitment, or no app takes the package: expected {expected}, from {place}, and this package would have {}. Compare the first with the one of your own 24 words: if it is the same, give it with --recovery; if it is not, {place} is of before you changed the words, or it is not yours: give the last package that you published", trust.recovery);
                // For the package it is said below, with the rest of what it shows.
                if known[0].0 == *expected {
                    eprintln!("panpak pack: WARNING: {place} has another recovery commitment, {expected}. This package has {}: it has to be the one of your own 24 words", trust.recovery);
                }
            }
            ensure_code!(trust.recovery_given || !known.is_empty(), ErrorCode::E5002, "a change of key keeps the recovery commitment, or no app takes the package: give it with --recovery (the one of the packages that you published, not the one that `key new` made with the new key)");
        }
        let sig = match rot {
            Rotation::Root(h) | Rotation::Recovery(h) => {
                let sk = parse_secret(h)?;
                panpak_core::trust::sign_step(&sk, id, by_recovery, &new_vk, &new_rec).to_bytes()
            }
            Rotation::Command { command, key } => {
                let old = panpak_core::parse_pubkey(key).context("--rotate-from-key")?;
                let msg =
                    panpak_core::trust::succession_message(id, false, &old, &new_vk, &new_rec);
                eprintln!("panpak pack: the old key signs the change of key ({key})");
                sign_with_command("--rotate-from-command", command, &msg, key)?
            }
        };
        let step = panpak_core::trust::Step {
            by: if by_recovery { "recovery" } else { "root" }.to_string(),
            from,
            to: derived.clone(),
            recovery: trust.recovery.clone(),
            sig: panpak_core::hex(&sig),
        };
        // The steps so far: beside this key, or beside the one that signs the step. The recovery key has no file beside it, and a new key neither, and a
        // file can be lost: then they are in the earlier package.
        let with = |kept: &[_]| panpak_core::trust::with_step(&man.app.id, kept, step.clone());
        chain = with(&beside);
        if let Some(o) = &trust.chain_file_old {
            let old = with(&panpak_core::trust::read_chain(o, &man.app.id));
            chain = panpak_core::trust::fuller(chain, old);
        }
        let of_package = with(earlier(Some(&step)));
        // The package before a recovery may be of a thief of the signing key, so any key may have signed it, and a step can be missing in it: the author has to look.
        if let (true, Some(b)) = (by_recovery, &before) {
            eprintln!("panpak pack: NOTE: the changes of key before this one are looked for in the package given with --previous, signed with {}: give the last package of {} that you made yourself", b.root.join(" "), man.app.id);
        }
        chain = panpak_core::trust::fuller(chain, of_package);
        // Kept beside the key, so that the next packages carry it without being asked. Only for a key in a file.
        keep_beside = trust.chain_file.as_ref();
    } else {
        chain = panpak_core::trust::steps_kept(
            &man.app.id,
            beside,
            earlier(None),
            &derived,
            &trust.recovery,
        );
    }
    // The newest steps stay when the chain is long.
    let keep = chain.len().saturating_sub(panpak_core::trust::MAX_CHAIN);
    if chain.drain(..keep).count() > 0 {
        eprintln!("panpak pack: NOTE: a package holds the {} newest changes of key: an app that still has an older key cannot take this update", panpak_core::trust::MAX_CHAIN);
    }
    let keep_beside = keep_beside.map(|f| (f, man.app.id.clone(), chain.clone()));
    // A chain ends at the commitment of its last step (a step of the root keeps the one before, so it is not the one `key new` made for this key): the packages after it name that one.
    let recovery = chain
        .last()
        .map_or_else(|| trust.recovery.clone(), |s| s.recovery.clone());
    man.trust = Some(panpak_core::trust::Trust {
        root: vec![derived.clone()],
        threshold: 1,
        recovery,
        domain,
        chain,
    });
    if let Some(w) = lost_steps_warning(
        trust,
        before.as_ref(),
        matches!(previous, Previous::Installed),
        &man,
    ) {
        eprintln!("panpak pack: WARNING: {w}");
    }
    // The table is checked as a reader checks it (the domain fits the id, the forms are right): a package that install refuses must not exist.
    panpak_core::trust::check(&man).context("[trust] of the package")?;

    let mut payload = payload_of(tree)?;
    check_reserved_folders(&payload)?;
    let mut facts = files::facts(
        tree,
        payload
            .iter()
            .filter(|p| p.in_tree)
            .map(|p| (p.entry.path.clone(), p.entry.mode))
            .collect(),
    )?;
    check_library_path_links(&man.app.id, &payload, &facts)?;
    add_license_entries(&mut payload)?;
    // The release: the numbers come from the input (or from the earlier package) and the history of the channel from the earlier package.
    // The history is a file of the tree, so it is made here, before the index is.
    let prev_files: Option<PrevFiles>;
    let release = {
        let input = man.release.take();
        let derived_key = derived.clone();
        let channel = input
            .as_ref()
            .map(|r| r.channel.clone())
            .unwrap_or_else(|| panpak_core::DEFAULT_CHANNEL.to_string());
        let prev = match previous {
            Previous::None => None,
            Previous::File(p) => Some(previous_from_file(p, &man.app.id)?),
            Previous::Installed => previous_from_installed(&man.app.id, &derived_key),
        };
        // Releases of another channel are another line: they do not continue each other.
        let mut prev = prev.filter(|p| p.channel == channel);
        prev_files = prev.as_mut().and_then(|p| p.files.take());
        let revision = match (&input, &prev) {
            (Some(i), Some(p)) => {
                ensure!(
                    i.revision > p.revision,
                    "[release].revision {} is not above the revision {} of the earlier package",
                    i.revision,
                    p.revision
                );
                i.revision
            }
            (Some(i), None) => i.revision,
            (None, Some(p)) => p.revision + 1,
            (None, None) => 1,
        };
        let history = match &prev {
            Some(p) => {
                let entries = panpak_core::release::extend_history(
                    p.history.as_deref(),
                    p.revision,
                    p.signed,
                )?;
                let text = panpak_core::release::encode_history(&entries);
                payload.push(PayloadEntry {
                    entry: Entry {
                        path: PathBuf::from(panpak_core::release::HISTORY_PATH),
                        mode: 0o644,
                        kind: Kind::File { chunks: Vec::new() },
                        info: Default::default(),
                    },
                    in_tree: false,
                    embedded: None,
                    data: Some(text.as_bytes().to_vec()),
                });
                payload.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
                Some(panpak_core::release::history_hash(text.as_bytes()))
            }
            None => None,
        };
        // The floor and the security number only grow from one release to the next.
        let floor = input
            .as_ref()
            .map_or(0, |i| i.floor)
            .max(prev.as_ref().map_or(0, |p| p.floor));
        let security = input
            .as_ref()
            .map_or(0, |i| i.security)
            .max(prev.as_ref().map_or(0, |p| p.security));
        panpak_core::Release {
            revision,
            floor,
            security,
            channel,
            history,
        }
    };
    man.release = Some(release);
    panpak_core::check_release(&man).context("[release] of the package")?;
    ensure!(
        payload
            .iter()
            .any(|p| p.entry.path == entry_rel && matches!(p.entry.kind, Kind::File { .. })),
        "app.entry not found as a file in tree: {}",
        man.app.entry
    );

    // The icons. The sources are the files that `desktop.icons` lists (regular files of the tree, read as such) and the
    // icons that the caller hands over in memory (`convert`). Each is cleaned and checked, and the package gets the
    // result as generated entries `.panpak/icons/<side>.png`, which is where the signed manifest points. Nothing is written
    // to the tree, and the files of the tree stay as they are.
    let mut sources: Vec<IconInput> = extra_icons;
    for icon in &pictures {
        let item = payload.iter().find(|p| p.entry.path == Path::new(icon));
        let item = item.filter(|p| p.in_tree);
        let item = item
            .with_context(|| format!("desktop.icons: {icon} is not a regular file of the tree"))?;
        let data = tree
            .start_of(&item.entry.path, panpak_icon::MAX_INPUT + 1)
            .and_then(icon_input)
            .with_context(|| format!("desktop.icons: {icon}"))?;
        sources.push(IconInput {
            label: icon.clone(),
            data,
        });
    }
    let (generated, said) = app_icon::choose(&man.app.name, sources);
    println!("{said}");
    if !generated.is_empty() {
        let mut paths = Vec::new();
        payload.push(PayloadEntry {
            entry: Entry {
                path: PathBuf::from(panpak_core::ICONS_DIR),
                mode: 0o755,
                kind: Kind::Dir,
                info: Default::default(),
            },
            in_tree: false,
            embedded: None,
            data: None,
        });
        for (side, data) in generated {
            let path = format!("{}/{side}.png", panpak_core::ICONS_DIR);
            payload.push(PayloadEntry {
                entry: Entry {
                    path: PathBuf::from(&path),
                    mode: 0o644,
                    kind: Kind::File { chunks: Vec::new() },
                    info: Default::default(),
                },
                in_tree: false,
                embedded: None,
                data: Some(data),
            });
            paths.push(path);
        }
        match &mut man.desktop {
            Some(d) => d.icons = Some(paths),
            None => {
                man.desktop = Some(panpak_core::Desktop {
                    schemes: None,
                    mime_types: None,
                    wm_class: None,
                    icons: Some(paths),
                })
            }
        }
        // Same deterministic order as `payload_of`.
        payload.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
    }

    // `[env]`: every path it names must be in the tree (the values themselves were checked when the manifest was read).
    if let Some(env) = &man.env {
        panpak_core::pkgenv::check(env)?;
        for (k, v) in env {
            for rel in panpak_core::pkgenv::paths_of(k, v)? {
                let rel = Path::new(&rel);
                ensure_code!(
                    payload
                        .iter()
                        .any(|p| p.entry.path == rel || p.entry.path.starts_with(rel)),
                    ErrorCode::E0007,
                    "invalid manifest field env.{k}: {} is not in the tree",
                    rel.display()
                );
            }
        }
    }
    // A shell script as the entry is code that nobody reviews; what such a wrapper usually does (pointing the toolkit at the tree) is what
    // `[env]` is for. Said for packages made here; a converted AppImage has its AppRun and says nothing.
    if man.origin.is_none() {
        let entry = payload
            .iter()
            .find(|p| p.in_tree && p.entry.path == Path::new(&man.app.entry));
        if let Some(head) = entry.and_then(|p| tree.start_of(&p.entry.path, 64).ok()) {
            let line = String::from_utf8_lossy(&head);
            let first = line.lines().next().unwrap_or("");
            if first.starts_with("#!")
                && [
                    "/sh", "/bash", "/dash", "/ash", "/zsh", "env sh", "env bash",
                ]
                .iter()
                .any(|i| first.contains(i))
            {
                eprintln!("panpak: WARNING: the entry {} is a shell script: use the [env] table to point the app at the files of its tree, and make the entry the program", man.app.entry);
            }
        }
    }

    // Spec §7: prefer_host + included glibc rejected by pack.
    if man
        .abi
        .as_ref()
        .is_some_and(|a| a.prefer_host.as_ref().is_some_and(|v| !v.is_empty()))
    {
        let has_libc = payload.iter().any(|p| {
            let s = p.entry.path.to_string_lossy();
            (s.starts_with("lib/") || s.starts_with("lib64/") || s.starts_with("usr/lib/"))
                && s.contains("libc.so")
        });
        ensure!(
            !has_libc,
            "prefer_host + bundled glibc: combination refused (spec §7)"
        );
    }

    // A program whose interpreter is `/t/.farm/loader` needs a runtime of level 2 (§6.1).
    let farm_loader;
    // The glibc family of the tree (§7.7): `prefer_host` cannot name one of its members, which come from one side together.
    let carries_glibc = payload
        .iter()
        .any(|p| p.entry.path.starts_with(panpak_core::abi::GLIBC_DIR));
    if carries_glibc {
        let prefer = man
            .abi
            .as_ref()
            .and_then(|a| a.prefer_host.clone())
            .unwrap_or_default();
        if let Some(n) = prefer.iter().find(|g| {
            panpak_core::abi::GLIBC_NAMES
                .iter()
                .any(|f| panpak_core::abi::glob_match(g, f) || panpak_core::abi::glob_match(f, g))
        }) {
            bail!("prefer_host names {n}, which is part of the glibc family that the package carries: the family is used whole, from the package or from the system. Remove {n} from prefer_host.");
        }
    }

    // needs: union of scanned DT_NEEDED + declared ones (spec §7).
    {
        let mut set: std::collections::BTreeSet<String> = man
            .abi
            .as_ref()
            .and_then(|a| a.needs.clone())
            .unwrap_or_default()
            .into_iter()
            .collect();
        // What each file is is read here, once, and signed with the index; the ELF files give their libraries.
        let mut elfs: Vec<panpak_core::modules::ElfFile> = Vec::new();
        // The programs whose interpreter is under `/t`, the tree in the isolated view (PANPAK-FORMAT.md §7.4), and that interpreter.
        let mut under_t: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        for p in payload.iter_mut() {
            if !p.in_tree || p.data.is_some() {
                continue;
            }
            let src = tree.shown(&p.entry.path);
            let f = facts.entry(p.entry.path.clone()).or_default();
            p.entry.info = f.info(&src)?;
            // The files of a family's folder are not libraries of the app (PANPAK-FORMAT.md §7.7).
            if p.entry.info.is_elf() && !panpak_core::abi::in_reserved(&p.entry.path) {
                let interp = std::mem::replace(&mut f.interp, Ok(None))
                    .with_context(|| format!("read {}", src.display()))?;
                if let Some(i) = interp.filter(|i| panpak_core::interp::in_tree(&i.path)) {
                    under_t.push((p.entry.path.clone(), i.path));
                }
                let needs = std::mem::replace(&mut f.needs, Ok(Vec::new()))
                    .with_context(|| format!("scan {}", src.display()))?;
                set.extend(needs.iter().cloned());
                elfs.push(panpak_core::modules::ElfFile {
                    path: p.entry.path.to_str().context("non-UTF-8 path")?.to_string(),
                    is_program: f.is_program,
                    needs,
                });
            }
        }
        // A program that names its interpreter under `/t` (the tree in the isolated view, PANPAK-FORMAT.md §7.4) whose interpreter is no file of the tree is said now.
        {
            let paths: std::collections::HashSet<&Path> =
                payload.iter().map(|p| p.entry.path.as_path()).collect();
            for (prog, i) in &under_t {
                let target: PathBuf = {
                    use std::os::unix::ffi::OsStringExt;
                    PathBuf::from(std::ffi::OsString::from_vec(
                        i[panpak_core::interp::TREE_LINK.len() + 1..].to_vec(),
                    ))
                };
                // `/t/.farm/loader` is the entry `loader` of the farm, which the runtime makes (§7).
                if i.as_slice() != panpak_core::abi::FARM_LOADER.as_bytes()
                    && !paths.contains(target.as_path())
                {
                    let shown: String = String::from_utf8_lossy(i)
                        .chars()
                        .map(|c| if c.is_control() { '?' } else { c })
                        .take(200)
                        .collect();
                    eprintln!("panpak pack: WARNING: {} names the interpreter {shown} and the tree has no such file: the program cannot start", prog.display());
                }
            }
        }
        farm_loader = under_t
            .iter()
            .any(|(_, i)| i.as_slice() == panpak_core::abi::FARM_LOADER.as_bytes());
        // The report of the modules: what the programs need, and what only modules need (PANPAK-FORMAT.md §7.2).
        let report_hash = if elfs.is_empty() {
            None
        } else {
            let entries: Vec<Entry> = payload.iter().map(|p| p.entry.clone()).collect();
            let bundled = panpak_core::abi::bundled_libs_from_entries(&entries);
            let main = main_programs_of(tree, &payload, &elfs, &man.app.entry);
            // Each name that would go into the report, checked here so that the error names the file and says why (PANPAK-FORMAT.md §7.2).
            for f in &elfs {
                let path = panpak_core::modules::escaped(&f.path);
                if !panpak_core::modules::holds(&f.path) {
                    bail!("{path}: the name has a control, bidirectional or line separator character, which the modules report cannot hold; rename the file");
                }
                if let Some(name) = f.needs.iter().find(|n| !panpak_core::modules::holds(n)) {
                    bail!(
                        "{path}: the library name {} inside this file has a control, bidirectional or line separator character, which the modules report cannot hold; rebuild the file or leave it out of the tree",
                        panpak_core::modules::escaped(name)
                    );
                }
            }
            let text = panpak_core::modules::make(&elfs, &bundled, &main).render();
            // A name that the reader refuses is refused here, not at the install (PANPAK-FORMAT.md §7.2).
            panpak_core::modules::Report::parse(&text)
                .context("the report of the modules cannot hold a path or a library name of the tree: rename the file")?;
            let hash = panpak_core::modules::hash(text.as_bytes());
            payload.push(PayloadEntry {
                entry: Entry {
                    path: PathBuf::from(panpak_core::modules::PATH),
                    mode: 0o644,
                    kind: Kind::File { chunks: Vec::new() },
                    info: Default::default(),
                },
                in_tree: false,
                embedded: None,
                data: Some(text.into_bytes()),
            });
            payload.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
            Some(hash)
        };
        if !set.is_empty() || report_hash.is_some() {
            let needs: Vec<String> = set.into_iter().collect();
            match &mut man.abi {
                Some(a) => {
                    a.needs = (!needs.is_empty()).then_some(needs);
                    a.modules = report_hash;
                }
                None => {
                    man.abi = Some(panpak_core::Abi {
                        needs: (!needs.is_empty()).then_some(needs),
                        prefer_host: None,
                        modules: report_hash,
                    })
                }
            }
        }
    }

    // The SBOM (PANPAK-FORMAT.md §7.3): the libraries that the tree carries, with their hashes, and what the package was made from. A file of the tree whose
    // hash the manifest signs; not critical.
    {
        ensure!(man.sbom.is_none(), "[sbom] is written by `panpak pack`");
        let mut libs = Vec::new();
        for p in payload.iter() {
            let hash = tree.hash_of(&p.entry.path);
            if let (true, Some(soname), Some(hash)) =
                (p.in_tree, p.entry.info.soname.as_ref(), hash)
            {
                libs.push(panpak_core::sbom::Lib {
                    path: p.entry.path.to_str().context("non-UTF-8 path")?.to_string(),
                    soname: soname.clone(),
                    blake3: panpak_core::hex(hash.as_bytes()),
                });
            }
        }
        let (text, coverage) = panpak_core::sbom::make(&panpak_core::sbom::Input {
            manifest: &man,
            libs,
        });
        ensure!(
            text.len() <= panpak_core::sbom::MAX_SBOM,
            "the SBOM is {} bytes, more than the {} that a reader takes",
            text.len(),
            panpak_core::sbom::MAX_SBOM
        );
        man.sbom = Some(panpak_core::Sbom {
            hash: panpak_core::sbom::hash(text.as_bytes()),
            coverage: coverage.to_string(),
        });
        payload.push(PayloadEntry {
            entry: Entry {
                path: PathBuf::from(panpak_core::sbom::PATH),
                mode: 0o644,
                kind: Kind::File { chunks: Vec::new() },
                info: Default::default(),
            },
            in_tree: false,
            embedded: None,
            data: Some(text.into_bytes()),
        });
        payload.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
    }

    // A Qt tree without the plugins that Qt loads with dlopen starts, and then looks or works wrong without a word: no dark mode,
    // no tray icon. Say so while the author can still fix it.
    for note in qt_plugin_notes(payload.iter().map(|p| p.entry.path.as_path())) {
        eprintln!("panpak: WARNING: {note}");
    }

    // A GTK or Qt app that asks for a user folder with write access may not need it: the dialog of the desktop gives it the files the user chooses.
    if let Some(note) = file_dialog_note(
        payload.iter().map(|p| p.entry.path.as_path()),
        man.permissions.as_ref(),
    ) {
        eprintln!("panpak: note: {note}");
    }

    // A graphical app whose window class is not declared: the desktop matches the window to `panpak.<id>.desktop` by the class, and without it the task
    // bar and the dock may show a gear or another program's icon (the window of a Qt or GTK app is named by its own application id, not by ours).
    if man
        .desktop
        .as_ref()
        .and_then(|d| d.wm_class.as_ref())
        .is_none()
        && payload
            .iter()
            .any(|p| p.entry.path.starts_with("share/applications"))
    {
        eprintln!("panpak: WARNING: [desktop] wm_class is not set: the task bar may not show the icon of the app (set it to the window class or application id the app uses; `panpak build` takes it from the recipe)");
    }

    // An icon theme folder without its cache makes Qt look up each icon file by file at the start (tens of thousands of failed lookups): the cache is made here,
    // by panpak itself (`panpak_core::iconcache`, the same bytes as `gtk-update-icon-cache -f -t -i`), for every theme that has none. Nobody has to run a tool.
    add_icon_caches(tree, &mut payload);
    for note in icon_theme_notes(payload.iter().map(|p| p.entry.path.as_path())) {
        eprintln!("panpak: WARNING: {note}");
    }

    // [host]: the architecture of the machine that packs (the one of the runtime in the package), and the highest GLIBC_x.y that the ELF files of the tree ask of
    // the system glibc. A tree that carries its own glibc (world B) runs on its own, so it has none from the files. The rest of the table is the author's.
    {
        let mut host = man.host.take().unwrap_or_default();
        ensure!(
            host.arch.is_none(),
            "[host].arch is written by `panpak pack`: remove it from panpak.toml"
        );
        ensure!(
            host.glibc_carried.is_none(),
            "glibc_carried is written by panpak pack from .panpak/glibc/: remove it from panpak.toml."
        );
        let bundles_libc = payload.iter().any(|p| {
            p.entry.path.file_name().is_some_and(|n| n == "libc.so.6")
                && !panpak_core::abi::in_reserved(&p.entry.path)
        });
        let mut best: Option<Vec<u32>> = None;
        if !bundles_libc {
            for p in payload
                .iter()
                .filter(|p| !panpak_core::abi::in_reserved(&p.entry.path))
            {
                let asks = match facts.get_mut(&p.entry.path) {
                    Some(f) if p.in_tree => std::mem::replace(&mut f.glibc, Ok(None)),
                    _ => Ok(None),
                };
                if let Some(v) =
                    asks.with_context(|| format!("scan {}", tree.shown(&p.entry.path).display()))?
                {
                    if best.as_ref().is_none_or(|b| v > *b) {
                        best = Some(v);
                    }
                }
            }
        }
        // An author may declare a higher floor than the files show (a feature that needs a newer glibc at run time), never a lower one.
        let declared = host
            .glibc
            .as_deref()
            .map(|d| {
                glibc_numbers(d)
                    .with_context(|| format!("host.glibc {d:?} is not a version like 2.39"))
            })
            .transpose()?;
        let floor = match (best, declared) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        host.glibc = floor
            .as_ref()
            .map(|v| v.iter().map(u32::to_string).collect::<Vec<_>>().join("."));
        // The glibc that the tree carries (§7.7): never lower than what its files ask.
        let libc = Path::new(panpak_core::abi::GLIBC_DIR).join("libc.so.6");
        if payload.iter().any(|p| p.in_tree && p.entry.path == libc) {
            let src = tree.shown(&libc);
            let info =
                panpak_core::elfsym::elf_info_of_bytes(&tree.start_of(&libc, usize::MAX)?).ok();
            let carried = info
                .and_then(|i| panpak_core::host::glibc_of_info(&i))
                .with_context(|| format!("{}: not a glibc libc.so.6", src.display()))?;
            if let (Some(c), Some(f)) = (panpak_core::host::numbers(&carried), &floor) {
                ensure!(
                    *f <= c,
                    "the files of the package ask glibc {}, more than the family it carries ({carried}): build it again on its image, or lower the value given in panpak.toml.",
                    host.glibc.as_deref().unwrap_or("")
                );
            }
            host.glibc_carried = Some(carried);
        }
        host.arch = Some(std::env::consts::ARCH.to_string());
        man.host = Some(host);
    }

    // The manifest is complete here (the libraries found in the files are in `abi.needs`): check it with
    // the rules `install` applies, before anything is written or signed. A package that install refuses
    // must not exist.
    panpak_core::validate_manifest_to_sign(&man)
        .context("the manifest that would be signed is invalid; nothing was written")?;

    let out_path = match out {
        Some(p) => p.to_path_buf(),
        None => PathBuf::from(format!("{}.panpak", man.app.id)),
    };

    if prev_files.is_some() {
        outfile::check_name(&patches_file_of(&out_path)).context(
            "the name of the patches file, which is the one of the package and `.patches`",
        )?;
    }
    // It gets its name when it is whole: a stop leaves nothing, and the package that was there before stays.
    let mut fout = outfile::OutFile::create(&out_path).context("create output")?;
    let stub_bytes = fs::read(stub).context("read stub")?;
    // The stub is part of the signed data ([runtime].stub_hash): anyone
    // replacing the stub invalidates the signature (verified at every use).
    let stub_hash = panpak_core::hex(blake3::hash(&stub_bytes).as_bytes());
    // A program whose interpreter is the entry `loader` of the farm needs a runtime of level 2 (§6.1); a higher level given stays.
    let level2 = farm_loader.then_some(2);
    match &mut man.runtime {
        Some(r) => {
            r.stub_hash = Some(stub_hash);
            r.min_runtime = r.min_runtime.max(level2);
        }
        None => {
            man.runtime = Some(panpak_core::Runtime {
                min_runtime: level2,
                stub_hash: Some(stub_hash),
            })
        }
    }
    fout.write_all(&stub_bytes)?;
    let mut file_off = stub_bytes.len() as u64;

    // Per-file chunks in streaming (StreamCDC: internal buffer = max 256K).
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut by_hash: HashMap<[u8; 32], u32> = HashMap::new();
    let mut refs: u64 = 0;
    // The chunks are compressed on all the cores, in batches: the main thread cuts and hashes, a batch of new chunks is compressed in
    // parallel, and the frames are written in the order of the chunks, so the file is the same as one written by a single thread.
    tree.reading(None);
    let mut comp = ChunkCompressor::new(level)?;
    let mut pending: Vec<Vec<u8>> = Vec::new();
    let mut pending_bytes = 0usize;
    for p in payload.iter_mut() {
        let mut ids = Vec::new();
        let mut cut = |reader: &mut dyn std::io::Read| -> Result<()> {
            let chunker = fastcdc::v2020::StreamCDC::new(reader, CDC_MIN, CDC_AVG, CDC_MAX);
            for chunk in chunker {
                let chunk =
                    chunk.map_err(|e| anyhow::anyhow!("cdc: cannot read file to chunk ({e})"))?;
                let raw = chunk.data;
                let hash = *blake3::hash(&raw).as_bytes();
                if let Some(&id) = by_hash.get(&hash) {
                    ids.push(id);
                    continue;
                }
                let id = chunks.len() as u32;
                // `off` and `comp` are set when the batch is written.
                chunks.push(Chunk {
                    hash,
                    off: 0,
                    comp: 0,
                    raw: raw.len() as u32,
                });
                pending_bytes += raw.len();
                pending.push(raw);
                by_hash.insert(hash, id);
                ids.push(id);
                if pending_bytes >= BATCH_BYTES {
                    comp.flush(&mut pending, &mut chunks, &mut fout, &mut file_off)?;
                    pending_bytes = 0;
                }
            }
            Ok(())
        };
        match (p.in_tree, p.embedded) {
            _ if p.data.is_some() => cut(&mut p.data.as_deref().unwrap_or_default())?,
            (true, _) => tree.stream_to_write(&p.entry.path, &mut cut)?,
            (false, Some(text)) => cut(&mut text.as_bytes())?,
            (false, None) => continue,
        }
        if let Kind::File { chunks: dst } = &mut p.entry.kind {
            refs += ids.len() as u64;
            *dst = ids;
        }
    }
    comp.flush(&mut pending, &mut chunks, &mut fout, &mut file_off)?;

    // The patches go to the file beside the package; the file is there only when a patch is.
    let patches_path = patches_file_of(&out_path);
    let (n_patches, patch_bytes, patches) = match &prev_files {
        Some(prev) => make_patches(tree, &mut payload, &chunks, prev, &patches_path)?,
        None => (0, 0, None),
    };
    let entries: Vec<Entry> = payload.into_iter().map(|p| p.entry).collect();
    let raw_index = encode_index(&chunks, &entries);
    let comp_index = comp.encode_one(&raw_index)?;
    let root = *blake3::hash(&raw_index).as_bytes();

    let index_off = file_off;
    fout.write_all(&comp_index)?;
    let man_off = index_off + comp_index.len() as u64;

    // What a reader needs to read the package: written here, at the point of signing, from what the manifest uses at this moment (the
    // stub hash is in it now), so that it cannot be forgotten or stale.
    man.format = Some(panpak_core::Format {
        min_panpak: panpak_core::FORMAT_LEVEL,
        critical: panpak_core::critical_paths(&man),
        compression: "zstd".to_string(),
        chunking: format!("fastcdc:{CDC_MIN}:{CDC_AVG}:{CDC_MAX}"),
        packed_by: format!(
            "panpak {} zstd {}",
            env!("CARGO_PKG_VERSION"),
            zstd::zstd_safe::version_string()
        ),
    });
    panpak_core::check_format(&man)?;
    let toml_b = toml::to_string(&man)?.into_bytes();
    let msg = panpak_core::package_message(
        panpak_core::FORMAT_VERSION,
        panpak_core::FORMAT_FLAGS,
        &root,
        &toml_b,
    );
    let sig = match (&sk, &trust.command) {
        (Some(sk), _) => {
            use ed25519_dalek::Signer;
            sk.sign(&msg).to_bytes()
        }
        (None, Some((cmd, public))) => {
            if trust.rotation.is_some() {
                eprintln!("panpak pack: the new key signs the package ({public})");
            }
            sign_with_command("--sign-command", cmd, &msg, public)?
        }
        (None, None) => bail!("no signing key"),
    };
    fout.write_all(&toml_b)?;
    fout.write_all(&panpak_core::encode_sig_block(&sig))?;

    let ft = Footer {
        version: panpak_core::FORMAT_VERSION,
        flags: panpak_core::FORMAT_FLAGS,
        index_off,
        index_len: comp_index.len() as u64,
        man_off,
        man_len: toml_b.len() as u64,
        root,
    };
    fout.write_all(&encode_footer(&ft))?;
    // The package, then its patches: each names what it is made of by its hash, so a stop between the two leaves patches that a client does not use.
    fout.finish(Some(0o755))?;
    match patches {
        Some(f) => f.finish(None)?,
        None => {
            let _ = fs::remove_file(&patches_path);
        }
    }
    // Not before the package is there: a pack that fails leaves no change of key for the next one.
    if let Some((f, id, chain)) = keep_beside {
        panpak_core::trust::write_chain(f, &id, &chain).with_context(|| {
            format!("the package is made, but the change of key was not kept in {}: give this package with --previous the next time", f.display())
        })?;
    }
    println!(
        "pack: {} references, {} unique chunks, {} entries, root={}",
        refs,
        chunks.len(),
        entries.len(),
        panpak_core::hex(&root)
    );
    if n_patches > 0 {
        println!(
            "pack: {} patches from the earlier release, {} bytes, in {}",
            n_patches,
            patch_bytes,
            patches_path.display()
        );
    }
    Ok(out_path)
}

/// The patches file of a package: the name of the package and `.patches` (PANPAK-FORMAT.md §4.1).
pub fn patches_file_of(package: &Path) -> PathBuf {
    let mut name = package
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".patches");
    package.with_file_name(name)
}

/// The content of a file that the payload holds.
fn payload_bytes(tree: &mut dyn files::Files, p: &PayloadEntry) -> Result<Option<Vec<u8>>> {
    Ok(match (p.in_tree, p.embedded, &p.data) {
        (_, _, Some(d)) => Some(d.clone()),
        (true, _, _) => Some(tree.start_of(&p.entry.path, usize::MAX)?),
        (false, Some(text), _) => Some(text.as_bytes().to_vec()),
        _ => None,
    })
}

/// A file that changed from the earlier release gets a patch when the patch weighs less than what the client would download for the file without it: the chunks of
/// the file that the earlier release does not have (PANPAK-FORMAT.md section 4.1). Returns how many patches and how many bytes. The patches are made on several
/// threads, as many as the cores and the free memory allow (each needs the two files, and the compressor needs a few times the window), and written one after the other
/// to `path` in the order of the files, so the same input gives the same bytes.
fn make_patches(
    tree: &mut dyn files::Files,
    payload: &mut [PayloadEntry],
    chunks: &[Chunk],
    prev: &PrevFiles,
    path: &Path,
) -> Result<(usize, u64, Option<outfile::OutFile>)> {
    use panpak_core::patch;
    use std::sync::{Condvar, Mutex};
    struct Job {
        at: usize,
        /// The file of the earlier release that the patch starts from.
        base: PathBuf,
        weight: u64,
        cost: u64,
    }
    // A library that a new version renamed (`libQt6Core.so.6.12.0` -> `.6.12.1`) starts from the one it replaces: found by its name without the version, and only when that
    // name is the one library of its folder in both releases (no guess between two).
    let old_by_name = patch::libraries_by_name(prev.ids.keys().map(|p| p.as_path()));
    let mut new_by_name: HashMap<String, usize> = HashMap::new();
    for p in payload.iter() {
        if matches!(p.entry.kind, Kind::File { .. }) {
            if let Some(k) = patch::unversioned_library(&p.entry.path) {
                *new_by_name.entry(k).or_default() += 1;
            }
        }
    }
    let mut jobs: Vec<Job> = Vec::new();
    for (at, p) in payload.iter().enumerate() {
        let Kind::File { chunks: ids } = &p.entry.kind else {
            continue;
        };
        // The same path, else the library it renames; the name must be that of one library of the new release too, so that two new files do not both start from the one old file.
        let renamed_ok = patch::unversioned_library(&p.entry.path)
            .is_none_or(|k| new_by_name.get(&k) == Some(&1));
        let Some(base_path) =
            patch::locate_base(&p.entry.path, &|q| prev.ids.contains_key(q), &old_by_name)
                .filter(|_| renamed_ok || prev.ids.contains_key(&p.entry.path))
        else {
            continue;
        };
        let Some(old_ids) = prev.ids.get(&base_path) else {
            continue;
        };
        let size: u64 = ids.iter().map(|&i| chunks[i as usize].raw as u64).sum();
        if size < patch::PATCH_MIN_FILE
            || ids
                .iter()
                .map(|&i| chunks[i as usize].hash)
                .eq(old_ids.iter().map(|&i| prev.chunks[i as usize].hash))
        {
            continue;
        }
        // What the client downloads without a patch: the chunks of the file that the earlier release does not have.
        let mut seen = std::collections::HashSet::new();
        let weight: u64 = ids
            .iter()
            .filter(|&&i| seen.insert(i) && !prev.hashes.contains(&chunks[i as usize].hash))
            .map(|&i| chunks[i as usize].comp as u64)
            .sum();
        if weight < 4 << 10 {
            continue;
        }
        let old_size: u64 = old_ids
            .iter()
            .map(|&i| prev.chunks[i as usize].raw as u64)
            .sum();
        if patch::window_log(old_size, size).is_none() {
            continue;
        }
        jobs.push(Job {
            at,
            base: base_path,
            weight,
            cost: patch::memory_needed(old_size, size)
                .saturating_mul(3)
                .saturating_add(128 << 20),
        });
    }
    if jobs.is_empty() {
        return Ok((0, 0, None));
    }
    // The memory that the work may use: what is free, less a margin; with no figure, a share per core.
    let cores = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16);
    let budget = available_memory().map_or(u64::MAX, |a| a.saturating_sub(512 << 20));
    // (memory in use, jobs running)
    let gate = (Mutex::new((0u64, 0usize)), Condvar::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    // The patch and the hash of the file it starts from, for each job (None: no base, or nothing to say).
    type Made = Option<(Vec<u8>, [u8; 32])>;
    let made: Mutex<Vec<Made>> = Mutex::new((0..jobs.len()).map(|_| None).collect());
    let shared: &[PayloadEntry] = payload;
    tree.reading(None);
    let tree = Mutex::new(tree);
    std::thread::scope(|sc| {
        for _ in 0..cores.min(jobs.len()) {
            sc.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(job) = jobs.get(k) else { return };
                if failed.lock().map(|f| f.is_some()).unwrap_or(true) {
                    return;
                }
                // Wait until the memory is there; a job alone that is above the budget does not run (the chunks are sent).
                {
                    let (m, cv) = &gate;
                    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
                    if job.cost > budget {
                        continue;
                    }
                    while g.0.saturating_add(job.cost) > budget && g.1 > 0 {
                        g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                    }
                    g.0 += job.cost;
                    g.1 += 1;
                }
                let one = || -> Result<Made> {
                    let p = &shared[job.at];
                    let Some(base) = prev.read(&job.base) else {
                        return Ok(None);
                    };
                    // One file at a time: an image has one reader.
                    let new =
                        payload_bytes(&mut **tree.lock().unwrap_or_else(|e| e.into_inner()), p)?;
                    let Some(new) = new else {
                        return Ok(None);
                    };
                    let bytes = patch::make(&base, &new, ZSTD_LEVEL)?;
                    Ok(Some((bytes, *blake3::hash(&base).as_bytes())))
                };
                let r = one();
                {
                    let (m, cv) = &gate;
                    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
                    g.0 -= job.cost;
                    g.1 -= 1;
                    cv.notify_all();
                }
                match r {
                    Ok(v) => {
                        if let Ok(mut m) = made.lock() {
                            m[k] = v;
                        }
                    }
                    Err(e) => {
                        if let Ok(mut f) = failed.lock() {
                            f.get_or_insert(e);
                        }
                        return;
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().ok().flatten() {
        return Err(e);
    }
    let made = made.into_inner().unwrap_or_default();
    let mut out: Option<outfile::OutFile> = None;
    let (mut n, mut off) = (0usize, 0u64);
    for (job, m) in jobs.iter().zip(made) {
        let Some((bytes, base)) = m else { continue };
        // Published when it is smaller than what it replaces.
        if bytes.len() as u64 >= job.weight || bytes.len() as u64 > patch::MAX_PATCH_LEN as u64 {
            continue;
        }
        let f = match &mut out {
            Some(f) => f,
            None => out.insert(outfile::OutFile::create(path)?),
        };
        f.write_all(&bytes)?;
        payload[job.at].entry.info.patch = Some(patch::PatchRef {
            base,
            off,
            len: bytes.len() as u32,
            hash: *blake3::hash(&bytes).as_bytes(),
        });
        off += bytes.len() as u64;
        n += 1;
    }
    Ok((n, off, out))
}

/// `panpak resign <package> --secret-file <f> [--id I] [--version V] [--revision N] [--update-url U] [--recovery blake3:<hash>] -o <out>`: the same files under another
/// identity, signed with a key of the person who runs it. For tests and benchmarks, which need two releases of one app out of a package they already have (a converted
/// AppImage) and must not make them by editing the text of the manifest: the manifest is read into the same structure `pack` writes, the fields are changed, the `[trust]`
/// table is made again for the new key, the list of critical fields and the checks are those of `pack`, and the signature is made by the same function. The index and the
/// chunks are copied as they are. A package that is made again this way is a new publication of the person who signs it, not a copy of the one it came from.
fn cmd_resign(pkg: &Path, secret: &str, edits: &Resign, out: &Path) -> Result<()> {
    use std::io::{Read, Seek as _};
    let mut f = File::open(pkg).with_context(|| format!("open {}", pkg.display()))?;
    let ft = panpak_core::read_footer(&mut f)?;
    let man_b = panpak_core::read_at(&mut f, ft.man_off, ft.man_len)?;
    let mut man: Manifest =
        toml::from_str(std::str::from_utf8(&man_b).context("the manifest is not UTF-8")?)
            .context("the manifest does not parse")?;
    if let Some(v) = &edits.id {
        man.app.id = v.clone();
    }
    if let Some(v) = &edits.version {
        man.app.version = v.clone();
    }
    if let Some(u) = &edits.update_url {
        man.update = Some(panpak_core::Update {
            url: Some(u.clone()),
            key: None,
        });
    }
    let rel = man
        .release
        .as_mut()
        .context("the package has no [release]")?;
    if let Some(n) = edits.revision {
        rel.revision = n;
        rel.floor = rel.floor.min(n);
        rel.security = rel.security.min(n);
    }
    let sk = parse_secret(secret)?;
    let key = format!(
        "ed25519:{}",
        panpak_core::hex(sk.verifying_key().as_bytes())
    );
    let recovery = match &edits.recovery {
        Some(r) => r.clone(),
        None => man
            .trust
            .as_ref()
            .map(|t| t.recovery.clone())
            .context("the package has no [trust]: give --recovery")?,
    };
    // A new identity: the chain of successions of the old one does not lead to this key.
    man.trust = Some(panpak_core::trust::Trust {
        root: vec![key],
        threshold: 1,
        recovery,
        domain: man.trust.as_ref().and_then(|t| t.domain.clone()),
        chain: Vec::new(),
    });
    man.format = Some(panpak_core::Format {
        critical: panpak_core::critical_paths(&man),
        ..man.format.clone().context("the package has no [format]")?
    });
    panpak_core::check_format(&man)?;
    panpak_core::trust::check(&man).context("[trust] of the package")?;
    panpak_core::check_release(&man)?;
    panpak_core::validate_manifest_to_sign(&man)
        .context("the manifest that would be signed is invalid")?;
    let toml_b = toml::to_string(&man)?.into_bytes();
    let msg = panpak_core::package_message(ft.version, ft.flags, &ft.root, &toml_b);
    let sig = {
        use ed25519_dalek::Signer;
        sk.sign(&msg).to_bytes()
    };
    // Everything before the manifest (the stub, the chunks, the index) is copied as it is.
    let mut head = Vec::new();
    f.seek(std::io::SeekFrom::Start(0))?;
    Read::by_ref(&mut f)
        .take(ft.man_off)
        .read_to_end(&mut head)?;
    let mut data = head;
    data.extend_from_slice(&toml_b);
    data.extend_from_slice(&panpak_core::encode_sig_block(&sig));
    data.extend_from_slice(&encode_footer(&Footer {
        man_len: toml_b.len() as u64,
        ..ft
    }));
    panpak_core::durable::write_file(out, &data, 0o755)?;
    Ok(())
}

/// What `resign` changes.
#[derive(Default)]
struct Resign {
    id: Option<String>,
    version: Option<String>,
    revision: Option<u64>,
    update_url: Option<String>,
    recovery: Option<String>,
}

/// Sign with an external command (a token, ssh-agent, an HSM): it gets the bytes on its standard input and writes the 64 bytes of the signature on its standard output.
/// The signature is checked against the public key before it is used, so a command that answers wrong is an error here and not a package nobody can install.
fn sign_with_command(option: &str, cmd: &str, msg: &[u8], public: &str) -> Result<[u8; 64]> {
    use std::io::Write as _;
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .spawn()
        .with_context(|| format!("{option}: cannot run {cmd:?}"))?;
    let mut stdin = child
        .stdin
        .take()
        .with_context(|| format!("{option}: no standard input"))?;
    let data = msg.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let out = child
        .wait_with_output()
        .with_context(|| format!("{option}: wait"))?;
    let _ = writer.join();
    ensure_code!(
        out.status.success(),
        ErrorCode::E1000,
        "{option} {cmd:?} failed ({})",
        out.status
    );
    ensure_code!(out.stdout.len() == 64, ErrorCode::E1000, "{option} {cmd:?} wrote {} bytes on its standard output, not the 64 of an ed25519 signature", out.stdout.len());
    let mut sig = [0u8; 64];
    sig.copy_from_slice(&out.stdout);
    panpak_core::parse_pubkey(public)?
        .verify_strict(msg, &ed25519_dalek::Signature::from_bytes(&sig))
        .map_err(|_| coded(ErrorCode::E1001, format!("{option} {cmd:?} signed with another key than {public}: the signature does not verify")))?;
    Ok(sig)
}

fn store_dir() -> Result<PathBuf> {
    Ok(dirs::data_dir().context("no data dir")?.join("panpak"))
}

/// Installed runtime ABI by reading `<stub> --abi-version`.
fn stub_abi(stub: &Path) -> Result<u32> {
    let out = std::process::Command::new(stub)
        .arg("--abi-version")
        .output()?;
    ensure!(out.status.success(), "stub does not report --abi-version");
    String::from_utf8(out.stdout)?
        .trim()
        .parse()
        .context("non-numeric ABI")
}

/// Best installed runtime (max ABI).
fn best_runtime(store: &Path) -> Result<(u32, PathBuf)> {
    let mut best: Option<(u32, PathBuf)> = None;
    if let Ok(rd) = fs::read_dir(store.join("runtimes")) {
        for e in rd.flatten() {
            let stub = e.path().join("panpak-stub");
            if !stub.is_file() {
                continue;
            }
            if let Ok(abi) = stub_abi(&stub) {
                if best.as_ref().is_none_or(|(a, _)| abi > *a) {
                    best = Some((abi, stub));
                }
            }
        }
    }
    best.context("no installed runtime: run `panpak install-runtime <stub>` first")
}

/// The runtime that comes with this program: the file `panpak-stub` in the folder of the running `panpak` (the release tarball holds both, and so does
/// `target/<triple>/release`). It is installed when there is none, and replaced when the installed one has an older ABI, or the same ABI and other bytes (a program
/// rebuilt), unless the installed one says that it was built after it: an older program run once must not take the newer runtime away. One line says it. The trust is the one of
/// the program that is running: both files came together. A runtime that was verified as a signed release (`install-runtime <release.tar.gz> --release-key`) is never replaced by one of
/// the same ABI.
fn ensure_own_runtime() -> Result<()> {
    // For the tests, which run with stand-in runtimes beside a real one.
    if std::env::var_os("PANPAK_OWN_RUNTIME").is_some_and(|v| v == "off") {
        return Ok(());
    }
    let Ok(exe) = std::env::current_exe().and_then(|p| p.canonicalize()) else {
        return Ok(());
    };
    let store = store_dir()?;
    let Some(own) = stub_beside(&exe, &store) else {
        return Ok(());
    };
    let Ok(own_abi) = stub_abi(&own) else {
        return Ok(());
    };
    // An origin that cannot be read may be that of a release: that runtime is not replaced.
    let origin = |abi: u32| match fs::read_to_string(
        store.join("runtimes").join(abi.to_string()).join("origin"),
    ) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r.unwrap_or_else(|_| "release".into()),
    };
    let sha = |p: &Path| -> Option<String> {
        use sha2::Digest;
        fs::read(p)
            .ok()
            .map(|b| panpak_core::hex(&sha2::Sha256::digest(b)))
    };
    // The comparison and the change under one lock, so that two installs at once cannot end with the older one.
    let runtimes = store.join("runtimes");
    fs::create_dir_all(&runtimes)?;
    let _lock = lock_folder(&runtimes)?;
    let what = match best_runtime(&store) {
        Err(_) => "installed",
        Ok((abi, _)) if abi < own_abi => "updated",
        Ok((abi, p)) if abi == own_abi && sha(&p) != sha(&own) => {
            let stays = if origin(abi).trim() == "release" {
                Some("it is of a signed release")
            } else {
                stays_before(&p, &own)
            };
            if let Some(why) = stays {
                eprintln!(
                    "panpak: the installed runtime {abi} stays: {why}. To use the one of this program instead: panpak install-runtime {} --allow-unsigned",
                    shell_word(&own)
                );
                return Ok(());
            }
            "updated"
        }
        _ => return Ok(()),
    };
    let dest = store.join("runtimes").join(own_abi.to_string());
    fs::create_dir_all(&dest)?;
    install_file_atomically(&own, &dest.join("panpak-stub"), 0o755)?;
    fs::write(dest.join("origin"), "auto\n")?;
    stable_stub_link(&store)?;
    eprintln!(
        "panpak: runtime {own_abi} {what} from {} (it comes with this program)",
        own.display()
    );
    Ok(())
}

/// `<version> <date of the code>` of this program, in the form of `panpak-stub --build-version`.
fn own_build_version() -> String {
    format!(
        "{} {}",
        env!("CARGO_PKG_VERSION"),
        env!("PANPAK_BUILD_EPOCH")
    )
    .trim()
    .to_string()
}

/// What `<stub> --build-version` says: `None` for a stub that does not know the option (an older build).
fn stub_build_version(stub: &Path) -> Option<String> {
    let out = std::process::Command::new(stub)
        .arg("--build-version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok())
        .flatten()
        .map(|t| t.trim().to_string())
}

/// A path as one word of a command that a person copies.
fn shell_word(p: &Path) -> String {
    let s = p.display().to_string();
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+@".contains(c))
    {
        s
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The runtime that comes with the program `exe`: none for the copy of panpak in the store, whose file beside it is the link to the installed one.
fn stub_beside(exe: &Path, store: &Path) -> Option<PathBuf> {
    let own = exe.with_file_name("panpak-stub");
    (own.is_file() && !own.starts_with(store)).then_some(own)
}

/// Why the runtime `have` stays where `own` would take its place: it is of a later build, by the rule of the copy of panpak ([`replaces`]), or nobody can tell. One that does not
/// say its version is older than any. What a runtime says of itself is no proof that it has a correction: the line of the caller names the way to replace it all the same.
fn stays_before(have: &Path, own: &Path) -> Option<&'static str> {
    let said = |p: &Path| {
        let text = stub_build_version(p)?;
        let mut parts = text.split_whitespace();
        let version = parts.next().filter(|v| valid_copy_version(v))?.to_string();
        Some((version, parts.next().and_then(|d| d.parse::<u64>().ok())))
    };
    let (v, d) = said(have)?;
    let not_known = "the one of this program does not say when it was built";
    match said(own) {
        None => Some(not_known),
        Some((own_v, None)) if d.is_some() && cmp_versions(&v, &own_v).is_eq() => Some(not_known),
        Some((own_v, own_d)) => {
            replaces(&v, d, &own_v, own_d).then_some("it is of a newer build than this program")
        }
    }
}

/// The runtime that `build` embeds without `--stub`: the file `panpak-stub` next to the running program. When the program is the copy of panpak in the store,
/// that file is the link to the installed runtime, which may come from another build: it is taken only when it reports the version and the date of this program.
/// The same for any program whose `panpak-stub` leads into the store.
fn own_stub_for_build() -> Result<PathBuf> {
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).ok();
    let Some(own) = exe
        .as_ref()
        .map(|p| p.with_file_name("panpak-stub"))
        .filter(|p| p.is_file())
    else {
        bail_code!(ErrorCode::E5002, "build needs the runtime to embed: the file panpak-stub is not next to this panpak program; give it with --stub <file>");
    };
    let store = store_dir().ok();
    let from_store = store
        .as_ref()
        .and_then(|s| fs::canonicalize(dsk::stable_panpak(s)).ok())
        .is_some_and(|copy| Some(copy) == exe)
        || store
            .as_ref()
            .and_then(|s| fs::canonicalize(s).ok())
            .zip(fs::canonicalize(&own).ok())
            .is_some_and(|(s, o)| o.starts_with(s));
    if from_store {
        let mine = own_build_version();
        let theirs = stub_build_version(&own);
        if theirs.as_deref() != Some(mine.as_str()) {
            bail_code!(
                ErrorCode::E5002,
                "build needs the runtime to embed: the panpak-stub beside this program is a runtime installed in the store, and it comes from another build ({}; this program is {mine}); give it with --stub <file>",
                theirs.as_deref().unwrap_or("its version is not known")
            );
        }
    }
    Ok(own)
}

/// Install a runtime. Two forms: release tarball
/// (`panpak-X.Y.Z-<target>.tar.gz` + sidecar .sha256 + .sig), with
/// SHA-256 and Ed25519 signature with the release key (argument or
/// `runtimes/release-key` pin), staging extraction and stub install;
/// or a single binary (local builds only), which requires explicit
/// --allow-unsigned. Paths inside the tarball are validated (no absolutes/..).
fn cmd_install_runtime(
    src: &Path,
    release_key: Option<&str>,
    allow_unsigned: bool,
    allow_downgrade: bool,
) -> Result<()> {
    let store = store_dir()?;
    let magic = {
        use std::io::Read;
        let mut f = File::open(src).with_context(|| format!("open {}", src.display()))?;
        let mut m = [0u8; 2];
        f.read_exact(&mut m).context("file too short")?;
        m
    };
    if magic != [0x1f, 0x8b] {
        ensure!(
            allow_unsigned,
            "unsigned runtime: use --allow-unsigned only for local builds (never for downloads)"
        );
        eprintln!("WARNING: installing UNSIGNED runtime (local builds only)");
        return install_runtime_stub(src, &store);
    }
    // Tarball: look for sidecar .sha256 and .sig (same name + suffix).
    let sha_path = {
        let mut s = src.as_os_str().to_owned();
        s.push(".sha256");
        PathBuf::from(s)
    };
    let sig_path = {
        let mut s = src.as_os_str().to_owned();
        s.push(".sig");
        PathBuf::from(s)
    };
    let raw = fs::read(src)?;
    ensure!(
        raw.starts_with(&magic),
        "{} changed while it was read: nothing was installed",
        src.display()
    );
    let sha_line = fs::read_to_string(&sha_path)
        .with_context(|| format!("missing {} (sidecar .sha256 required)", sha_path.display()))?;
    let expect = sha_line
        .split_whitespace()
        .next()
        .context("unreadable .sha256")?;
    // SHA-256, as RELEASE.md says: anyone can check the download with `sha256sum -c` (BLAKE3 stays for the checks inside the store).
    let got = release_sha256(&raw);
    ensure!(
        got == expect.to_lowercase(),
        "tarball SHA-256 mismatch: corrupt or tampered download"
    );
    let sig = {
        use std::io::Read;
        let f = File::open(&sig_path)
            .with_context(|| format!("missing {} (sidecar .sig required)", sig_path.display()))?;
        let mut b = Vec::new();
        f.take(panpak_core::releasesig::MAX_LEN + 1)
            .read_to_end(&mut b)?;
        panpak_core::releasesig::ReleaseSignature::parse(&b)?
    };
    // Release key: argument or pin; never silent TOFU.
    let pin_path = store.join("runtimes").join("release-key");
    let key = match (release_key, pin_path.exists()) {
        (Some(k), _) => k.to_string(),
        (None, true) => fs::read_to_string(&pin_path).context("unreadable release pin")?,
        (None, false) => anyhow::bail!("--release-key <ed25519:...> required (key published on the separate channel, see RELEASE.md)"),
    };
    if pin_path.exists() {
        let pinned = fs::read_to_string(&pin_path)?;
        ensure_code!(
            pinned.trim() == key.trim(),
            ErrorCode::E1004,
            "release key DIFFERS from pin: possible attack (see RELEASE.md for rotation)"
        );
    }
    let vk = panpak_core::parse_pubkey(key.trim()).context("invalid release-key")?;
    sig.verify(&vk, &sha256_of(&raw))?;
    // The version, the target and the hash are the author's now.
    ensure_code!(
        sig.target.split('-').next() == Some(std::env::consts::ARCH),
        ErrorCode::E2009,
        "this release is for {}, and this computer is {}: nothing was installed",
        sig.target,
        std::env::consts::ARCH
    );
    let have = installed_panpak_version(&store);
    ensure_code!(
        allow_downgrade || cmp_versions(&sig.version, &have).is_ge(),
        ErrorCode::E4001,
        "this is Panpak {}, older than the installed one ({have}): nothing was installed. To install it anyway, add --allow-downgrade",
        sig.version
    );
    // Confined extraction into an empty staging dir.
    let stage = store.join("runtimes").join(".stage");
    let _ = fs::remove_dir_all(&stage);
    struct Staging(PathBuf);
    impl Drop for Staging {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _staging = Staging(stage.clone());
    fs::create_dir_all(&stage)?;
    let folder = format!("panpak-{}-{}", sig.version, sig.target);
    {
        use flate2::read::GzDecoder;
        let gz = GzDecoder::new(&raw[..]);
        let mut ar = tar::Archive::new(gz);
        for entry in ar.entries().context("unreadable tarball")? {
            let mut entry = entry?;
            let rel = entry.path().context("entry without path")?.into_owned();
            ensure!(
                !rel.is_absolute()
                    && rel.starts_with(&folder)
                    // A link could lead the entries after it anywhere.
                    && matches!(
                        entry.header().entry_type(),
                        tar::EntryType::Regular | tar::EntryType::Directory
                    )
                    && !rel
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                "entry outside {folder}, or not a plain file: {}",
                rel.display()
            );
            let dst = store.join("runtimes").join(".stage").join(&rel);
            if let Some(d) = dst.parent() {
                fs::create_dir_all(d)?;
            }
            entry
                .unpack(&dst)
                .with_context(|| format!("extract {}", rel.display()))?;
        }
    }
    let top = stage.join(&folder);
    let said = fs::read_to_string(top.join("VERSION")).unwrap_or_default();
    ensure!(
        said == sig.version,
        "the archive is not the release {} for {} that its signature names: nothing was installed",
        sig.version,
        sig.target
    );
    let stub = find_in(&top, "panpak-stub").context("panpak-stub missing in release")?;
    let abi = stub_abi(&stub)?;
    // Everything is checked: the key that the person gave is kept, and the release goes in.
    if !pin_path.exists() {
        fs::create_dir_all(pin_path.parent().unwrap())?;
        fs::write(&pin_path, format!("{}\n", key.trim()))?;
        println!("release key pin registered");
    }
    // Before the files: after a stop half way an older release is still refused, and this one goes in again.
    panpak_core::durable::write_file(
        &release_record(&store),
        format!("{}\n", sig.version).as_bytes(),
        0o644,
    )?;
    let dest = store.join("runtimes").join(abi.to_string());
    fs::create_dir_all(&dest)?;
    let _lock = lock_folder(&store.join("runtimes"))?;
    install_file_atomically(&stub, &dest.join("panpak-stub"), 0o755)?;
    fs::write(dest.join("origin"), "release\n")?; // verified with the release key: `ensure_own_runtime` does not replace it by one of the same ABI
                                                  // The stable stub link, then the stable `panpak` (the release has both binaries): launchers and the menu action use these.
    stable_stub_link(&store)?;
    match find_in(&top, "panpak") {
        Ok(cli) => {
            fs::create_dir_all(dsk::stable_panpak(&store).parent().unwrap())?;
            let helper = panpak_core::helper_beside(&cli);
            if helper.is_none() {
                eprintln!(
                    "NOTE: the release has no {}: the installation of Panpak is incomplete",
                    panpak_core::SANDBOX_HELPER_FILE
                );
            }
            put_helper_beside(helper, &dsk::stable_panpak(&store))?;
            install_file_atomically(&cli, &dsk::stable_panpak(&store), 0o755)?;
            // The next command asks the new copy what it is.
            let _ = fs::remove_file(store_copy_version_path(&store));
        }
        Err(_) => eprintln!(
            "NOTE: the release has no panpak binary; {} stays as it is",
            dsk::stable_panpak(&store).display()
        ),
    }
    println!(
        "runtime {abi} installed from verified release {} ({})",
        sig.version,
        src.display()
    );
    Ok(())
}

/// The version of the last release that `install-runtime` put in, or began to.
fn release_record(store: &Path) -> PathBuf {
    store.join("runtimes").join("release")
}

/// The version that a release is compared with: the highest of this program, of the last release put in and of the copy of panpak in the store, which a build
/// from the sources may have replaced since.
fn installed_panpak_version(store: &Path) -> String {
    let release = fs::read_to_string(release_record(store))
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|v| panpak_core::releasesig::plain(v));
    let stored = dsk::stable_panpak(store);
    // The file beside the copy is not about a link that the person put in its place.
    let copy = fs::symlink_metadata(&stored)
        .is_ok_and(|m| m.is_file())
        .then(|| read_store_copy_version(store))
        .flatten()
        .map(|(v, _)| v)
        .or_else(|| reported_version(&stored));
    release
        .into_iter()
        .chain(copy)
        .fold(env!("CARGO_PKG_VERSION").to_string(), |a, b| {
            if cmp_versions(&b, &a).is_gt() {
                b
            } else {
                a
            }
        })
}

fn find_in(dir: &Path, name: &str) -> Result<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d)?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if e.file_name().to_str() == Some(name) {
                return Ok(p);
            }
        }
    }
    anyhow::bail!("{name} not found in {}", dir.display())
}

/// Copy `src` next to `dest` and rename it over `dest`. Writing into a runtime that apps are executing fails with
/// "Text file busy"; a rename leaves the running processes on the old file and gives new starts the new one.
/// Only a test build asks for it (`PANPAK_TEST_LINK_STORE`, honoured in a debug build and never in a release): the tests of `remove` make a store
/// each and the debug `panpak` that `install` puts in it is about 100 MB.
fn link_in_tests() -> bool {
    cfg!(debug_assertions) && std::env::var_os("PANPAK_TEST_LINK_STORE").is_some()
}

/// Put `src` at `tmp`: a hard link when `link` is set and the two are on one file system, a copy otherwise (also when the link is refused).
fn copy_into(src: &Path, tmp: &Path, link: bool) -> std::io::Result<()> {
    if link && fs::hard_link(src, tmp).is_ok() {
        return Ok(());
    }
    fs::copy(src, tmp).map(|_| ())
}

fn install_file_atomically(src: &Path, dest: &Path, mode: u32) -> Result<()> {
    let dir = dest.parent().context("destination without a directory")?;
    let name = dest
        .file_name()
        .context("destination without a file name")?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.panpak-tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let res = (|| -> Result<()> {
        copy_into(src, &tmp, link_in_tests())?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        fs::File::open(&tmp)?.sync_all()?;
        fs::rename(&tmp, dest)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.with_context(|| format!("install {}", dest.display()))
}

fn install_runtime_stub(stub: &Path, store: &Path) -> Result<()> {
    let abi = stub_abi(stub)?;
    let dest = store.join("runtimes").join(abi.to_string());
    fs::create_dir_all(&dest)?;
    let _lock = lock_folder(&store.join("runtimes"))?;
    install_file_atomically(stub, &dest.join("panpak-stub"), 0o755)?;
    let _ = fs::remove_file(dest.join("origin")); // put here by hand (a build of your own): `ensure_own_runtime` may replace it
    stable_stub_link(store)?;
    println!(
        "runtime {abi} installed from {} (NOT verified)",
        stub.display()
    );
    Ok(())
}

fn sha256_of(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(data).into()
}

/// The SHA-256 of a release tarball, in lower-case hex: the line of the `.sha256` file beside it, in the format of `sha256sum`.
fn release_sha256(data: &[u8]) -> String {
    panpak_core::hex(&sha256_of(data))
}

/// The programs of a release, those that `build.sh` builds: a release without one of them is not made.
const RELEASE_PROGRAMS: [&str; 3] = ["panpak", "panpak-stub", panpak_core::SANDBOX_HELPER_FILE];

/// Create a release: tarball panpak-<v>-<target>.tar.gz with the programs of `RELEASE_PROGRAMS`,
/// .sha256 and .sig files (`panpak_core::releasesig`). Binaries must
/// already exist compiled (target/<triple>/release/).
fn cmd_release(
    version: &str,
    secret: &str,
    target: Option<&str>,
    out_dir: &Path,
    official: bool,
    app: Option<&Path>,
) -> Result<PathBuf> {
    use flate2::{write::GzEncoder, Compression};
    ensure!(
        version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
            && !version.is_empty(),
        "invalid version"
    );
    ensure!(
        panpak_core::releasesig::plain(version),
        "a version has at most 64 characters"
    );
    let target = target.map(|s| s.to_string()).unwrap_or_else(|| {
        let m = std::env::consts::ARCH;
        let a = if m == "x86_64" {
            "x86_64"
        } else if m == "aarch64" {
            "aarch64"
        } else {
            m
        };
        format!("{a}-unknown-linux-musl")
    });
    ensure!(panpak_core::releasesig::plain(&target), "invalid target");
    let rel = std::env::current_dir()?
        .join("target")
        .join(&target)
        .join("release");
    let top = format!("panpak-{version}-{target}");
    let tar_path = out_dir.join(format!("{top}.tar.gz"));
    // Every program first: with one missing nothing is written.
    let programs = RELEASE_PROGRAMS
        .iter()
        .map(|name| {
            let src = rel.join(name);
            let read = fs::read(&src).and_then(|d| {
                (!d.is_empty())
                    .then_some(d)
                    .ok_or_else(|| std::io::Error::other("the file is empty"))
            });
            read.map(|data| (*name, data)).with_context(|| {
                format!(
                    "a release needs {} and {} cannot be read; nothing was made (build first: ./build.sh --no-install)",
                    RELEASE_PROGRAMS.join(", "),
                    src.display()
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if official {
        // The sandbox helper starts no app, so it has no key.
        panpak_core::panpakapp::check_official(&programs[..2])?;
        ensure!(
            app.is_some(),
            "an official release needs the package of the Panpak app that goes with it (--app-package): it is checked here; nothing was made"
        );
    }
    if let Some(pkg) = app {
        check_app_package(pkg)?;
    }
    fs::create_dir_all(out_dir)?;
    // Fixed mtimes for reproducible tarballs (SOURCE_DATE_EPOCH or default).
    let mtime: u64 = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1700000000);
    {
        let f = File::create(&tar_path)?;
        let gz = GzEncoder::new(f, Compression::new(9));
        let mut ar = tar::Builder::new(gz);
        for (name, data) in &programs {
            let mut hdr = tar::Header::new_gnu();
            hdr.set_size(data.len() as u64);
            hdr.set_mode(0o755);
            hdr.set_mtime(mtime);
            hdr.set_cksum();
            ar.append_data(&mut hdr, format!("{top}/{name}"), &data[..])?;
        }
        let mut hdr = tar::Header::new_gnu();
        hdr.set_size(version.len() as u64);
        hdr.set_mode(0o644);
        hdr.set_mtime(mtime);
        hdr.set_cksum();
        ar.append_data(&mut hdr, format!("{top}/VERSION"), version.as_bytes())?;
        ar.into_inner()?.finish()?;
    }
    let tar_bytes = fs::read(&tar_path)?;
    let sha = release_sha256(&tar_bytes);
    let stem = tar_path.file_name().unwrap().to_string_lossy().into_owned();
    fs::write(
        out_dir.join(format!("{stem}.sha256")),
        format!("{sha}  {stem}\n"),
    )?;
    let sk = parse_secret(secret)?;
    let sig = panpak_core::releasesig::sign(&sk, version, &target, sha256_of(&tar_bytes));
    fs::write(out_dir.join(format!("{stem}.sig")), sig.render())?;
    println!(
        "release: {} ({} bytes) + .sha256 + .sig",
        tar_path.display(),
        tar_bytes.len()
    );
    println!(
        "release public key: ed25519:{}",
        panpak_core::hex(sk.verifying_key().as_bytes())
    );
    Ok(tar_path)
}

/// Atomic symlink (tmp + rename): for current/previous with no broken windows.
fn symlink_atomic(target: &Path, link: &Path) -> Result<()> {
    let tmp = link.with_extension("tmp-link");
    let _ = fs::remove_file(&tmp);
    std::os::unix::fs::symlink(target, &tmp)?;
    fs::rename(&tmp, link)?;
    Ok(())
}

/// `panpak convert`: extract squashfs from an AppImage (pure Rust, no FUSE),
/// generate panpak.toml from the .desktop and invoke pack. The id is required (never
/// guessed from a .desktop file); entry auto from the Exec field.
struct ConvertArgs<'a> {
    src: &'a Path,
    id: &'a str,
    stub: &'a Path,
    secret: &'a str,
    trust: &'a TrustArgs,
    name_ov: Option<&'a str>,
    version_ov: Option<&'a str>,
    entry_ov: Option<&'a str>,
    icon_ov: Option<&'a Path>,
    /// A file with the `[permissions]` tables that the converter declares for the app (instead of the default permissions of a conversion, PANPAK-FORMAT.md §7.9).
    perms_ov: Option<&'a Path>,
    wm_class_ov: Option<&'a str>,
    /// Text that the converter adds at the end of a file of the tree (`path=file`, `--append`): a setting of the program that the converter chooses for everyone who installs the conversion.
    appends: &'a [(&'a str, &'a Path)],
    /// Where the updates of this conversion are published (`[update].url`): whoever distributes a conversion is the one who has to say it.
    update_url: Option<&'a str>,
    /// Where the author of the original file publishes its updates (`origin.update_info`, `--update-info`), when the AppImage does not say it
    /// or says it wrong; it takes the place of what the AppImage says.
    update_info: Option<&'a str>,
    /// The earlier package of the same app, so that the revision goes up and the history continues (as `pack --previous`).
    previous: Option<&'a Path>,
    /// The zstd level of the chunks (`--level`; `ZSTD_LEVEL_CONVERT` when it is not given).
    level: i32,
    out: Option<&'a Path>,
}

/// What a converter declares for the app, read from a file: TOML with the `[permissions]` tables and the environment of the launch (`[launch.env]`: a variable that the program needs
/// to behave, as the platform theme of Qt), and nothing else (an app is not given anything through another section, and no start arguments). Returned as the text to put in
/// `panpak.toml`; `pack` then checks it like any manifest.
fn read_permissions_file(p: &Path) -> Result<String> {
    let text = fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?;
    ensure!(
        text.len() <= 64 << 10,
        "{}: larger than 64 KiB",
        p.display()
    );
    let t: toml::Table = text
        .parse()
        .with_context(|| format!("{} is not TOML", p.display()))?;
    ensure!(
        !t.is_empty() && t.keys().all(|k| k == "permissions" || k == "launch"),
        "{}: only [permissions] tables and [launch.env] are read from this file (found: {})",
        p.display(),
        t.keys().cloned().collect::<Vec<_>>().join(", ")
    );
    if let Some(l) = t.get("launch") {
        ensure!(
            l.as_table().is_some_and(|l| l.keys().all(|k| k == "env")),
            "{}: only [launch.env] is read from the table [launch], not start arguments",
            p.display()
        );
    }
    Ok(if text.ends_with('\n') {
        text
    } else {
        text + "\n"
    })
}

/// `convert --append <path>=<file>`: the text of `file` is added at the end of the file `path` of the unpacked tree. For a setting of a program that the converter
/// chooses for everyone who installs the conversion (GIMP's system `gimprc`: its check for updates is off, the updates come from Panpak). The file of the tree MUST be a
/// regular file that is there (no link on the way, no new file), at most 1 MiB; the text at most 4 KiB. When the text starts with a comment line (`# ...`), the report says it as the
/// reason.
fn append_to_tree_file(
    tw: &mut treewriter::TreeWriter,
    tree: &Path,
    path: &str,
    file: &Path,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let rel = Path::new(path);
    ensure_code!(
        !path.is_empty()
            && rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        ErrorCode::E5002,
        "convert: --append {path:?} is not a relative path inside the tree"
    );
    let text = fs::read(file).with_context(|| format!("read {}", file.display()))?;
    ensure_code!(
        !text.is_empty() && text.len() <= 4096,
        ErrorCode::E5002,
        "convert: --append {}: the text is empty or larger than 4 KiB",
        file.display()
    );
    ensure_code!(
        std::str::from_utf8(&text).is_ok(),
        ErrorCode::E5002,
        "convert: --append {}: the text is not UTF-8",
        file.display()
    );
    // No link on the way: a link in the AppImage could lead out of the tree, and the file is changed through the path.
    let mut cur = tree.to_path_buf();
    let mut md = None;
    for c in rel.components() {
        cur.push(c);
        let m = fs::symlink_metadata(&cur)
            .with_context(|| format!("convert: --append: {path} is not in the AppImage"))?;
        ensure_code!(
            !m.file_type().is_symlink(),
            ErrorCode::E5002,
            "convert: --append: {path} goes through a link"
        );
        md = Some(m);
    }
    let md = md.context("empty path")?;
    ensure_code!(
        md.file_type().is_file() && md.len() <= 1 << 20,
        ErrorCode::E5002,
        "convert: --append: {path} is not a regular file of at most 1 MiB"
    );
    let mut data = fs::read(&cur)?;
    if !data.ends_with(b"\n") {
        data.push(b'\n');
    }
    data.extend_from_slice(&text);
    tw.replace_file(rel, &data, md.permissions().mode() & 0o7777)?;
    let reason = std::str::from_utf8(&text)
        .ok()
        .and_then(|t| t.lines().next())
        .and_then(|l| l.strip_prefix("# "))
        .map(|r| format!(" ({r})"))
        .unwrap_or_default();
    println!("convert: appended {} bytes to {path}{reason}", text.len());
    Ok(())
}

fn cmd_convert(a: ConvertArgs<'_>) -> Result<PathBuf> {
    use std::io::Read;
    let ConvertArgs {
        src,
        id,
        stub,
        secret,
        trust,
        name_ov,
        version_ov,
        entry_ov,
        icon_ov,
        perms_ov,
        wm_class_ov,
        appends,
        update_url,
        update_info,
        previous,
        level,
        out,
    } = a;
    panpak_core::validate_app_id(id)?;
    if let Some(u) = update_info {
        if let Err(e) = panpak_core::updinfo::parse(u) {
            return Err(coded(ErrorCode::E5002, format!("--update-info: {e}")));
        }
    }
    let mut f = File::open(src)?;
    let len = f.metadata()?.len();
    // The image starts where the ELF of the runtime ends (PANPAK-FORMAT.md §7.9); the runtime is read whole, up to 64 MiB.
    let mut probe = Vec::new();
    std::io::Read::by_ref(&mut f)
        .take(panpak_core::appimage::HEAD_MAX)
        .read_to_end(&mut probe)?;
    let image_kind =
        panpak_core::appimage::image_of(&probe, len).map_err(|e| anyhow::anyhow!("{e}"))?;
    let off = match image_kind {
        panpak_core::appimage::Image::Squashfs(off) => {
            println!("convert: squashfs 4 image at the end of the runtime, offset {off}");
            off
        }
        panpak_core::appimage::Image::Dwarfs(off) => {
            if panpak_core::appimage::runtime_end(&probe) == Some(off) {
                println!("convert: DwarFS image at the end of the runtime, offset {off}");
            } else {
                println!("convert: DwarFS image at offset {off}; the small image before it only describes the app");
            }
            off
        }
    };
    // Where the author publishes the updates of the original file (section 3.1.15): from --update-info, else from the `.upd_info` section of the
    // runtime of the AppImage, kept only when it follows the rules.
    let update_info: Option<String> = match update_info {
        Some(u) => Some(u.to_string()),
        None => match panpak_core::updinfo::read_section(&probe[..off as usize]) {
            Some(u) => match panpak_core::updinfo::parse(&u) {
                Ok(_) => Some(u),
                Err(e) => {
                    eprintln!(
                        "panpak convert: note: update information of the AppImage not kept ({e}): {}",
                        u.escape_debug()
                    );
                    None
                }
            },
            None => None,
        },
    };
    let mut img = image::Image::open(src, &image_kind)?;
    let nodes = img.nodes()?;

    // The tree is a private folder (mkdtemp, 0700) that goes away with `tmp`, on every way out (outfile.rs). Everything written below it goes
    // through folder descriptors that never follow a link (treewriter.rs): the AppImage is untrusted input.
    // The index says how many entries there are, how large the files are and how deep the paths go: it is checked before a folder is made. Then the work folder is on disk (the cache of the
    // user), never the temporary folder, which is often in memory.
    // Every path of the AppImage, and whether it is a link: a relative interpreter is checked against them while the files are written (below).
    let paths = check_image_index(&mut img, &nodes)?;
    let work = treewriter::work_dir(dirs::cache_dir().as_deref(), "convert")?;
    // What a conversion that was killed left behind goes first; this one is held until its process ends, however it ends.
    outfile::HeldDir::abandoned(&work, false);
    let tmp = outfile::HeldDir::new_in(&work)?;
    let tree = tmp.path().to_path_buf();
    let mut tw = treewriter::TreeWriter::new(&tree)?;
    let mut dropped_links: Vec<(PathBuf, String)> = Vec::new();
    let mut made_links: Vec<PathBuf> = Vec::new();
    let (mut interp_rewritten, mut interp_left): (Vec<PathBuf>, Vec<(PathBuf, String)>) =
        (Vec::new(), Vec::new());
    let mut interp_farm: Vec<(PathBuf, String)> = Vec::new();
    let mut interp_writable: Vec<(PathBuf, String)> = Vec::new();
    let mut helper_dropped = false;
    // Whether a relative interpreter may lead somewhere from the root of the tree: the path is in the AppImage, or a name on the way is a link
    // (not followed here: such a path is left as it is).
    let leads_somewhere =
        |p: &Path| p.ancestors().any(|a| paths.get(a) == Some(&true)) || paths.contains_key(p);
    // The desktop file of the AppImage is the first one at its root, in the order of the paths.
    let desktop: Option<PathBuf> = nodes
        .iter()
        .find(|n| {
            n.path.extension().is_some_and(|e| e == "desktop")
                && n.path.parent().is_some_and(|p| p.as_os_str().is_empty())
        })
        .map(|n| tree.join(&n.path));
    for i in img.write_order(&nodes) {
        let node = &nodes[i];
        let rel = node.path.as_path();
        match &node.kind {
            image::Kind::Dir => tw.make_dir(rel)?,
            // The helper of the sandbox of Chromium works only when it belongs to root with the setuid bit, which no file of a package has (PANPAK-FORMAT.md §7.9).
            image::Kind::File { .. } | image::Kind::Symlink(_)
                if rel
                    .file_name()
                    .is_some_and(|n| n == panpak_core::inner_sandbox::HELPER) =>
            {
                helper_dropped = true;
            }
            image::Kind::File { .. } => {
                let file = img.read(node, |r| tw.write_from(rel, r, node.mode))?;
                // A program that names its loader relative to the working folder (`.//usr/lib64/ld-linux-x86-64.so.2`) starts only from the root of the
                // tree; in the isolated view the tree is also at `/t`, so the interpreter is rewritten to that path, in place (PANPAK-FORMAT.md §7.4).
                match panpak_core::interp::rewrite(&file)
                    .with_context(|| format!("read the interpreter of {}", rel.display()))?
                {
                    panpak_core::interp::Rewrite::Rewritten => {
                        interp_rewritten.push(rel.to_path_buf())
                    }
                    panpak_core::interp::Rewrite::Left(i) => {
                        // A relative loader that is not in the AppImage: the start script chose it by changing the working folder. The program gets
                        // the loader of the farm, which is the loader of the glibc chosen for the tree (PANPAK-FORMAT.md §7.9).
                        match panpak_core::interp::relative_to_farm(
                            &file,
                            panpak_core::abi::FARM_LOADER,
                            leads_somewhere,
                        )
                        .with_context(|| format!("rewrite the interpreter of {}", rel.display()))?
                        {
                            Some(old) => interp_farm.push((rel.to_path_buf(), old)),
                            None => interp_left.push((rel.to_path_buf(), i)),
                        }
                    }
                    panpak_core::interp::Rewrite::Untouched => {
                        // A loader in a folder that the app writes (appimage-builder's AppRun copies the one it chose to /tmp at each start): the view does
                        // not start directly what the app wrote, so the program gets the loader of the farm (PANPAK-FORMAT.md §7.9).
                        if let Some(old) = panpak_core::interp::writable_to_farm(
                            &file,
                            panpak_core::abi::FARM_LOADER,
                        )
                        .with_context(|| format!("rewrite the interpreter of {}", rel.display()))?
                        {
                            interp_writable.push((rel.to_path_buf(), old));
                        }
                    }
                }
            }
            image::Kind::Symlink(link) => {
                // A link that points outside the tree (absolute, or climbing above the root) is not taken: the runtime refuses it, and it would point at
                // the files of the machine the AppImage was made on. It is listed below, and it stops the conversion when the app cannot do without it.
                if panpak_core::link_escapes(rel, &link.to_string_lossy()) {
                    dropped_links.push((rel.to_path_buf(), link.to_string_lossy().into_owned()));
                } else {
                    tw.symlink(rel, link)?;
                    made_links.push(rel.to_path_buf());
                }
            }
            image::Kind::Other => eprintln!("convert: skipping special node /{}", rel.display()),
        }
    }
    // `link_escapes` looks at one link by itself. Two links that are each inside can lead out together (`d/e/l -> ..` and `x -> d/e/l/../../secret`), and what
    // is read from the tree by path below (the desktop file, the icons, the entry) would follow them. Every link is checked again as the file system follows it.
    dropped_links.extend(tw.drop_escaping_links(&made_links)?);
    // From here every read of the tree goes through it (`treefs`): a path that leads out of it is refused by the open itself.
    let tree_fs = panpak_core::treefs::Tree::open(&tree)?;
    if !interp_rewritten.is_empty() {
        println!(
            "convert: the interpreter of {} program(s) was relative to the working folder (.//...) and now names the tree at {}/... (the app starts only in the isolated view)",
            interp_rewritten.len(),
            panpak_core::interp::TREE_LINK
        );
    }
    if let Some((_, old)) = interp_farm.first() {
        println!(
            "convert: the interpreter of {} program(s) named a loader relative to the working folder that is not in the AppImage ({old}, which its start script finds by changing folder) and now names the loader of the glibc chosen at start, {}",
            interp_farm.len(),
            panpak_core::abi::FARM_LOADER
        );
    }
    if let Some((_, old)) = interp_writable.first() {
        println!(
            "convert: {} program(s) pointed to a loader that the app writes at each start ({old}), which the isolated view does not run; they now use {}",
            interp_writable.len(),
            panpak_core::abi::FARM_LOADER
        );
    }
    if !interp_left.is_empty() {
        let shown: Vec<String> = interp_left
            .iter()
            .take(10)
            .map(|(p, i)| format!("{} -> {i}", p.display()))
            .collect();
        println!(
            "convert: NOTE: {} program(s) name a relative interpreter of another form, left as it is (such a program starts only from one folder): {}{}",
            interp_left.len(),
            shown.join(", "),
            if interp_left.len() > 10 { ", ..." } else { "" }
        );
    }
    // Parse .desktop: Name, Exec, X-AppImage-Version (not Version=: that is the version of the Desktop Entry specification).
    let mut dname: Option<String> = None;
    let mut dexec: Option<String> = None;
    let mut dexec_args: Vec<String> = Vec::new();
    let mut dver: Option<String> = None;
    let mut dwm: Option<String> = None;
    let mut dicon: Option<String> = None;
    let mut dmime = String::new();
    let mut dcategories = String::new();
    if let Some(d) = &desktop {
        let txt = match d.strip_prefix(&tree) {
            Ok(r) => read_desktop_file(&tree_fs, r)?,
            Err(_) => String::new(),
        };
        let mut in_entry = false;
        for line in txt.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_entry = line == "[Desktop Entry]";
                continue;
            }
            if !in_entry {
                continue;
            }
            if let Some(v) = line.strip_prefix("Name=") {
                dname = Some(v.to_string());
            } else if let Some(v) = line.strip_prefix("Exec=") {
                // Exec may have fixed arguments (e.g. `python3.8 -m mu`):
                // the first token is the binary, the rest goes in a wrapper.
                // Freedesktop field codes (%U, %F, ...) are dropped.
                let mut parts = v
                    .split_whitespace()
                    .map(|s| s.trim_matches('"'))
                    .filter(|s| !s.is_empty() && !s.starts_with('%'));
                dexec = Some(parts.next().unwrap_or("").to_string());
                dexec_args = parts.map(|s| s.to_string()).collect();
            } else if let Some(v) = line.strip_prefix("X-AppImage-Version=") {
                dver = Some(v.to_string());
            } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
                dwm = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Icon=") {
                dicon = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("MimeType=") {
                dmime = v.to_string();
            } else if let Some(v) = line.strip_prefix("Categories=") {
                dcategories = v.to_string();
            }
        }
    }
    // The start of a converted app is its `AppRun`, by its name at the root of the tree, as the runtime of the AppImage starts it, whatever `Exec=` names
    // (PANPAK-FORMAT.md §7.9). The arguments of `Exec=` are kept only when `Exec=` names the AppRun (Heroic: `AppRun --no-sandbox %U`), as a desktop
    // integrator starts it; when `Exec=` names another program, the AppRun starts that program itself and the arguments are not the AppRun's.
    let exec_names_apprun = dexec
        .as_deref()
        .is_some_and(|e| Path::new(e).file_name().is_some_and(|n| n == "AppRun"));
    // `--entry AppRun` says the same start by hand.
    let starts_apprun = entry_ov.is_none_or(|e| e == "AppRun");
    if starts_apprun && !exec_names_apprun {
        dexec_args.clear();
    }
    // The web engine of the app and whether it keeps its own sandbox (§7.9): `--no-sandbox` from `Exec=` would turn it off, so it is dropped.
    let says = webengine::says(&dcategories, &dmime);
    let engine = webengine::find(&nodes, says);
    let browser = engine == Some(webengine::App::Browser);
    if helper_dropped {
        println!(
            "convert: left out {}: it works only when the system installs it",
            panpak_core::inner_sandbox::HELPER
        );
    }
    // A terminal asks for full access to the computer (§3.1.14), whatever its name is. Not when the way it is made keeps it in the view: it would ask in vain.
    let terminal = says.terminal && !says.browser && perms_ov.is_none();
    let under_t =
        !(interp_rewritten.is_empty() && interp_farm.is_empty() && interp_writable.is_empty());
    let asks_full_access = terminal && !browser && !under_t;
    // An editor is not asked about: the person gives it full access when they want its terminal to be the one of the system.
    let editor =
        says.ide && !says.terminal && !says.browser && !browser && !under_t && perms_ov.is_none();
    let only = if asks_full_access {
        "only the protection of Panpak, and none after a yes to full access"
    } else {
        "only the protection of Panpak"
    };
    let own_sandbox = match engine {
        // With a file of permissions the file decides.
        _ if perms_ov.is_some() => false,
        Some(webengine::App::Browser | webengine::App::Undeclared | webengine::App::Qt) => true,
        Some(webengine::App::Electron) => {
            match webengine::signs(&nodes, |p| tree_fs.open_regular(p))
                .context("read the code of the app")?
            {
                webengine::Signs::Some => true,
                webengine::Signs::None => {
                    println!("convert: NOTE: Electron app whose code shows no page with a sandbox: its web pages have {only}");
                    false
                }
                webengine::Signs::TooLarge => {
                    println!("convert: NOTE: Electron app with too much code to look for the use of its sandbox: its web pages have {only}");
                    false
                }
            }
        }
        Some(webengine::App::Embedded) => {
            println!("convert: NOTE: the app carries a web engine (not a browser, nor Electron): its web pages have {only}");
            false
        }
        None => false,
    };
    let mut had_no_sandbox = false;
    if browser || own_sandbox {
        let before = dexec_args.len();
        dexec_args.retain(|a| !panpak_core::inner_sandbox::is_switch(a, "--no-sandbox"));
        had_no_sandbox = dexec_args.len() != before;
        if had_no_sandbox {
            println!("convert: NOTE: dropped --no-sandbox from Exec=: it turns off the page sandbox of the app (PANPAK-FORMAT.md §7.9)");
        }
    }
    let mut entry = if let Some(e) = entry_ov {
        println!("convert: entry {e}, set with --entry");
        e.to_string()
    } else if tree_fs.symlink_metadata(Path::new("AppRun")).is_ok()
        || dropped_links.iter().any(|(p, _)| p == Path::new("AppRun"))
    {
        "AppRun".to_string()
    } else {
        anyhow::bail!("the AppImage has no AppRun at its root (use --entry)");
    };
    if entry_ov.is_none() && appends.is_empty() && only_describes(&nodes, &tree_fs) {
        anyhow::bail!("the AppImage has no program to start: beside its AppRun, a script, it has only what describes an app (a desktop file, icons). If that script is the whole app, convert it with --entry AppRun");
    }
    if !dropped_links.is_empty() {
        let shown: Vec<String> = dropped_links
            .iter()
            .take(10)
            .map(|(p, t)| format!("{} -> {t}", p.display()))
            .collect();
        println!(
            "convert: NOTE: {} symbolic link(s) point outside the AppImage and were not taken (the runtime refuses them): {}{}",
            dropped_links.len(),
            shown.join(", "),
            if dropped_links.len() > 10 { ", ..." } else { "" }
        );
        if let Some(why) = indispensable_dropped_link(&tree, &dropped_links, &entry)? {
            anyhow::bail!("{why}");
        }
    }
    if let Some((link, script)) = dexec
        .as_deref()
        .filter(|_| entry_ov.is_none())
        .and_then(|command| link_past_start_script(&tree_fs, command))
    {
        use std::os::unix::ffi::OsStrExt;
        tw.replace_link(&link, &script)?;
        println!(
            "convert: NOTE: {} led to {}.bin, past the start script beside it, which starts the app again when it asks for it: now it leads to the script (if the app does not open, convert it again with --entry AppRun, which leaves the link as it is)",
            printable(link.as_os_str().as_bytes()),
            printable(script.as_os_str().as_bytes())
        );
    }
    for (path, file) in appends {
        append_to_tree_file(&mut tw, &tree, path, file)?;
    }
    // The entry of the AppRun goes through a wrapper that sets APPDIR to the root of the tree, as the AppImage launcher does; so does a non-ELF entry given
    // with --entry. Nothing else of the AppImage launcher: APPIMAGE would name a file that does not exist (the tree is not an AppImage, and an app that
    // sees it may try to update or integrate itself), ARGV0 and OWD describe one start of the launcher (the same rule as for the recorded environment,
    // PANPAK-FORMAT.md §7.5). No cd: the app starts in the folder of the person. A static AppRun gets no LD_LIBRARY_PATH (below).
    {
        let mut magic = [0u8; 4];
        let is_elf = tree_fs
            .open_regular(Path::new(&entry))
            .and_then(|mut f| {
                use std::io::Read;
                f.read_exact(&mut magic).map(|_| magic == *b"\x7fELF")
            })
            .unwrap_or(false);
        // A static AppRun (an ELF with no program interpreter) loads no library, and an old static glibc crashes before `main` on the `$ORIGIN` of the
        // runtime's library path (bauh 0.10.7, appimage-builder; PANPAK-FORMAT.md §7.9): it starts without one, as it starts outside Panpak. What it
        // starts gets the environment it gives.
        let static_start = starts_apprun
            && is_elf
            && tree_fs
                .open_regular(Path::new(&entry))
                .ok()
                .and_then(|f| panpak_core::interp::read(&f).ok())
                .is_some_and(|i| i.is_none());
        if static_start {
            println!("convert: NOTE: the AppRun is statically linked: it runs without the runtime library path, as outside Panpak");
        }
        if !dexec_args.is_empty() {
            // Quote arguments for sh (no creative eval).
            let quoted: Vec<String> = dexec_args
                .iter()
                .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
                .collect();
            let wrap = exec_wrapper(&entry, &quoted, static_start);
            tw.replace_file(Path::new("bin/.panpak-exec"), wrap.as_bytes(), 0o755)?;
            entry = "bin/.panpak-exec".to_string();
        } else if !is_elf || starts_apprun {
            tw.replace_file(
                Path::new("bin/.panpak-run"),
                appdir_wrapper(&entry, static_start).as_bytes(),
                0o755,
            )?;
            entry = "bin/.panpak-run".to_string();
        }
    }
    let printing = detects_libcups(&tree)?;
    let name = name_ov
        .map(|s| s.to_string())
        .or(dname)
        .unwrap_or_else(|| id.to_string());
    let version = match version_ov {
        Some(v) => v.to_string(),
        None => {
            let desktop_name = desktop
                .as_deref()
                .and_then(|d| d.file_name())
                .and_then(|n| n.to_str());
            let found = AppImageVersions {
                appstream: appstream_version(&tree, desktop_name),
                desktop: dver.as_deref().and_then(version_of_appimage_key),
                file_name: version_of_file_name(&src_name_of(src)),
            };
            match found.first() {
                Some((v, source)) => {
                    println!("convert: version {v} (from {source})");
                    v
                }
                None => {
                    let v = conversion_date_version(std::time::SystemTime::now());
                    println!("convert: NOTE: no version found in X-AppImage-Version, the file name or AppStream: the app is shown with \"Unknown version\" (set one with --version)");
                    v
                }
            }
        }
    };
    let shown = if panpak_core::made_form(&version) {
        "unknown"
    } else {
        version.as_str()
    };
    println!("convert: entry={entry} name={name} version={shown}");
    let sk = parse_secret(secret)?;
    let key = format!(
        "ed25519:{}",
        panpak_core::hex(sk.verifying_key().as_bytes())
    );
    // Provenance: SHA-256 of the original AppImage, streaming (OB2).
    // The converted package is never signed by the upstream author.
    let src_sha256 = {
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        let mut sf = File::open(src)?;
        let mut buf = [0u8; 65536];
        loop {
            use std::io::Read;
            let n = sf.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        panpak_core::hex(&h.finalize())
    };
    let src_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    // Strings from the AppImage (names, versions, paths) go through the TOML
    // serializer: a quote or a newline in them must not add keys or sections.
    let q = toml_str;
    let mut toml = format!(
        "[app]\nid = {}\nname = {}\nversion = {}\nentry = {}\n",
        q(id),
        q(&name),
        q(&version),
        q(&entry)
    );
    if let Some(file) = perms_ov {
        // The converter says what the app is given: the file replaces the defaults below. An app that needs X11 and is given no x11 is said, not silently left to fail.
        let declared = read_permissions_file(file)?;
        if !declared.contains("x11") {
            eprintln!("panpak convert: NOTE: {} does not declare x11, which converted apps get by default: if the app uses X11 it will not open a window", file.display());
        }
        if printing && !declared.contains("printing") {
            eprintln!("panpak convert: WARNING: this app uses libcups and {} does not declare printing: it will not be able to print", file.display());
        }
        let asks: toml::Table = declared.parse()?;
        ensure!(
            !(browser || says.browser)
                || asks.get("permissions").and_then(|p| p.get("host")).is_none_or(|h| h.as_str() == Some("never")),
            "{}: a web browser does not get full access to the computer (permissions.host): it always runs in the isolated view",
            file.display()
        );
        if browser && !declared.contains("inner_sandbox") {
            eprintln!("panpak convert: NOTE: the AppImage carries a web browser and {} does not declare inner_sandbox = \"chromium\": without it the browser stops before opening a window", file.display());
        }
        toml.push_str(&declared);
    } else {
        // What a converted app gets when the converter declares nothing (PANPAK-FORMAT.md §7.9): the personal folders, the network, sound,
        // notifications and printing, as an AppImage that sees the home and the network would use them; the rest through the file dialog.
        // X11 too, as an AppImage has it: each toolkit chooses as it does outside Panpak, Wayland first where the environment below says so.
        toml.push_str(CONVERTED_DEFAULT_PERMISSIONS);
        if asks_full_access {
            toml.push_str("host = \"always\"\n");
            let text = panpak_core::i18n::tr(panpak_core::messages::FULL_ACCESS_CONVERT);
            println!(
                "{}",
                panpak_core::i18n::fill(&text, &[("name", remove::clean(&name))])
            );
        } else if editor {
            toml.push_str("host = \"on-request\"\n");
        } else if terminal && under_t {
            println!("convert: NOTE: a terminal that stays in the isolated view, since its programs find their loader only there: its shell does not see all the files of the person, and commands such as sudo do not work");
        }
        if own_sandbox {
            use panpak_core::inner_sandbox::Else;
            let otherwise = match (browser, had_no_sandbox) {
                (true, _) => Else::Ask,
                (false, true) => Else::NoSandbox,
                (false, false) => Else::AsItIs,
            };
            toml.push_str(&format!(
                "inner_sandbox = \"chromium\"\ninner_sandbox_else = \"{}\"\n",
                otherwise.name()
            ));
            println!(
                "convert: NOTE: {} found: it can run its own page sandbox (inner_sandbox = \"chromium\", PANPAK-FORMAT.md §7.9){}; {}",
                if browser { "web browser" } else { "app with web pages" },
                if asks_full_access { "" } else { ", only in the isolated view" },
                if browser {
                    "it is closed, and the person asked, when that sandbox does not come on".into()
                } else {
                    format!("where that sandbox cannot start, the app opens anyway, with {only}")
                }
            );
        }
        for d in ["documents", "pictures", "music", "videos", "download"] {
            toml.push_str(&format!(
                "[[permissions.xdg_dirs]]\nname = \"{d}\"\naccess = \"rw\"\n"
            ));
        }
        toml.push_str(CONVERTED_LAUNCH_ENV);
    }
    // The window class and the icons: the desktop groups windows by the class and shows the icon in the menu.
    let mut desktop_keys = String::new();
    // `--wm-class`: the class that the converter knows the app's windows have, when the one in its desktop file is not it (the class that the desktop sees is the one the window sets).
    if let Some(w) = wm_class_ov {
        ensure_code!(panpak_core::valid_wm_class(w), ErrorCode::E5002, "convert: --wm-class {w:?} is not a plain window class (1 to 100 letters, digits, `.`, `_`, `+`, `-`)");
        dwm = Some(w.to_string());
    }
    match dwm.as_deref() {
        Some(w) if panpak_core::valid_wm_class(w) => {
            desktop_keys.push_str(&format!("wm_class = {}\n", q(w)));
        }
        Some(w) => eprintln!("panpak convert: WARNING: StartupWMClass {w:?} in the desktop file is not a plain window class; not used"),
        None => eprintln!("panpak convert: WARNING: the desktop file has no StartupWMClass; the desktop may not group the app's windows under its entry (set [desktop] wm_class in panpak.toml if you know the class)"),
    }
    // The MIME types of the original entry, so that the desktop offers the app for those files.
    if asks_full_access && !dmime.trim().is_empty() {
        println!("convert: the types of file and address of the desktop file are left out: another app could have the terminal open what it likes");
        dmime.clear();
    }
    let (mimes, left) = panpak_core::mime_types_from_desktop(&dmime);
    let host_by_file = toml.parse::<toml::Table>().is_ok_and(|t| {
        t.get("permissions")
            .and_then(|p| p.get("host"))
            .is_some_and(|h| h.as_str() == Some("always"))
    });
    if host_by_file && !asks_full_access && !mimes.is_empty() {
        eprintln!("convert: WARNING: the app opens types of file or address (its desktop file), so it cannot have full access to the computer (permissions.host) and nobody will be asked (PANPAK-FORMAT.md §3.1.14)");
    }
    if !mimes.is_empty() {
        let list: Vec<String> = mimes.iter().map(|m| q(m)).collect();
        desktop_keys.push_str(&format!("mime_types = [{}]\n", list.join(", ")));
    }
    for l in left {
        eprintln!("panpak convert: note: MimeType not copied: {l}");
    }
    // The icons are not written to the tree: they are read (links followed only inside the tree) and handed to `pack` in memory.
    let mut icons = Vec::new();
    if let Some(f) = icon_ov {
        let data = read_icon_input(f).with_context(|| format!("--icon {}", f.display()))?;
        let label = f.display().to_string();
        icons.push(IconInput { label, data });
    }
    // The icon of the app also when the one that was given cannot be used.
    if app_icon::choose("", icons.clone()).0.is_empty() {
        let (found, notes) = find_appimage_icons(&tree_fs, dicon.as_deref());
        for n in notes {
            eprintln!("panpak convert: note: icon not used: {n}");
        }
        icons = found;
    }
    if !desktop_keys.is_empty() {
        toml.push_str("[desktop]\n");
        toml.push_str(&desktop_keys);
    }
    toml.push_str(&format!(
        "[origin]\nconverted_from = {}\nversion = {}\nsha256 = {}\nsigned_by_upstream = false\n",
        q(&src_name),
        q(&version),
        q(&src_sha256)
    ));
    if let Some(u) = &update_info {
        toml.push_str(&format!("update_info = {}\n", q(u)));
    }
    toml.push_str(&format!("[update]\nkey = {}\n", q(&key)));
    if let Some(u) = update_url {
        ensure!(
            u.starts_with("https://") || u.starts_with("http://127.0.0.1"),
            "--update-url must be an https:// address (http:// only on 127.0.0.1, for tests)"
        );
        toml.push_str(&format!("url = {}\n", q(u)));
    }
    tw.replace_file(Path::new("panpak.toml"), toml.as_bytes(), 0o644)?;
    // The links that make the library path of the app valid for its own programs only (PANPAK-FORMAT.md section 7.1).
    panpak_core::libpath::make_links(&tree, id, &mut |p, t| tw.symlink(p, Path::new(t)))?;
    cmd_pack(
        &tree,
        stub,
        secret,
        trust,
        out,
        icons,
        previous.map_or(Previous::Installed, Previous::File),
        level,
        true,
    )
}

/// Read an icon file that is going to be normalized, refusing one that is too large before it is read (a link is
/// resolved by the callers).
fn read_icon_input(path: &Path) -> Result<Vec<u8>> {
    read_icon_from(File::open(path)?)
}

/// The most of a desktop file of an AppImage that `convert` reads (a real one is a few KiB): 1 MiB, the size the error names.
const DESKTOP_FILE_MAX: u64 = 1 << 20;

/// The desktop file at `rel`, read through the tree and at most `DESKTOP_FILE_MAX` bytes: a larger one is an error. One that cannot be
/// opened (a link that leads out, a loop) is read as empty, as a missing one.
fn read_desktop_file(tree: &panpak_core::treefs::Tree, rel: &Path) -> Result<String> {
    use std::io::Read;
    let Ok(f) = tree.open_regular(rel) else {
        return Ok(String::new());
    };
    let mut b = Vec::new();
    f.take(DESKTOP_FILE_MAX + 1).read_to_end(&mut b)?;
    if b.len() as u64 > DESKTOP_FILE_MAX {
        anyhow::bail!("{}: the desktop file is larger than 1 MiB", rel.display());
    }
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// `read_icon_input` of a file already open.
fn read_icon_from(f: File) -> Result<Vec<u8>> {
    use std::io::Read;
    ensure!(f.metadata()?.is_file(), "not a regular file");
    let mut data = Vec::new();
    f.take(panpak_icon::MAX_INPUT as u64 + 1)
        .read_to_end(&mut data)?;
    icon_input(data)
}

/// The bytes of an icon, read one further than the most that is taken.
fn icon_input(data: Vec<u8>) -> Result<Vec<u8>> {
    ensure!(
        data.len() <= panpak_icon::MAX_INPUT,
        "larger than {} MiB",
        panpak_icon::MAX_INPUT / (1024 * 1024)
    );
    Ok(data)
}

/// A signed package is read tolerantly, so fields this panpak does not know are ignored: say so once, without stopping.
fn warn_unknown_fields(keys: &[String]) {
    if !keys.is_empty() {
        eprintln!(
            "WARNING: this package uses fields that this version of panpak does not know ({}); they are ignored. Update panpak: `panpak install-runtime <release.tar.gz> --release-key <key>`",
            keys.join(", ")
        );
    }
}

/// "removed the chunks tEXt (2), cHRM".
fn dropped_note(dropped: &[(String, usize)]) -> String {
    let list: Vec<String> = dropped
        .iter()
        .map(|(k, c)| {
            if *c > 1 {
                format!("{k} ({c})")
            } else {
                k.clone()
            }
        })
        .collect();
    format!(
        "removed the chunks {} (the pixels are not touched)",
        list.join(", ")
    )
}

/// The names to look for an icon under, in order: an entry may say `Icon=app.png` for the icon `app` (the names of icon themes have no such end).
fn icon_names(icon: Option<&str>) -> impl Iterator<Item = &str> {
    let short = icon.and_then(|n| {
        let mut ends = [".png", ".svg", ".svgz", ".xpm"].iter();
        ends.find_map(|e| n.strip_suffix(e))
    });
    short.into_iter().chain(icon).filter(|n| !n.is_empty())
}

/// The pictures for the icon of an AppImage, for `app_icon::choose`: `.DirIcon`, then the files of the name that the desktop file gives, at the root, in the `hicolor`
/// sizes and in `pixmaps`, in this fixed order. Nothing is written. A link is followed only inside the tree (also one in a folder on the way, `usr -> .`); a file that
/// leaves it is not read, and the second list says so.
fn find_appimage_icons(
    tree: &panpak_core::treefs::Tree,
    icon_name: Option<&str>,
) -> (Vec<IconInput>, Vec<String>) {
    let sizes = ["usr/share/icons/hicolor", "share/icons/hicolor"].map(Path::new);
    let sizes = sizes[usize::from(!tree.is_dir(sizes[0]))];
    // In name order, so that the same AppImage always gives the same package.
    let mut names = tree.read_dir(sizes).unwrap_or_default();
    names.sort();
    let mut places = vec![PathBuf::new()];
    places.extend(names.iter().map(|d| sizes.join(d).join("apps")));
    places.push("usr/share/pixmaps".into());
    let files = |n: &str| -> Vec<PathBuf> {
        let all = (places.iter())
            .flat_map(|p| ["png", "svg", "svgz"].map(|e| p.join(format!("{n}.{e}"))));
        all.filter(|f| tree.symlink_metadata(f).is_ok()).collect()
    };
    let plain = icon_names(icon_name).filter(|n| !n.contains('/'));
    let mut names = plain.map(files);
    let mut cands = vec![PathBuf::from(".DirIcon")];
    // The first name that has a file.
    cands.extend(names.find(|f| !f.is_empty()).unwrap_or_default());
    cands.truncate(64); // of up to 4 MiB each: an AppImage can have as many links to one file as it likes
    let (mut found, mut notes) = (Vec::new(), Vec::new());
    for rel in cands.iter().filter(|c| tree.symlink_metadata(c).is_ok()) {
        let label = rel.display().to_string();
        let data = match tree.open_file(rel) {
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                Err("points outside the tree".into())
            }
            Err(e) => Err(e.to_string()),
            Ok(f) => read_icon_from(f).map_err(|e| format!("{e:#}")),
        };
        match data {
            Ok(data) => found.push(IconInput { label, data }),
            Err(e) => notes.push(format!("{label}: {e}")),
        }
    }
    (found, notes)
}

/// A TOML basic string, quoted and escaped.
fn toml_str(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// The line of `doctor` for a converted Chromium browser (PANPAK-FORMAT.md §7.9): it runs its own sandbox with the shapes of the browsers.
fn converted_own_sandbox_line(man: &panpak_core::Manifest) -> Option<String> {
    let p = panpak_core::inner_sandbox::of(man)?;
    let what = if panpak_core::inner_sandbox::goes_on(man) {
        "app with web pages"
    } else {
        "web browser"
    };
    man.origin.is_some().then(|| format!(
        "NOTE own sandbox: {what} converted from an AppImage: it can run its own page sandbox (inner_sandbox = \"{}\"), only in the isolated view; panpak inspect shows whether it does",
        p.name
    ))
}

/// True for an app that gets X11 in this session.
fn has_x11(man: &panpak_core::Manifest) -> bool {
    let man = panpak_core::host::seen_here(man);
    man.permissions.as_ref().is_some_and(|p| p.has_x11())
}

/// The sign for an app with the `x11` permission (PANPAK-FORMAT.md §9), as the stub reads it: the system's libxcb, then every copy of libxcb in the
/// tree (`entries`, `xcbpath::app_copies`), whose bytes `read` gives (`x11_sign_of`). `None` for an app without the permission.
fn x11_sign(
    man: &panpak_core::Manifest,
    entries: Option<&[panpak_core::Entry]>,
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Option<panpak_core::xcbpath::Sign> {
    has_x11(man).then(|| {
        x11_sign_of(
            panpak_core::xcbpath::of_system(&panpak_core::abi::host_libs()),
            entries,
            read,
        )
    })
}

/// Whether X11 opens for the app the abstract sockets that Panpak closes to the others here: a kernel that can close them, and a libxcb that cannot do without them.
fn x11_opens_sockets(x11: Option<panpak_core::xcbpath::Sign>) -> bool {
    x11.is_some_and(|s| !s.reads_path())
        && panpak_core::detect_abi().is_ok_and(|a| a >= landlock::ABI::V6)
}

/// A version whose files are in the store: its manifest, its root and its index.
type InStore<'a> = (&'a panpak_core::Manifest, &'a [u8; 32], &'a [u8]);

/// Whether the change from `old` to `new` makes an X11 app reach the abstract sockets of the session, which it could not before (PANPAK-FORMAT.md §9). Only the files of the
/// two versions tell, and the libxcb of the system, so nothing is kept: it is asked again each time that a staged version is shown or applied. A start with nothing staged
/// never asks it.
fn opens_more_sockets(store: &Path, old: InStore, new: InStore) -> bool {
    // In any session: the update is asked about once.
    let may = |m: &panpak_core::Manifest| {
        m.permissions
            .as_ref()
            .is_some_and(|p| p.has_x11() || p.x11_fallback())
    };
    may(old.0)
        && may(new.0)
        && panpak_core::detect_abi().is_ok_and(|a| a >= landlock::ABI::V6)
        && more_sockets_open(
            panpak_core::xcbpath::of_system(&panpak_core::abi::host_libs()),
            store,
            old,
            new,
        )
}

/// `opens_more_sockets` for two X11 versions, on a kernel that can close the sockets and with the libxcb `system`. What cannot be read of the new version counts as open, and
/// of the old one as closed: then the person is asked.
fn more_sockets_open(
    system: panpak_core::xcbpath::Sign,
    store: &Path,
    old: InStore,
    new: InStore,
) -> bool {
    // Without the network of the computer an app has abstract sockets of its own.
    let shares = |m: &panpak_core::Manifest| panpak_core::network_requested(m.permissions.as_ref());
    let open = |(man, root, index): InStore, unread: bool| {
        if !shares(man) {
            return false;
        }
        let Ok((_, entries)) = panpak_core::parse_index(index) else {
            return unread;
        };
        let mut all_read = true;
        let mut read = read_from_store_tree(store.join("trees").join(panpak_core::hex(root)));
        let sign = x11_sign_of(system, Some(&entries), &mut |p| {
            let b = read(p);
            all_read &= b.is_some();
            b
        });
        if all_read {
            !sign.reads_path()
        } else {
            unread
        }
    };
    open(new, true) && !open(old, false)
}

/// `opens_more_sockets` for the version that is staged over the installed one now; false when nothing is staged or a record cannot be read (then nothing is applied).
fn staged_opens_more_sockets(appdir: &Path) -> bool {
    let open = |p: PathBuf| panpak_core::record::open_verified(&p).ok();
    let old = panpak_core::durable::resolve_link(&appdir.join("current"))
        .ok()
        .and_then(open);
    let new = panpak_core::pending::staged_record(appdir).and_then(open);
    let store = appdir.parent().and_then(Path::parent);
    match (store, old, new) {
        (Some(s), Some(o), Some(n)) => opens_more_sockets(
            s,
            (&o.manifest, &o.footer.root, &o.raw_index),
            (&n.manifest, &n.footer.root, &n.raw_index),
        ),
        _ => false,
    }
}

/// `x11_sign` from the system's sign. A copy that `read` cannot give (the files of the version are not here yet) or that is larger than
/// `xcbpath::MAX_SIZE` counts as unreadable, and an index that could not be read (`entries` is `None`) as a copy without the sign: a line never
/// says that the scope stays on without having read every copy.
fn x11_sign_of(
    system: panpak_core::xcbpath::Sign,
    entries: Option<&[panpak_core::Entry]>,
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> panpak_core::xcbpath::Sign {
    use panpak_core::xcbpath::{self, Sign};
    if !system.reads_path() {
        return system;
    }
    let Some(entries) = entries else {
        return Sign::AppCopy;
    };
    xcbpath::for_app(system, &xcbpath::app_copies(entries), |c| match read(c) {
        Some(b) if b.len() as u64 <= xcbpath::MAX_SIZE => xcbpath::sign_of_bytes(&b),
        _ => Sign::Unreadable,
    })
}

/// A file of a package file, for `x11_sign`.
fn read_from_package<'a>(
    f: &'a mut fs::File,
    raw_index: &'a [u8],
) -> impl FnMut(&str) -> Option<Vec<u8>> + 'a {
    move |p| {
        panpak_core::read_package_file(f, raw_index, p, panpak_core::xcbpath::MAX_SIZE as usize)
            .ok()
    }
}

/// A file of a tree of the store, for `x11_sign`: only when the tree is complete, and through `treefs` (a link out of the tree is not followed).
fn read_from_store_tree(tree: PathBuf) -> impl FnMut(&str) -> Option<Vec<u8>> {
    move |p| {
        use std::io::Read;
        if !tree.join(".complete").exists() {
            return None;
        }
        let t = panpak_core::treefs::Tree::open(&tree).ok()?;
        let mut b = Vec::new();
        t.open_file(Path::new(p))
            .ok()?
            .take(panpak_core::xcbpath::MAX_SIZE + 1)
            .read_to_end(&mut b)
            .ok()?;
        Some(b)
    }
}

/// The line of `doctor` for an app that has the `x11` permission (every converted app has it, PANPAK-FORMAT.md §7.9), with whether the scope of
/// abstract sockets stays on (`sign` of the system's libxcb, §9).
fn x11_doctor_line(
    man: &panpak_core::Manifest,
    sign: panpak_core::xcbpath::Sign,
) -> Option<String> {
    has_x11(man).then(|| {
        let base = "NOTE X11: this app can see and control other X11 apps (not Wayland windows), read what you type in them, and read what you copy in any app, at any time";
        if sign.reads_path() {
            format!("{base}; abstract sockets stay isolated (it uses the display socket path)")
        } else {
            format!("{base}; abstract sockets are not isolated: {}", sign.why_not())
        }
    })
}

/// What starts a converted app, for `doctor` (PANPAK-FORMAT.md §7.9): the AppRun of the AppImage, or the program that `Exec=` names. The wrappers
/// `bin/.panpak-run` and `bin/.panpak-exec` are read for the file they run.
fn converted_start(tree: &panpak_core::treefs::Tree, entry: &str) -> String {
    use std::io::Read;
    // A file of the package, read outside the sandbox: at most the size of the wrappers that `convert` writes, and only a plain path of the tree
    // is printed (no control byte reaches the terminal).
    let runs = if entry == "bin/.panpak-run" || entry == "bin/.panpak-exec" {
        tree.open_regular_nofollow(Path::new(entry))
            .ok()
            .and_then(|f| {
                let mut b = Vec::new();
                f.take(4096).read_to_end(&mut b).ok()?;
                let t = String::from_utf8_lossy(&b).into_owned();
                t.lines().find_map(|l| {
                    l.strip_prefix("exec \"$TREE\"/").map(|r| {
                        r.split_whitespace()
                            .next()
                            .unwrap_or("")
                            .trim_matches('\'')
                            .to_string()
                    })
                })
            })
            .filter(|w| {
                !w.is_empty()
                    && !w.chars().any(char::is_control)
                    && panpak_core::safe_path(w).is_ok()
            })
            .unwrap_or_else(|| entry.to_string())
    } else {
        entry.to_string()
    };
    if runs == "AppRun" {
        "start: the AppRun of the AppImage, as the AppImage starts".to_string()
    } else {
        format!("start: {runs}, not the AppImage's AppRun (set with --entry, or picked from the desktop file by an older convert)")
    }
}

/// The command of `Exec=`, when it is a link of `usr/bin` to a program `<dir>/<name>.bin` and `<dir>/<name>`, beside it, is an executable regular file that
/// starts with `#!`: the link, and its text without `.bin`. The authors of such an app start it with the script. LibreOffice's runs `oosplash`, which starts
/// `soffice.bin` again when it ends with status 81 or 79; the binary by itself ends, with no window, at the first start with a new profile (PANPAK-FORMAT.md §7.9).
fn link_past_start_script(
    tree: &panpak_core::treefs::Tree,
    command: &str,
) -> Option<(PathBuf, PathBuf)> {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    if command.is_empty() || command.contains('/') {
        return None;
    }
    // A folder that is a link itself (`usr -> .`) is left as it is: nothing is written through a link.
    let bin = Path::new("usr/bin");
    let link = bin.join(command);
    if tree.real_path(bin).ok()? != bin || !tree.symlink_metadata(&link).ok()?.is_symlink() {
        return None;
    }
    let text = tree
        .read_link(&link)
        .ok()?
        .to_str()?
        .strip_suffix(".bin")?
        .to_string();
    let program = tree.real_path(&link).ok()?;
    let script = PathBuf::from(program.to_str()?.strip_suffix(".bin")?);
    let there = tree.real_path(&bin.join(&text)).ok()?;
    let md = tree.symlink_metadata(&script).ok()?;
    if there != script || !md.is_file() || md.permissions().mode() & 0o111 == 0 {
        return None;
    }
    let mut head = [0u8; 2];
    tree.open_regular(&script)
        .ok()?
        .read_exact(&mut head)
        .ok()?;
    (head == *b"#!").then(|| (link, PathBuf::from(text)))
}

/// `bin/.panpak-run` for the AppRun, and for an entry given with `--entry` that is not an ELF program: `APPDIR` is the root of the tree, and nothing
/// else of the AppImage launcher; with `no_library_path`, no `LD_LIBRARY_PATH` (a static AppRun, PANPAK-FORMAT.md §7.9).
fn appdir_wrapper(entry: &str, no_library_path: bool) -> String {
    format!("#!/bin/sh\n# Generated by `panpak convert`: APPDIR, as the AppImage launcher sets it.\nHERE=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nTREE=${{HERE%/bin}}\nexport APPDIR=\"$TREE\"\n{}exec \"$TREE\"/{} \"$@\"\n", no_library_path_line(no_library_path), sh_quote(entry))
}

/// The line of a wrapper that starts a static AppRun: no `LD_LIBRARY_PATH` (PANPAK-FORMAT.md §7.9).
fn no_library_path_line(no_library_path: bool) -> &'static str {
    if no_library_path {
        "# A static start program: no library path of the runtime, as outside Panpak.\nunset LD_LIBRARY_PATH\n"
    } else {
        ""
    }
}

/// The version of a converted app from `X-AppImage-Version=` of its desktop file (PANPAK-FORMAT.md §7.9): a value that starts with a digit, or with
/// `v` and a digit (the `v` is dropped), up to the first character that is not a digit or a dot, without dots at the end. `26.8.3.1.basic` gives
/// `26.8.3.1`, `v0.12.6` gives `0.12.6`; `autoUpdateMode.glibc2.17` gives nothing.
fn version_of_appimage_key(value: &str) -> Option<String> {
    let v = value.trim();
    let digit = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
    let v = match v.strip_prefix('v') {
        Some(rest) if digit(rest) => rest,
        _ => v,
    };
    if !digit(v) {
        return None;
    }
    let end = v
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(v.len());
    Some(v[..end].trim_end_matches('.').to_string())
}

/// The checks of the index of an AppImage's image before anything is written (`treewriter::Limits::check_index`: entries, bytes, the largest file),
/// and the limit of bytes that the DwarFS reader may unpack, from the bytes of the files. Returns every path and whether it is a link.
fn check_image_index(
    img: &mut image::Image,
    nodes: &[image::Node],
) -> Result<HashMap<PathBuf, bool>> {
    let (mut n_entries, mut n_bytes, mut n_largest) = (0u64, 0u64, 0u64);
    let mut paths: HashMap<PathBuf, bool> = HashMap::new();
    for node in nodes {
        n_entries += 1;
        treewriter::check_path(&node.path)?;
        paths.insert(
            node.path.clone(),
            matches!(node.kind, image::Kind::Symlink(_)),
        );
        if let image::Kind::File { len: n } = node.kind {
            n_bytes = n_bytes.saturating_add(n);
            n_largest = n_largest.max(n);
        }
    }
    treewriter::Limits::default().check_index(n_entries, n_bytes, n_largest)?;
    img.limit_unpacking(n_bytes);
    Ok(paths)
}

/// The permissions of a converted app when the converter gives no file of permissions (PANPAK-FORMAT.md §7.9); `x11` and the personal folders follow.
const CONVERTED_DEFAULT_PERMISSIONS: &str =
    "[permissions]\nnetwork = true\naudio = true\nnotifications = true\nprinting = true\nx11 = true\n";

/// The environment of a converted app when the converter gives no file of permissions (PANPAK-FORMAT.md §7.9): Wayland first, X11 when the toolkit has no
/// Wayland or the app forces X11, the same for every app (GTK and Electron choose by themselves).
const CONVERTED_LAUNCH_ENV: &str =
    "[launch.env]\nQT_QPA_PLATFORM = \"wayland;xcb\"\nSDL_VIDEODRIVER = \"wayland,x11\"\n";

/// The versions that an AppImage says of its app, each normalized as `version_of_appimage_key` does (PANPAK-FORMAT.md §7.9).
#[derive(Debug, Default)]
struct AppImageVersions {
    /// The newest release of the AppStream file of the app (the one that names its desktop file).
    appstream: Option<String>,
    /// `X-AppImage-Version=` of the desktop file.
    desktop: Option<String>,
    /// The first group of digits and dots in the name of the AppImage file.
    file_name: Option<String>,
}

impl AppImageVersions {
    /// The version of the first source that says one, in a fixed order (PANPAK-FORMAT.md §7.9): `X-AppImage-Version=`, written by the build tool, sometimes a build counter (bauh 0.10.7
    /// says 089, AppImageUpdate 255), which renaming the file does not change; the name of the file, which the author gives each release; the AppStream file, sometimes left behind (Krita 6.0.5 carries 5.3.5, MuseScore 4.7.8 4.6.5, Hydrogen 1.2.7
    /// 1.2.6). Only a version with a dot counts, which leaves the build counters out, and only one that `[app].version` takes (at most 64 bytes,
    /// §3.1). Returns the version and the name of its source.
    fn first(&self) -> Option<(String, &'static str)> {
        [
            (&self.desktop, "X-AppImage-Version in the desktop file"),
            (&self.file_name, "the file name"),
            (&self.appstream, "the AppStream file"),
        ]
        .into_iter()
        .find_map(|(v, source)| {
            v.as_ref()
                .filter(|v| v.contains('.') && v.len() <= 64)
                .map(|v| (v.clone(), source))
        })
    }
}

/// The line of `doctor` when the check of a converted tree's own glibc passed a bound (PANPAK-FORMAT.md §7.9): the app starts as before the check.
fn glibc_bound_note(what: &str) -> String {
    format!("NOTE glibc: the check whether this app can use the glibc of the system stopped at a bound ({what}); it starts with the glibc it carries (PANPAK-FORMAT.md §7.9)")
}

/// `bin/.panpak-exec`: runs `entry` with the fixed arguments of `Exec=` (each already quoted for sh) and the person's, with `APPDIR` set to the root
/// of the tree as the AppImage launcher sets it.
fn exec_wrapper(entry: &str, quoted: &[String], no_library_path: bool) -> String {
    format!("#!/bin/sh\n# Generated by `panpak convert`: fixed Exec arguments, and APPDIR as the AppImage launcher sets it.\nHERE=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nTREE=${{HERE%/bin}}\nexport APPDIR=\"$TREE\"\n{}exec \"$TREE\"/{} {} \"$@\"\n", no_library_path_line(no_library_path), sh_quote(entry), quoted.join(" "))
}

fn src_name_of(src: &Path) -> String {
    src.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The version in the name of an AppImage file: the first part, between `-` or `_`, that `version_of_appimage_key` reads and that has a dot
/// (`krita-6.0.5-x86_64.AppImage` gives 6.0.5; `x86_64` is no version; `LibreOffice-latest.standard.AppImage` gives none).
fn version_of_file_name(name: &str) -> Option<String> {
    let stem = name
        .strip_suffix(".AppImage")
        .or_else(|| name.strip_suffix(".appimage"))
        .unwrap_or(name);
    stem.split(['-', '_'])
        .filter_map(version_of_appimage_key)
        .find(|v| v.contains('.'))
}

/// The most AppStream files read, and the largest one.
const APPSTREAM_MAX_FILES: usize = 64;
const APPSTREAM_MAX_BYTES: u64 = 1 << 20;

/// The newest release of the AppStream file of the app: a file `*.xml` in a folder `share/metainfo` or `share/appdata` of the tree (links not
/// followed) whose name without `.metainfo.xml` or `.appdata.xml`, `<id>` or `<launchable type="desktop-id">` names the desktop file. The
/// file is read as text (no XML parser on a file of the AppImage): the `version` of every `<release`, the highest kept.
fn appstream_version(tree: &Path, desktop_name: Option<&str>) -> Option<String> {
    appstream_version_within(tree, desktop_name, APPSTREAM_MAX_FILES, APPSTREAM_MAX_BYTES)
}

fn appstream_version_within(
    tree: &Path,
    desktop_name: Option<&str>,
    max_files: usize,
    max_bytes: u64,
) -> Option<String> {
    let desktop_name = desktop_name?;
    let stem = desktop_name
        .strip_suffix(".desktop")
        .unwrap_or(desktop_name);
    let mut stack = vec![tree.to_path_buf()];
    let mut seen = 0usize;
    let mut best: Option<String> = None;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                stack.push(e.path());
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let in_place = dir.ends_with("share/metainfo") || dir.ends_with("share/appdata");
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(file_stem) = name.strip_suffix(".xml") else {
                continue;
            };
            if !in_place || e.metadata().map_or(true, |m| m.len() > max_bytes) {
                continue;
            }
            seen += 1;
            if seen > max_files {
                return best;
            }
            let Ok(text) = fs::read_to_string(e.path()) else {
                continue;
            };
            let file_stem = file_stem
                .strip_suffix(".metainfo")
                .or_else(|| file_stem.strip_suffix(".appdata"))
                .unwrap_or(file_stem);
            let id = xml_text(&text, "<id>", "</id>");
            let launchable = xml_text(&text, "<launchable type=\"desktop-id\">", "</launchable>");
            let names_it = file_stem == stem
                || id.is_some_and(|i| i == stem || i == desktop_name)
                || launchable.is_some_and(|l| l == desktop_name);
            if !names_it {
                continue;
            }
            for v in release_versions(&text).filter_map(|v| version_of_appimage_key(&v)) {
                if best.as_ref().is_none_or(|b| cmp_versions(&v, b).is_gt()) {
                    best = Some(v);
                }
            }
        }
    }
    best
}

/// The text between the first `open` and the next `close`, trimmed.
fn xml_text<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(open)?;
    let (v, _) = rest.split_once(close)?;
    Some(v.trim())
}

/// The `version` attribute of every `<release` tag.
fn release_versions(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split("<release").skip(1).filter_map(|t| {
        if !t.starts_with(|c: char| c.is_whitespace()) {
            return None; // `<releases>`
        }
        let tag = t.split('>').next()?;
        let (_, rest) = tag.split_once("version=")?;
        let q = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let rest = &rest[1..];
        Some(rest[..rest.find(q)?].to_string())
    })
}

/// The version of an app that says none: `0.<YYYYMMDD>.<HHMMSS>` of the conversion, in UTC, so that a later conversion has a higher one.
fn conversion_date_version(now: std::time::SystemTime) -> String {
    let secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from the days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "0.{y:04}{m:02}{d:02}.{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Whether an AppImage has nothing to start: its AppRun is a script, and every other file describes an app (desktop files, icons, AppStream). Such an image is what
/// some builders put in front of the real one, for programs that show a picture of the file.
fn only_describes(nodes: &[image::Node], tree: &panpak_core::treefs::Tree) -> bool {
    use std::io::Read;
    let describes = |p: &Path| {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
        p == Path::new(".DirIcon")
            || ["desktop", "png", "svg", "svgz", "xpm", "ico"].contains(&ext)
            || (ext == "xml"
                && p.components()
                    .any(|c| ["metainfo", "appdata"].iter().any(|d| c.as_os_str() == *d)))
    };
    let start = Path::new("AppRun");
    let mut two = [0u8; 2];
    nodes
        .iter()
        .all(|n| matches!(n.kind, image::Kind::Dir) || n.path == start || describes(&n.path))
        && tree
            .open_regular(start)
            .and_then(|mut f| f.read_exact(&mut two))
            .is_ok_and(|()| two == *b"#!")
}

/// The links of an AppImage that `convert` did not take (they point outside the tree), and what the converted app cannot do without: its entry, and a library
/// that a program of the tree asks for by name and nothing else in the tree provides. Returns the message of the first indispensable one.
fn indispensable_dropped_link(
    tree: &Path,
    dropped: &[(PathBuf, String)],
    entry: &str,
) -> Result<Option<String>> {
    if let Some((p, t)) = dropped.iter().find(|(p, _)| p.to_str() == Some(entry)) {
        return Ok(Some(format!("the entry {} is a link to {t:?}, outside the AppImage: it points at a file of the machine that made it; use --entry with the real program", p.display())));
    }
    let libs: Vec<&(PathBuf, String)> = dropped
        .iter()
        .filter(|(p, _)| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("lib") && n.contains(".so"))
        })
        .collect();
    if libs.is_empty() {
        return Ok(None);
    }
    let mut provided = std::collections::HashSet::new();
    let mut asked: HashMap<String, PathBuf> = HashMap::new();
    let mut stack = vec![tree.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_dir() {
                stack.push(e.path());
                continue;
            }
            provided.insert(e.file_name().to_string_lossy().into_owned());
            if kind.is_file() && e.metadata()?.len() >= 64 {
                for n in elf_needs(&e.path()).unwrap_or_default() {
                    asked.entry(n).or_insert_with(|| e.path());
                }
            }
        }
    }
    for (p, t) in libs {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if let (false, Some(who)) = (provided.contains(&name), asked.get(&name)) {
            let who = who.strip_prefix(tree).unwrap_or(who);
            return Ok(Some(format!("the library {name} ({}) is a link to {t:?}, outside the AppImage, and {} asks for it", p.display(), who.display())));
        }
    }
    Ok(None)
}

/// Most bytes read from one run of `lpstat`.
const LPSTAT_MAX: u64 = 1 << 20;

/// Text from outside to print in a terminal: lines, without control characters or the characters that change the direction of the text.
fn printable(b: &[u8]) -> String {
    String::from_utf8_lossy(b)
        .chars()
        .filter(|c| {
            *c == '\n'
                || !(c.is_control()
                    || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .collect()
}

/// The standard output of `lpstat` with these arguments, or `None` when it is not there, fails to start or takes more than 5 seconds (`-e` looks
/// for printers on the network). `lpstat -v` with no queue fails and prints nothing: that is an empty list.
fn lpstat_within(args: &[&str]) -> Option<String> {
    let mut child = panpak_core::hostprog::command("lpstat")?
        .args(args)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    // At most 1 MiB, without control or direction characters: the names come from the network (or from a server that client.conf names).
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(&mut out, LPSTAT_MAX), &mut b);
        // Read to the end, so that a long output does not stop lpstat on a full pipe before the time limit.
        let _ = std::io::copy(&mut out, &mut std::io::sink());
        printable(&b)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return reader.join().ok(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            _ => {
                // Our own child, by its handle.
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The printers of `lpstat -e` (every destination libcups knows, also the ones found on the network) that are not queues of cupsd. The queues are
/// the lines `device for NAME: URI` of `lpstat -v`; a queue made for a printer found on the network has a `dnssd://` address with the name of
/// the service, which libcups turns into the name it lists (every run of other characters than letters and digits becomes `_`). Names of CUPS
/// do not differ by case only.
fn discovered_only(found: &str, devices: &str) -> Vec<String> {
    let cups_name = |s: &str| -> String {
        let mut out = String::new();
        for c in s.chars() {
            if c.is_ascii_alphanumeric() {
                out.push(c);
            } else if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
        }
        out.trim_end_matches('_').to_lowercase()
    };
    let mut known = std::collections::BTreeSet::new();
    for l in devices.lines() {
        let Some((name, uri)) = l
            .strip_prefix("device for ")
            .and_then(|r| r.split_once(": "))
        else {
            continue;
        };
        known.insert(name.trim().to_lowercase());
        if let Some(host) = uri.trim().strip_prefix("dnssd://") {
            let host = host.split('/').next().unwrap_or("");
            let decoded = percent_decode(host);
            known.insert(cups_name(decoded.split("._").next().unwrap_or("")));
        }
    }
    let mut out: Vec<String> = found
        .lines()
        .map(str::trim)
        .filter(|n| {
            !n.is_empty() && !known.contains(&n.to_lowercase()) && !known.contains(&cups_name(n))
        })
        .map(String::from)
        .collect();
    out.dedup();
    out
}

/// `%XX` decoded; a `%` that is not followed by two hex digits stays as it is.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The app prints with CUPS: a file of the tree is libcups, or an ELF file of the tree needs it (an AppImage leaves libcups to the system).
/// `convert` then gives it the permission `printing`.
fn detects_libcups(tree: &Path) -> Result<bool> {
    let is_cups = |n: &str| n.starts_with("libcups.so.");
    let mut stack = vec![tree.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(entry.path());
                continue;
            }
            if is_cups(&entry.file_name().to_string_lossy()) {
                return Ok(true);
            }
            let mut magic = [0u8; 4];
            let elf = File::open(entry.path())
                .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic))
                .is_ok()
                && magic == *b"\x7fELF";
            // A file that does not read as an ELF file (cut, made by hand) is not a reason to stop: the guess is only about libcups.
            if elf
                && elf_needs(&entry.path())
                    .unwrap_or_default()
                    .iter()
                    .any(|n| is_cups(n))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Version comparison (anti-downgrade): numbers against numbers, lexical rest.
/// "1.10" > "1.9"; trailing non-numeric suffixes lose against absence.
fn cmp_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let (xn, xs) = split_num(x);
                let (yn, ys) = split_num(y);
                // Release (empty suffix) > prerelease at equal numbers.
                let tail = match (xs.is_empty(), ys.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => xs.cmp(ys),
                };
                match xn.cmp(&yn).then(tail) {
                    Ordering::Equal => continue,
                    o => return o,
                }
            }
        }
    }
}

fn split_num(s: &str) -> (u64, &str) {
    let n = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    (s[..n].parse().unwrap_or(0), &s[n..])
}

/// A store that was copied or moved to another path (another home): the launcher in `~/.local/bin` and the menu entry name the old path of the store, because
/// they cannot be relative. Every command that opens the store reads the launcher of each installed app (one small file) and, when it names another place,
/// writes the launcher and the entry again. Only files that panpak wrote are touched; a failure is told and never stops the command. A command that does not
/// change the installation (`may_update_store`) puts a copy of panpak in the store when none is there, and never replaces one.
fn reconcile_integration(keep_copy: bool) {
    let Ok(store) = dsk::store_dir() else { return };
    let Ok(rd) = fs::read_dir(store.join("apps")) else {
        return;
    };
    let stub = dsk::stable_stub(&store);
    for e in rd.flatten() {
        let Some(id) = e.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if panpak_core::validate_app_id(&id).is_err() {
            continue;
        }
        if let Err(err) = reconcile_app(&store, &stub, &id, keep_copy) {
            eprintln!("panpak: {id}: the launcher and the menu entry could not be brought to this store: {}", panpak_core::err_text(&err));
        }
    }
}

fn reconcile_app(store: &Path, stub: &Path, id: &str, keep_copy: bool) -> Result<()> {
    let current_link = store.join("apps").join(id).join("current");
    let Ok(rec_path) = panpak_core::durable::resolve_link(&current_link) else {
        return Ok(());
    };
    let launcher = dsk::launcher_path(id)?;
    let want = dsk::launcher_sh(id, stub, &current_link)?;
    // A launcher that is not a small regular file is not ours to read.
    let Ok(meta) = fs::symlink_metadata(&launcher) else {
        return Ok(());
    };
    if !meta.file_type().is_file() || meta.len() > 64 * 1024 {
        return Ok(());
    }
    let Ok(have) = fs::read_to_string(&launcher) else {
        return Ok(());
    };
    if have == want || !launcher_is_ours(&have, id) {
        return Ok(());
    }
    write_replacing(&launcher, &want, 0o755, "launcher", &|s| {
        launcher_is_ours(s, id)
    })?;
    let rec = panpak_core::record::open_installed(&rec_path, id)?;
    let man = &rec.manifest;
    let (schemes, mimes) = (manifest_schemes(man), manifest_mime_types(man));
    let class = manifest_wm_class(man);
    let twin = dsk::twin_of(id, class).is_some();
    let Some(dir) = dirs::data_dir().map(|d| d.join("applications")) else {
        return Ok(());
    };
    // The entry runs the copy (the menu action "Uninstall"). A command that does not change the installation makes it when it is missing and leaves an older one as it is.
    if !keep_copy || fs::symlink_metadata(dsk::stable_panpak(store)).is_err() {
        ensure_stable_panpak(store)?;
    }
    let icon = current_icon(store, id);
    let done = dsk::refresh_entry_with(
        store,
        &dir,
        &launcher,
        id,
        &man.app.name,
        &schemes,
        &mimes,
        class,
        icon.as_deref(),
        twin,
        panpak_core::fullaccess::no_files(&store.join("apps").join(id), man),
        true,
    )?;
    if matches!(done, dsk::Refresh::Rewritten) && (!schemes.is_empty() || !mimes.is_empty()) {
        refresh_desktop_database(&dir);
    }
    // One of an older Panpak names the same place: nothing to say.
    if !have.contains(&*store.to_string_lossy()) {
        eprintln!("panpak: {id}: the launcher and the menu entry named another place for the store; they are written again for {}", store.display());
    }
    Ok(())
}

/// The text of the entry of an app: the stable `panpak` of the store gives the menu action, when it is there.
#[allow(clippy::too_many_arguments)] // every field of the entry
fn entry_text(
    store: &Path,
    app_id: &str,
    name: &str,
    launcher: &Path,
    schemes: &[String],
    mime_types: &[String],
    wm_class: Option<&str>,
    icon: Option<&Path>,
    twin: bool,
    no_files: bool,
) -> Result<String> {
    let panpak = dsk::stable_panpak(store);
    let panpak = panpak.is_file().then_some(panpak);
    dsk::desktop_file(&dsk::Entry {
        app_id,
        name,
        launcher,
        schemes,
        mime_types,
        wm_class,
        panpak: panpak.as_deref(),
        icon,
        twin,
        protected: panpak_core::release::menu_state(&store.join("apps").join(app_id)),
        hidden: dsk::is_menu_hidden(&store.join("apps").join(app_id)),
        no_files,
    })
}

/// Whether another app with the same id (or window class) is installed. When one is, the name of the entry gets " (Panpak)", and this says so,
/// once per install or update (docs/DESKTOP-INTEGRATION.md, section 9).
fn twin_state(man: &panpak_core::Manifest) -> bool {
    let Some(other) = dsk::twin_of(&man.app.id, manifest_wm_class(man)) else {
        return false;
    };
    println!(
        "NOTE: {} is another app with the same id. To tell the two apart, the menu shows this one as \"{}{}\"",
        other.display(),
        man.app.name,
        dsk::TWIN_SUFFIX
    );
    true
}

/// The stable icon link of the version being installed (`panpak_core::desktop::point_icon`), told when it cannot be made (a file or a folder named `icon.png` there
/// is not ours, or the tree has not the icon that its package names); `None` gives the generic icon.
fn install_icon(store: &Path, man: &panpak_core::Manifest, root: &[u8; 32]) -> Option<PathBuf> {
    match panpak_core::desktop::point_icon(
        store,
        &man.app.id,
        &store.join("trees").join(panpak_core::hex(root)),
        man,
    ) {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "panpak: the icon of {} was not linked: {}",
                man.app.id,
                panpak_core::err_text(&e)
            );
            None
        }
    }
}

fn current_icon(store: &Path, app_id: &str) -> Option<PathBuf> {
    let rec = panpak_core::durable::resolve_link(&store.join("apps").join(app_id).join("current"))
        .ok()?;
    let rec = panpak_core::record::open_verified(&rec).ok()?;
    let tree = store.join("trees").join(panpak_core::hex(&rec.footer.root));
    match panpak_core::desktop::point_icon(store, app_id, &tree, &rec.manifest) {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "panpak: the icon of {app_id} was not linked: {}",
                panpak_core::err_text(&e)
            );
            None
        }
    }
}

/// Write the menu entry of an installed app again (protected mode adds or takes away an action of it). Nothing is said and nothing fails: an entry that is
/// not there, or not ours, is left alone.
fn refresh_menu_entry(app_id: &str) {
    let _ = write_menu_entry(app_id, false);
}

/// The same, with its errors; `no_files`: as for an app with `on-request` and a yes, before the yes is written.
fn write_menu_entry(app_id: &str, no_files: bool) -> Result<()> {
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    let man = installed_manifest(&appdir).context("not installed")?;
    let no_files = no_files || panpak_core::fullaccess::no_files(&appdir, &man);
    let desktop = desktop_path(app_id)?;
    if !desktop.exists() {
        return Ok(());
    }
    let launcher = dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(app_id);
    let wm_class = manifest_wm_class(&man);
    let twin = dsk::twin_of(&man.app.id, wm_class).is_some();
    let text = entry_text(
        &store,
        app_id,
        &man.app.name,
        &launcher,
        &manifest_schemes(&man),
        &manifest_mime_types(&man),
        wm_class,
        current_icon(&store, app_id).as_deref(),
        twin,
        no_files,
    )?;
    // The launcher first: the entry must never name one that is older than itself.
    let ours = |s: &str| launcher_is_ours(s, app_id);
    if fs::read_to_string(&launcher).is_ok_and(|s| ours(&s)) {
        let sh = dsk::launcher_sh(app_id, &dsk::stable_stub(&store), &appdir.join("current"))?;
        write_replacing(&launcher, &sh, 0o755, "launcher", &ours)?;
    }
    write_replacing(&desktop, &text, 0o644, "desktop entry", &|s| {
        desktop_is_ours(s, app_id, &launcher)
    })?;
    if man
        .permissions
        .as_ref()
        .is_some_and(|p| p.host.as_deref() == Some("on-request"))
    {
        refresh_desktop_database(desktop.parent().unwrap());
    }
    Ok(())
}

/// Put the menu entry and the launcher of an installed app where they are missing, and write the entry again as the state of Panpak says: visible, or with
/// `NoDisplay=true` when the person took the app out of the menu (`panpak hide`). The portals know an app by its entry (docs/DESKTOP-INTEGRATION.md): without
/// one, or with `Hidden=true` written by a menu editor, the app has no identity with them. An entry or a launcher that panpak did not write is left alone (an error).
fn restore_menu_entry(app_id: &str) -> Result<()> {
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    let man = installed_manifest(&appdir).context("not installed")?;
    let launcher = dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(app_id);
    let desktop = desktop_path(app_id)?;
    ensure_stable_panpak(&store)?;
    let stub = stable_stub_link(&store)?;
    fs::create_dir_all(launcher.parent().unwrap())?;
    // The entry first, then the launcher (the order of the install).
    fs::create_dir_all(desktop.parent().unwrap())?;
    let (schemes, mimes) = (manifest_schemes(&man), manifest_mime_types(&man));
    let wm_class = manifest_wm_class(&man);
    let twin = dsk::twin_of(&man.app.id, wm_class).is_some();
    let text = entry_text(
        &store,
        app_id,
        &man.app.name,
        &launcher,
        &schemes,
        &mimes,
        wm_class,
        current_icon(&store, app_id).as_deref(),
        twin,
        panpak_core::fullaccess::no_files(&appdir, &man),
    )?;
    write_replacing(&desktop, &text, 0o644, "desktop entry", &|t| {
        desktop_is_ours(t, app_id, &launcher)
    })?;
    // A launcher that the person or another program wrote is left as it is (the entry names it, and it starts the app as it did).
    let write_launcher = match fs::symlink_metadata(&launcher) {
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        Ok(_) => dsk::read_regular_nofollow(&launcher, 64 * 1024)
            .is_some_and(|t| launcher_is_ours(&t, app_id)),
    };
    if write_launcher {
        write_replacing(
            &launcher,
            &dsk::launcher_sh(app_id, &stub, &appdir.join("current"))?,
            0o755,
            "launcher",
            &|t| launcher_is_ours(t, app_id),
        )?;
    }
    // An entry under the old name (`<id>.desktop`, before the prefix) is replaced by this one, as at the install.
    let moved = remove_legacy_desktop(app_id, &launcher)?;
    if !schemes.is_empty() || !mimes.is_empty() || moved {
        refresh_desktop_database(desktop.parent().unwrap());
    }
    // Put right: the next break is asked again.
    let _ = fs::remove_file(appdir.join("identity-told"));
    Ok(())
}

/// `panpak hide <app-id>` and `panpak show <app-id>`: take the app out of the menu without taking away any function, or put it back. The choice is kept in the
/// state of Panpak (`menu-hidden` in the app folder) and the entry says `NoDisplay=true`, which the portals accept as the entry of the app; an update, which
/// writes the entry again, keeps it. This is the way to take a Panpak app out of the menu: a menu editor that deletes the entry or writes `Hidden=true` takes the
/// identity with the portals from the app (`panpak doctor` says so, and `panpak doctor --fix` puts the entry back).
fn cmd_menu(app_id: &str, hide: bool) -> Result<()> {
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    let man = installed_manifest(&appdir);
    ensure_code!(
        man.is_some(),
        ErrorCode::E5001,
        "{app_id} is not installed (see `panpak list`)"
    );
    let name = man.map(|m| m.app.name).unwrap_or_default();
    dsk::set_menu_hidden(&appdir, hide)?;
    restore_menu_entry(app_id)?;
    if hide {
        println!("{name}: out of the menu. It keeps all its functions, and an update does not bring it back. `panpak show {app_id}` puts it back.");
    } else {
        println!("{name}: back in the menu.");
    }
    Ok(())
}

/// `panpak allow <app-id>` and `panpak deny <app-id>`: the consent to start a package converted from an AppImage without isolation, on a system without
/// the isolated view (PANPAK-FORMAT.md §7.9), kept in `apps/<id>/outside` (`panpak_core::outside`). Only a package that starts without the view
/// (`outside::starts_without_view`) can be allowed: any other one does not start there, whatever the person says. `deny` takes the consent away,
/// and the next start without the view asks again.
/// For an app that asks for full access to the computer (`permissions.host = "always"`, §3.1.14) the two commands are the answer to that request.
fn cmd_outside(app_id: &str, allow: bool) -> Result<()> {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m, outside,
    };
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let _store_lock = panpak_core::applock::store_shared(&store, panpak_core::applock::WAIT)?;
    let _app_lock = panpak_core::applock::lock(&store, app_id)?;
    let appdir = store.join("apps").join(app_id);
    // Taking a consent back comes before every check, whatever can be read of the app below; a no stays. Both are tried, and an error of one is told only after the no is written.
    let ends = if allow {
        [Ok(false), Ok(false)]
    } else {
        [
            panpak_core::fullaccess::end_yes(&appdir),
            outside::deny(&appdir),
        ]
    };
    let taken = ends.iter().any(|e| matches!(e, Ok(true)));
    let settled = ends.into_iter().try_for_each(|e| e.map(drop));
    // A change of the key that was stopped half way is finished first: until then nobody has full access.
    let read = finish_key_change(app_id, &appdir, taken).map(|said| {
        if let Some((_, text)) = said {
            eprintln!("panpak: {text}");
        }
        installed_manifest(&appdir)
    });
    let man = match read {
        Ok(Some(man)) => man,
        no => {
            if taken {
                // The command fails, but this much is done.
                eprintln!("panpak: the consent that {app_id} had was taken away");
            }
            settled?;
            no?;
            bail_code!(
                ErrorCode::E5001,
                "{app_id} is not installed (see `panpak list`)"
            );
        }
    };
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    let vals = [("name", name), ("id", app_id.to_string())];
    let full = panpak_core::fullaccess::asks(&man);
    let say = |text| fill(&tr(text), &vals);
    if full && !allow {
        panpak_core::fullaccess::refuse(&appdir)?;
        refresh_menu_entry(app_id);
        settled?;
        println!("{}", say(m::FULL_ACCESS_REFUSED));
        if app_is_open(app_id) {
            println!("{}", tr(m::FULL_ACCESS_NEXT_START));
        }
        return Ok(());
    }
    settled?;
    if allow {
        ensure_code!(
            man.origin.is_some() || (full && panpak_core::view_status().usable()),
            ErrorCode::E2011,
            "{}",
            fill(&tr(m::NO_VIEW_ALLOW_NOT_CONVERTED), &vals)
        );
        // Its programs are counted on every system: the consent is kept for a system without the view, where `/t` is missing. The installed
        // version and its tree must be read: without them nothing is allowed.
        let Ok(rec) = panpak_core::durable::resolve_link(&appdir.join("current")) else {
            bail_code!(
                ErrorCode::E2007,
                "the files of the app are missing from the store: run `panpak repair {app_id}`"
            );
        };
        let o = panpak_core::record::open_verified(&rec)?;
        let tree = store_dir()?
            .join("trees")
            .join(panpak_core::hex(&o.footer.root));
        ensure_code!(
            tree.join(".complete").exists(),
            ErrorCode::E2007,
            "the files of the app are missing from the store: run `panpak repair {app_id}`"
        );
        let (_, entries) = panpak_core::parse_index(&o.raw_index)?;
        let under_t = panpak_core::interp::programs_in_tree(&tree, &entries);
        // Where the view is missing, an app that cannot have full access can still be allowed to start without it (§7.9), below.
        let pages = panpak_core::fullaccess::pages_protected(&man, &entries);
        let can = panpak_core::fullaccess::possible(&man, under_t, pages);
        if full
            && (can
                || panpak_core::view_status().usable()
                || !outside::starts_without_view(&man, under_t))
        {
            ensure_code!(
                can,
                ErrorCode::E2011,
                "{}",
                say(if panpak_core::fullaccess::possible(&man, under_t, true) {
                    m::FULL_ACCESS_PAGES
                } else {
                    m::FULL_ACCESS_NOT_POSSIBLE
                })
            );
            ensure_code!(
                panpak_core::trust::read_known(&appdir)?.is_some_and(|s| s.roots.len() == 1),
                ErrorCode::E1004,
                "a change of the author's key of {app_id} is not finished, so nothing was changed: open the app once, or run `panpak update {app_id}`, and try again"
            );
            // First the entry of the menu, then the yes: an entry that is not Panpak's stops here, with the app protected.
            let opens = !manifest_schemes(&man).is_empty() || !manifest_mime_types(&man).is_empty();
            if panpak_core::fullaccess::on_request(&man) {
                write_menu_entry(app_id, true)?;
            } else {
                refresh_menu_entry(app_id); // one of an older Panpak has no mark on what the desktop adds
            }
            panpak_core::fullaccess::give(&appdir, &man)?;
            println!("{}", say(m::FULL_ACCESS_GIVEN));
            if panpak_core::fullaccess::on_request(&man) && opens {
                println!("{}", say(m::FULL_ACCESS_NO_FILES));
            }
            if protected::status_of(app_id)?.is_some() {
                println!("{}", say(m::OWN_PROGRAMS_PROTECTED));
            } else if app_is_open(app_id) {
                println!("{}", tr(m::FULL_ACCESS_NEXT_START));
            }
            return Ok(());
        }
        ensure_code!(
            outside::starts_without_view(&man, under_t),
            ErrorCode::E2011,
            "{}",
            fill(&tr(m::NO_VIEW_ALLOW_NEEDS_VIEW), &vals)
        );
        outside::allow(&appdir)?;
        println!("{}", fill(&tr(m::NO_VIEW_ALLOWED), &vals));
    } else if taken {
        println!("{}", fill(&tr(m::NO_VIEW_DENIED), &vals));
    } else {
        println!("{}", fill(&tr(m::NO_VIEW_NOTHING_TO_DENY), &vals));
    }
    Ok(())
}

/// What is wrong, in words, for `doctor` and `inspect`.
fn identity_what(why: dsk::IdentityProblem) -> &'static str {
    match why {
        dsk::IdentityProblem::EntryMissing => "its menu entry is missing",
        dsk::IdentityProblem::EntryHidden => {
            "its menu entry says Hidden=true (a menu editor did it)"
        }
        dsk::IdentityProblem::LauncherMissing => "its launcher is missing",
    }
}

/// The lines of `doctor` for an app whose programs find their loader at the fixed path of the tree, which only the isolated view gives: the plain line, and
/// the detail of `--details` (`cat`: the catalog of a language, `None` for the one of the environment).
fn loader_lines(
    cat: Option<Option<&panpak_core::i18n::Catalog>>,
    name: &str,
    n: usize,
) -> (String, String) {
    use panpak_core::i18n::{fill, tr, tr_in};
    use panpak_core::messages as m;
    let text = |id| match cat {
        Some(c) => tr_in(c, id),
        None => tr(id),
    };
    let vals = [
        ("name", name.to_string()),
        ("n", n.to_string()),
        ("path", panpak_core::interp::TREE_LINK.to_string()),
    ];
    (
        fill(&text(m::DOCTOR_LOADER_AT_TREE), &vals),
        fill(&text(m::DOCTOR_LOADER_AT_TREE_DETAILS), &vals),
    )
}

/// What the stub wrote when the last start of an installed app ended in two systemd units (`<scope made>\t<unit now>\t<error>\t<reason>`), each field
/// cleaned: the name of the app, the kind of error, the unit the part is in now and the stub's reason; None when the last start was one unit. A note that
/// cannot be read as four fields is a failure of unknown kind in an unknown unit ("-", as the stub writes it).
fn scope_split(store: &Path, runtime: &Path, id: &str) -> Option<ScopeSplit> {
    let raw = read_note(
        &panpak_core::stalelocks::app_runtime_dir(runtime, &app_space(id).ok()?)
            .join("scope-split"),
    )?;
    let f: Vec<String> = raw.trim_end().splitn(4, '\t').map(clean_note).collect();
    let (kind, unit, reason) = match f.as_slice() {
        [_made, now, kind, reason] => (kind.clone(), now.clone(), reason.clone()),
        _ => ("other".to_string(), "-".to_string(), String::new()),
    };
    let rec =
        panpak_core::durable::resolve_link(&store.join("apps").join(id).join("current")).ok()?;
    let o = panpak_core::record::open_verified(&rec).ok()?;
    let name: String = o
        .manifest
        .app
        .name
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    Some(ScopeSplit {
        name,
        kind,
        unit,
        reason,
    })
}

/// A split read by `scope_split`.
struct ScopeSplit {
    name: String,
    kind: String,
    unit: String,
    reason: String,
}

/// Fill the placeholders of `s` in one pass over `s` alone: a value is never read again for placeholders, so a unit name or a message of systemd that
/// contains `{reason}` or `{name}` stays as it is.
fn fill_once(s: &str, vals: &[(&str, String)]) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(p) = rest.find('{') {
        out.push_str(&rest[..p]);
        let after = &rest[p..];
        match vals
            .iter()
            .find(|(k, _)| after.starts_with(&format!("{{{k}}}")))
        {
            Some((k, v)) => {
                out.push_str(v);
                rest = &after[k.len() + 2..];
            }
            None => {
                out.push('{');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The reason in the line of `doctor --details`, in the person's language (`cat` as in `loader_lines`): by the kind of error the stub wrote; `id` is the
/// id of the app. The message of systemd stays as it is (its own text, after the name of its error); Panpak's own words in the note are never shown.
fn scope_split_why(
    cat: Option<Option<&panpak_core::i18n::Catalog>>,
    kind: &str,
    reason: &str,
    id: &str,
) -> String {
    use panpak_core::i18n::{tr, tr_in};
    use panpak_core::messages as m;
    let text = |id| match cat {
        Some(c) => tr_in(c, id),
        None => tr(id),
    };
    match kind {
        "foreign" => fill_once(
            &text(m::DOCTOR_SCOPE_SPLIT_WHY_FOREIGN),
            &[("id", id.to_string())],
        ),
        // A D-Bus name of systemd's answer (`org.freedesktop.DBus.Error.*`, `org.freedesktop.systemd1.*`): the stub wrote the whole chain of the error
        // (Panpak's own words, then `<name>: <systemd's text>`); only systemd's text, after its name, is shown. It goes between brackets inside a
        // sentence, so its last full stop is left out; the rest stays as systemd wrote it.
        k if k != "other" && k.contains('.') => {
            let own = reason
                .rsplit_once(&format!("{k}: "))
                .map_or(reason, |(_, text)| text);
            let own = own.strip_suffix('.').unwrap_or(own);
            fill_once(
                &text(m::DOCTOR_SCOPE_SPLIT_WHY_REFUSED),
                &[("error", own.to_string())],
            )
        }
        _ => text(m::DOCTOR_SCOPE_SPLIT_WHY_OTHER).into_owned(),
    }
}

/// The errors of systemd that a session on a test machine showed to be a hitch of that start only: the app opened again ends in one unit. Only errors
/// verified that way are here; any other error, and a unit that is not the app's, get the advice of a limit. Empty: in the session at the menu of 2026-12-01
/// (Fedora 45, systemd 262) the branch never failed to bring the app back, and the failure could not be caused by hand either: systemd refuses to take the
/// delegation away from a running scope (`set-property --runtime <scope> Delegate=no`: "Cannot set property Delegate, or unknown property."). It is filled
/// only from a real case.
const SCOPE_SPLIT_ONE_START: &[&str] = &[];

/// A note written by the stub of the user, read as untrusted: no link, no FIFO (never blocks), a regular file, at most 2 KiB, any bytes (cleaned by the caller).
fn read_note(path: &Path) -> Option<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !f.metadata().ok()?.file_type().is_file() {
        return None;
    }
    let mut raw = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(f, 2048), &mut raw).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

/// A note written by another program, made safe to print: no control characters and no characters that change the direction of the text, at most 512.
fn clean_note(text: &str) -> String {
    // Direction marks and invisible format characters (Unicode Cf that matter in a terminal).
    let bidi = |c: char| matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    text.trim()
        .chars()
        .filter(|c| !c.is_control() && !bidi(*c))
        .take(512)
        .collect()
}

/// The lines of `doctor` for an app whose last start ended in two systemd units (`cat` as in `loader_lines`): the plain line, with the advice chosen
/// by the error the stub wrote, and the one line of `--details`, with the unit the part is in now and the reason.
fn scope_split_lines(
    cat: Option<Option<&panpak_core::i18n::Catalog>>,
    s: &ScopeSplit,
    id: &str,
) -> (String, String) {
    use panpak_core::i18n::{fill, tr, tr_in};
    use panpak_core::messages as m;
    let text = |id| match cat {
        Some(c) => tr_in(c, id),
        None => tr(id),
    };
    let advice = if SCOPE_SPLIT_ONE_START.contains(&s.kind.as_str()) {
        m::DOCTOR_SCOPE_SPLIT_REOPEN
    } else {
        m::DOCTOR_SCOPE_SPLIT_LIMIT
    };
    let vals = [("name", s.name.clone())];
    let why = scope_split_why(cat, &s.kind, &s.reason, id);
    let details = fill_once(
        &text(m::DOCTOR_SCOPE_SPLIT_DETAILS),
        &[
            ("name", s.name.clone()),
            ("unit", s.unit.clone()),
            ("reason", why),
        ],
    );
    (
        format!(
            "{} {}",
            fill(&text(m::DOCTOR_SCOPE_SPLIT), &vals),
            fill(&text(advice), &vals)
        ),
        details,
    )
}

/// The line of `doctor` and `inspect` for an app without its identity, in the person's language and in the words of the question.
fn identity_line(why: dsk::IdentityProblem, name: &str, id: &str) -> String {
    use panpak_core::messages as m;
    let msg = match why {
        dsk::IdentityProblem::EntryMissing => m::DOCTOR_ENTRY_MISSING,
        dsk::IdentityProblem::EntryHidden => m::DOCTOR_ENTRY_HIDDEN,
        dsk::IdentityProblem::LauncherMissing => m::DOCTOR_LAUNCHER_MISSING,
    };
    panpak_core::i18n::fill(
        &panpak_core::i18n::tr(msg),
        &[("name", name.to_string()), ("id", id.to_string())],
    )
}

/// The window of an app whose own sandbox did not come on (PANPAK-FORMAT.md §9.10): "Cancel" and "Start without protection". True only when the second button
/// was pressed: a closed window, an ignored or expired notification and a tool that fails are "Cancel", the default. The status for the stub: 0 for "Start without
/// protection", 1 for "Cancel", 2 when nothing could be shown.
fn cmd_own_sandbox_ask(app_id: &str) -> Result<i32> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let Some(man) = installed_manifest(&store.join("apps").join(app_id)) else {
        return Ok(2);
    };
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    let text = fill(&tr(m::OWN_SANDBOX_NOT_ACTIVE), &[("name", name.clone())]);
    use crate::dialog::Choice;
    Ok(
        match crate::dialog::ask_choice(
            app_id,
            &name,
            &text,
            &tr(m::REMOVE_CANCEL_LABEL),
            &tr(m::OWN_SANDBOX_START_WITHOUT),
        ) {
            Choice::Second => 0,
            Choice::First | Choice::Nothing => 1,
            Choice::NotShown => 2,
        },
    )
}

/// `panpak own-sandbox-allow <app-id>`: the variant of the dialog of the system permission (PANPAK-FORMAT.md §9.10), "Cancel" (the first button), "Allow" and "Start
/// without protection". The status: 0 when the permission was given and the sandbox helper is now usable (the start goes on through it), 3 for "Start without
/// protection", 4 when the app does not start (the window closed, nothing to ask with, the password not given, a step that failed). The stub takes any other
/// status as "not asked", as with a `panpak` that does not know this command. A panpak without its sandbox helper asks too, without "Allow".
fn cmd_own_sandbox_allow(app_id: &str) -> Result<i32> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let Some(man) = installed_manifest(&store.join("apps").join(app_id)) else {
        return Ok(4);
    };
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    let with = |id| fill(&tr(id), &[("name", name.clone())]);
    // Where the sandbox helper is missing, "Allow" needs the one that comes with this panpak. Without it that button could not work and is not offered: the
    // person is told that this copy is not whole, and can start the app once without the protection.
    let helper = helper_install::helper_source();
    if helper.is_none() && panpak_core::helper_state() == panpak_core::HelperState::Missing {
        let what = with(m::INCOMPLETE_COPY_START);
        eprintln!("panpak: {what}");
        let choice = crate::dialog::ask_choice_in_short(
            app_id,
            &name,
            &format!("{what}\n\n{}", with(m::INCOMPLETE_COPY_WITHOUT)),
            (&with(m::NOT_STARTED_TITLE), &tr(m::INCOMPLETE_COPY)),
            &tr(m::REMOVE_CANCEL_LABEL),
            &tr(m::OWN_SANDBOX_START_WITHOUT),
        );
        return Ok(if choice == crate::dialog::Choice::Second {
            3
        } else {
            4
        });
    }
    let text = format!(
        "{}\n\n{}",
        with(m::OWN_SANDBOX_PERMISSION_TEXT),
        with(m::OWN_SANDBOX_PERMISSION_BELOW)
    );
    let choice = crate::dialog::ask_which(
        app_id,
        &with(m::OWN_SANDBOX_PERMISSION_TITLE),
        &text,
        &tr(m::REMOVE_CANCEL_LABEL),
        &tr(m::OWN_SANDBOX_ALLOW),
        &tr(m::OWN_SANDBOX_START_WITHOUT),
    );
    match choice {
        crate::dialog::Choice::Second => return Ok(3),
        crate::dialog::Choice::Nothing | crate::dialog::Choice::NotShown => return Ok(4),
        crate::dialog::Choice::First => {}
    }
    if let Err(e) = helper_install::run(helper) {
        eprintln!("panpak: {}", panpak_core::err_text(&e));
        return Ok(4);
    }
    match panpak_core::helper_state() {
        panpak_core::HelperState::Usable => Ok(0),
        s => {
            eprintln!("panpak: the sandbox helper is still not usable after the step ({s:?})");
            Ok(4)
        }
    }
}

/// `panpak identity-lost <app-id>` (started detached by the stub, never by a person): the question that the person sees once for an app that the desktop no
/// longer knows (see `panpak_core::desktop::identity_problem`): put the entry back, or keep the app out of the menu and keep all its functions. Without a
/// window tool or a display the question is a notification with two buttons; with nothing to ask with, nothing happens, and `panpak doctor` still says it.
fn cmd_identity_lost(app_id: &str) -> Result<()> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    let Some(man) = installed_manifest(&appdir) else {
        return Ok(());
    };
    let launcher = dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(app_id);
    // Asked only when the entry is gone or a menu editor hid it (`Hidden=true`). Put right meanwhile (by the person, or by an update), or only the launcher is missing
    // (`panpak doctor` says it, and `doctor --fix` writes it): nothing to ask.
    if !matches!(
        dsk::identity_problem(&desktop_path(app_id)?, &launcher),
        Some(dsk::IdentityProblem::EntryMissing | dsk::IdentityProblem::EntryHidden)
    ) {
        return Ok(());
    }
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    let vals = vec![("name", name.clone()), ("id", app_id.to_string())];
    // With no graphical session and no session bus there is nobody to ask.
    if ["WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"]
        .iter()
        .all(|k| std::env::var_os(k).is_none_or(|v| v.is_empty()))
    {
        return Ok(());
    }
    // Only a button that was pressed is an answer. A closed window, an ignored or expired notification and a tool that fails write nothing: the app starts with the portals
    // closed, the mark keeps the question from coming at every start, and `doctor` and `inspect` still say it.
    let hide = match crate::dialog::ask_which(
        app_id,
        &fill(&tr(m::IDENTITY_TITLE), &vals),
        &fill(&tr(m::IDENTITY_BODY), &vals),
        &tr(m::NOT_NOW),
        &tr(m::IDENTITY_HIDE),
        &tr(m::IDENTITY_RESTORE),
    ) {
        crate::dialog::Choice::First => true,
        crate::dialog::Choice::Second => false,
        crate::dialog::Choice::Nothing | crate::dialog::Choice::NotShown => return Ok(()),
    };
    let done = dsk::set_menu_hidden(&appdir, hide).and_then(|_| restore_menu_entry(app_id));
    // The body of a notification can be read as markup by the desktop and the name is chosen by the author: the characters of markup are written as entities.
    let safe = crate::remove::markup_safe(&name);
    let (title, body) = match &done {
        Ok(()) => (
            name.clone(),
            fill(
                &tr(if hide {
                    m::IDENTITY_DONE_HIDDEN
                } else {
                    m::IDENTITY_DONE_RESTORED
                }),
                &[("name", safe.clone()), ("id", app_id.to_string())],
            ),
        ),
        Err(e) => (
            name.clone(),
            fill(
                &tr(m::IDENTITY_FAILED),
                &[
                    ("name", safe),
                    ("reason", crate::remove::markup_safe(&short_reason(e))),
                ],
            ),
        ),
    };
    crate::remove::notify(&title, &body);
    done
}

/// The first line of an error, without control characters and without the person's folders, at most 200 characters (as in the notices of a rollback).
fn short_reason(e: &anyhow::Error) -> String {
    let first = panpak_core::err_text(e)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    blocked_text(&first, &hidden_folders())
}

/// GNOME Shell reloads a changed entry about 5 seconds after the file changes, but keeps the old one for an app that
/// was started from the Shell in this session until the next login (docs/DESKTOP-INTEGRATION.md, section 4).
fn note_stale_menu(before: Option<&str>, after: &str) {
    if before.is_some_and(|b| b != after) {
        println!("NOTE: the menu entry changed. If the app was already started in this desktop session, the menu may show the old actions or name until you log in again");
    }
}

/// Point `<store>/bin/panpak-stub` at the best runtime, with a link that is switched in one rename, and return its
/// path. Launchers use this path, so a new runtime reaches every app at its next start.
fn stable_stub_link(store: &Path) -> Result<PathBuf> {
    let (_, stub) = best_runtime(store)?;
    let link = dsk::stable_stub(store);
    let target = Path::new("..").join(
        stub.strip_prefix(store)
            .context("the runtime is outside the store")?,
    );
    if fs::read_link(&link).ok().as_deref() != Some(target.as_path()) {
        fs::create_dir_all(link.parent().unwrap())?;
        symlink_atomic(&target, &link)?;
    }
    Ok(link)
}

/// The date of the code of this build (see `panpak/build.rs`), if the build knew it.
fn build_epoch() -> Option<u64> {
    env!("PANPAK_BUILD_EPOCH").parse().ok()
}

/// The date a `panpak` binary reports with `--build-epoch`: `None` for one that does not know the option (an older build) or prints nothing.
fn reported_build_epoch(bin: &Path) -> Option<u64> {
    let out = std::process::Command::new(bin)
        .arg("--build-epoch")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok())
        .flatten()?
        .trim()
        .parse()
        .ok()
}

/// Whether a build of version `mine` and date `mine_date` replaces one of version `have` and date `have_date`: only when it is strictly newer. A higher
/// version wins whatever the dates are. The same version needs a later date; a stored build without a date counts as date 0, and one without a date of
/// its own never replaces anything of the same version.
fn replaces(mine: &str, mine_date: Option<u64>, have: &str, have_date: Option<u64>) -> bool {
    match cmp_versions(have, mine) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => mine_date.is_some_and(|m| m > have_date.unwrap_or(0)),
    }
}

/// The version a `panpak` binary reports with `--version`.
fn reported_version(bin: &Path) -> Option<String> {
    let out = std::process::Command::new(bin)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok())
        .flatten()?
        .trim()
        .strip_prefix("panpak ")
        .map(str::to_string)
}

/// Make sure `<store>/bin/panpak` is there and is not older than the running `panpak`, for the menu action "Uninstall":
/// - none there: the running `panpak` is copied;
/// - one there that reports an older version: it is replaced, in one rename (a running copy keeps the old file);
/// - one of the same version or a newer one, one that is a link (the user's own), or one that does not report a version:
///   it stays (a build from a test folder of the same version must not overwrite the installed one, and a version is never
///   replaced by an older one). A newer running `panpak` than the one stored is the only thing that moves it.
///
/// The check and the rename are done under a lock of the folder, so that two installs at once cannot end with the older one.
/// Returns whether it wrote the copy (none was there, or it was older).
fn ensure_stable_panpak(store: &Path) -> Result<bool> {
    let dest = dsk::stable_panpak(store);
    let me = std::env::current_exe()
        .ok()
        .filter(|p| p.is_absolute() && fs::metadata(p).is_ok_and(|m| m.is_file()));
    let Some(me) = me else { return Ok(false) };
    let dir = dest.parent().context("no folder for the stable panpak")?;
    fs::create_dir_all(dir)?;
    let _lock = lock_folder(dir)?;
    let mine = env!("CARGO_PKG_VERSION");
    // What the stored copy is now, written beside it (`panpak.version`), so that a command compares itself with it without starting it.
    let note = |v: &str, date: Option<u64>| write_store_copy_version(store, v, date);
    let mut wrote = false;
    match fs::symlink_metadata(&dest) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            put_helper_beside(panpak_core::helper_beside(&me), &dest)?;
            install_file_atomically(&me, &dest, 0o755)?;
            wrote = true;
            note(mine, build_epoch());
            eprintln!(
                "note: copied panpak to {} (the menu action \"Uninstall\" runs it)",
                dest.display()
            );
        }
        Err(e) => return Err(e).with_context(|| format!("inspect {}", dest.display())),
        Ok(m) if !m.file_type().is_file() => {
            eprintln!(
                "NOTE: {} is not a plain file (a link of yours?): it is not touched",
                dest.display()
            );
        }
        Ok(_) if fs::canonicalize(&me).ok() == fs::canonicalize(&dest).ok() => {
            note(mine, build_epoch())
        }
        Ok(_) => match reported_version(&dest) {
            Some(have) => {
                let have_date = reported_build_epoch(&dest);
                if replaces(mine, build_epoch(), &have, have_date) {
                    put_helper_beside(panpak_core::helper_beside(&me), &dest)?;
                    install_file_atomically(&me, &dest, 0o755)?;
                    wrote = true;
                    note(mine, build_epoch());
                    eprintln!("note: updated panpak in {} from version {have} to {mine} (the menu action \"Uninstall\" runs it)", dest.display());
                } else {
                    note(&have, have_date);
                }
            }
            None => {
                note("?", None);
                eprintln!("NOTE: {} does not say its version: it is not replaced; `panpak install-runtime <release.tar.gz> --release-key <key>` updates it", dest.display())
            }
        },
    }
    // The same build again puts back a sandbox helper that the copy lost. Never one of another build: "Allow" would install it as root for a panpak that is not its own.
    if !wrote && fs::canonicalize(&me).ok() != fs::canonicalize(&dest).ok() {
        if let Some(helper) = panpak_core::helper_beside(&me)
            .filter(|_| copy_without_helper(&dest) && same_build(store, &me))
        {
            put_helper_beside(Some(helper), &dest)?;
        }
    }
    Ok(wrote)
}

/// Put the sandbox helper of Ubuntu that comes with a panpak beside its copy at `copy`, for the dialog of the system permission (PANPAK-FORMAT.md §9.10), before the copy itself: after
/// a stop between the two the next command writes the copy again. Without one, the one of the panpak before goes away: the copy is then not whole, and says so.
fn put_helper_beside(helper: Option<File>, copy: &Path) -> Result<()> {
    use std::io::Read;
    let dest = copy.with_file_name(panpak_core::SANDBOX_HELPER_FILE);
    let Some(mut f) = helper else {
        return match fs::remove_file(&dest) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("remove {}", dest.display()))
            }
            _ => Ok(()),
        };
    };
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)
        .with_context(|| format!("read {}", panpak_core::SANDBOX_HELPER_FILE))?;
    panpak_core::durable::write_file(&dest, &bytes, 0o755)
}

/// Whether the copy of panpak in the store is of the same build as the program `me`: a plain file with the same version and date, both known, or with the same bytes.
fn same_build(store: &Path, me: &Path) -> bool {
    let copy = dsk::stable_panpak(store);
    let plain = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file());
    if !plain(&copy) {
        return false;
    }
    let mine = (env!("CARGO_PKG_VERSION").to_string(), build_epoch());
    if mine.1.is_some() && read_store_copy_version(store).as_ref() == Some(&mine) {
        return true;
    }
    let len = |p: &Path| fs::metadata(p).map(|m| m.len()).ok();
    len(&copy) == len(me)
        && fs::read(&copy)
            .ok()
            .is_some_and(|a| fs::read(me).ok() == Some(a))
}

/// Whether the copy of panpak at `copy` is there without the sandbox helper that every release and build has beside it.
fn copy_without_helper(copy: &Path) -> bool {
    copy.is_file() && panpak_core::helper_beside(copy).is_none()
}

/// The file beside the stored copy of panpak that says its version and the date of its code: `<version> <date>` (the date is empty when unknown).
fn store_copy_version_path(store: &Path) -> PathBuf {
    dsk::stable_panpak(store).with_file_name("panpak.version")
}

/// Written only when it says something else, so that an install or an apply of the same panpak writes nothing. A version that the reader would not take
/// is written as `?` (not asked again).
fn write_store_copy_version(store: &Path, version: &str, date: Option<u64>) {
    let v = version.trim();
    let text = if valid_copy_version(v) {
        format!("{v} {}\n", date.map(|d| d.to_string()).unwrap_or_default())
    } else {
        "?\n".to_string()
    };
    let path = store_copy_version_path(store);
    if fs::read_to_string(&path).is_ok_and(|t| t == text) {
        return;
    }
    let _ = panpak_core::durable::write_file(&path, text.as_bytes(), 0o644);
}

fn valid_copy_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+~".contains(c))
}

/// The version and the date of the stored copy of panpak, as the file beside it says: `None` when there is no such file or it cannot be read.
fn read_store_copy_version(store: &Path) -> Option<(String, Option<u64>)> {
    let t = fs::read_to_string(store_copy_version_path(store)).ok()?;
    let mut w = t.split_whitespace();
    let v = w.next().filter(|v| valid_copy_version(v))?;
    Some((v.to_string(), w.next().and_then(|d| d.parse().ok())))
}

/// How this panpak stands against the copy in the store, which the background jobs and the menu action "Uninstall" run.
#[derive(Debug, PartialEq, Eq)]
enum StoreCopy {
    /// No copy, or this is the copy, or the same build.
    Same,
    /// This panpak is newer: it replaces the copy.
    Older,
    /// The copy is newer than this panpak (its version and the date of its build): nothing is touched.
    Newer(String, Option<u64>),
}

/// One read of a small file: whether this panpak is newer or older than the copy in the store. Without the file (a store of an older panpak), the
/// copy is asked once and the file is written.
fn store_copy_state(store: &Path) -> StoreCopy {
    let dest = dsk::stable_panpak(store);
    let Ok(me) = std::env::current_exe().and_then(|p| p.canonicalize()) else {
        return StoreCopy::Same;
    };
    // A plain file only: a link is the user's own and `install` does not touch it either.
    if !fs::symlink_metadata(&dest).is_ok_and(|m| m.file_type().is_file())
        || fs::canonicalize(&dest).is_ok_and(|d| d == me)
    {
        return StoreCopy::Same;
    }
    let (have, have_date) = match read_store_copy_version(store) {
        Some(v) => v,
        None if fs::read_to_string(store_copy_version_path(store))
            .is_ok_and(|t| t.starts_with('?')) =>
        {
            return StoreCopy::Same;
        }
        None => {
            let Some(v) = reported_version(&dest) else {
                // A copy that does not say its version is not replaced; it is not asked again at every command.
                let _ = panpak_core::durable::write_file(
                    &store_copy_version_path(store),
                    b"?\n",
                    0o644,
                );
                return StoreCopy::Same;
            };
            let d = reported_build_epoch(&dest);
            write_store_copy_version(store, &v, d);
            (v, d)
        }
    };
    let mine = env!("CARGO_PKG_VERSION");
    if replaces(mine, build_epoch(), &have, have_date) {
        StoreCopy::Older
    } else if replaces(&have, have_date, mine, build_epoch()) {
        StoreCopy::Newer(have, have_date)
    } else {
        StoreCopy::Same
    }
}

/// A newer panpak (a new build from the sources, or a package of the system) brings itself and its runtime into the store at its first command that changes something,
/// with the code and the lock of `install`: the background jobs and the updates that needed it run with it from then on. An older one touches nothing
/// (`panpak doctor` says it). A failure here is said and does not stop the command.
fn refresh_store_copy() {
    let Ok(store) = store_dir() else { return };
    match store_copy_state(&store) {
        StoreCopy::Older => {}
        // The same panpak installed again puts back the program that the copy lost.
        StoreCopy::Same
            if copy_without_helper(&dsk::stable_panpak(&store))
                && helper_install::helper_source().is_some()
                && std::env::current_exe().is_ok_and(|me| same_build(&store, &me)) => {}
        _ => return,
    }
    // The runtime only when the copy was replaced: a file that says less than the copy is must not bring an older stub in.
    if let Err(e) =
        ensure_stable_panpak(&store)
            .and_then(|wrote| if wrote { ensure_own_runtime() } else { Ok(()) })
    {
        eprintln!(
            "panpak: the copy of panpak in the store was not updated: {}",
            panpak_core::err_text(&e)
        );
    }
}

/// A lock of a folder for the length of a change in it: a hidden file in it, `flock(2)`, waited for (the holders are short).
fn lock_folder(dir: &Path) -> Result<fs::File> {
    use std::os::unix::io::AsRawFd;
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".panpak.lock"))
        .with_context(|| format!("lock {}", dir.display()))?;
    // SAFETY: flock(2) on a descriptor owned here.
    ensure!(
        unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0,
        "cannot lock {}",
        dir.display()
    );
    Ok(f)
}

/// Remove the entry of the old name if panpak wrote it. One that is not ours stays. Returns whether one was removed.
fn remove_legacy_desktop(app_id: &str, launcher: &Path) -> Result<bool> {
    let old = legacy_desktop_path(app_id)?;
    match fs::symlink_metadata(&old) {
        Ok(m) if m.file_type().is_file() && m.len() <= 1 << 20 => {
            let ours = fs::read(&old)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .is_some_and(|s| desktop_is_ours(&s, app_id, launcher));
            if ours {
                fs::remove_file(&old).with_context(|| format!("remove {}", old.display()))?;
            }
            Ok(ours)
        }
        _ => Ok(false),
    }
}

/// The window class of the manifest.
fn manifest_wm_class(man: &panpak_core::Manifest) -> Option<&str> {
    man.desktop.as_ref().and_then(|d| d.wm_class.as_deref())
}

/// The URL schemes the manifest declares.
fn manifest_schemes(man: &panpak_core::Manifest) -> Vec<String> {
    man.desktop
        .as_ref()
        .and_then(|d| d.schemes.clone())
        .unwrap_or_default()
}

/// The MIME types the manifest declares.
fn manifest_mime_types(man: &panpak_core::Manifest) -> Vec<String> {
    man.desktop
        .as_ref()
        .and_then(|d| d.mime_types.clone())
        .unwrap_or_default()
}

/// A user folder asked for by the manifest and found in the user's `user-dirs.dirs`.
struct ResolvedDir {
    name: String,
    rel: String,
    access: String,
}

/// Find the user folders the manifest asks for, from the real `user-dirs.dirs` (outside the sandbox).
/// A folder that cannot be found, or fails the rules, is left out with the reason.
fn resolve_xdg_dirs(man: &panpak_core::Manifest) -> (Vec<ResolvedDir>, Vec<String>) {
    let (mut ok, mut why) = (Vec::new(), Vec::new());
    let wanted = man
        .permissions
        .as_ref()
        .and_then(|p| p.xdg_dirs.as_deref())
        .unwrap_or_default();
    if wanted.is_empty() {
        return (ok, why);
    }
    let Some(home) = dirs::home_dir() else {
        return (ok, vec!["no home folder".to_string()]);
    };
    let text = match dirs::config_dir()
        .map(|c| c.join("user-dirs.dirs"))
        .map(fs::read_to_string)
    {
        Some(Ok(t)) => Some(t),
        Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => None,
        Some(Err(e)) => return (ok, vec![format!("cannot read user-dirs.dirs: {e}")]),
        None => None,
    };
    for d in wanted {
        match panpak_core::resolve_xdg_dir(&d.name, &home, text.as_deref())
            .and_then(|rel| panpak_core::no_links(&home, &rel).map(|()| rel))
        {
            Ok(rel) => ok.push(ResolvedDir {
                name: d.name.clone(),
                rel,
                access: d.access.clone(),
            }),
            Err(e) => why.push(format!(
                "{}: not granted: {}",
                d.name,
                panpak_core::err_text(&e)
            )),
        }
    }
    (ok, why)
}

/// Print what was found: `music: ~/Music (rw)`.
fn print_xdg_dirs(found: &[ResolvedDir], problems: &[String]) {
    for d in found {
        println!("  {}: ~/{} ({})", d.name, d.rel, d.access);
    }
    for p in problems {
        println!("WARNING: {p}");
    }
}

/// Fix the folders found in the store, next to the pinned key: the stub grants only what is there and
/// still matches `user-dirs.dirs` when the app starts.
fn write_xdg_pin(appdir: &Path, found: &[ResolvedDir]) -> Result<()> {
    let path = appdir.join("xdg-dirs");
    if found.is_empty() {
        let _ = fs::remove_file(&path);
        return Ok(());
    }
    let pairs: Vec<(String, String)> = found
        .iter()
        .map(|d| (d.name.clone(), d.rel.clone()))
        .collect();
    panpak_core::durable::write_file(&path, panpak_core::format_pin(&pairs).as_bytes(), 0o644)
}

/// Tell the desktop about the URL schemes of the entry (`update-desktop-database` of the system, `hostprog`). A
/// failure only means that the desktop learns about the schemes later.
fn refresh_desktop_database(dir: &Path) {
    let Some(mut tool) = panpak_core::hostprog::command("update-desktop-database") else {
        return;
    };
    let ok = tool.arg(dir).output().is_ok_and(|o| o.status.success());
    if !ok {
        println!("NOTE: update-desktop-database failed; the URL schemes may be known to the desktop only after a new login");
    }
}

/// Refuse a destination that is a symbolic link, is not a regular file, or is a
/// file panpak did not write. A missing destination is fine.
fn check_replaceable(path: &Path, what: &str, is_ours: &dyn Fn(&str) -> bool) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            bail_code!(
                ErrorCode::E2001,
                "refusing to replace {what} {}: it is a symbolic link",
                path.display()
            )
        }
        Ok(m) if !m.file_type().is_file() => {
            bail_code!(
                ErrorCode::E2001,
                "refusing to replace {what} {}: not a regular file",
                path.display()
            )
        }
        Ok(m) => {
            let ours = m.len() <= 1 << 20
                && fs::read(path)
                    .ok()
                    .and_then(|b| String::from_utf8(b).ok())
                    .is_some_and(|s| is_ours(&s));
            ensure_code!(
                ours,
                ErrorCode::E2001,
                "refusing to replace {what} {}: panpak did not create it (move or remove it, then retry)",
                path.display()
            );
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("inspect {}", path.display())),
    }
}

/// Write `content` to a temporary file in the same directory (created with
/// O_EXCL and O_NOFOLLOW), then rename it over `path`. The rename replaces a
/// link itself and never follows it. Refuses what `check_replaceable` refuses.
fn write_replacing(
    path: &Path,
    content: &str,
    mode: u32,
    what: &str,
    is_ours: &dyn Fn(&str) -> bool,
) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    check_replaceable(path, what, is_ours)?;
    let dir = path.parent().context("destination without a directory")?;
    let name = path
        .file_name()
        .context("destination without a file name")?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.panpak-tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let res = (|| -> Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)?;
        f.set_permissions(fs::Permissions::from_mode(mode))?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.with_context(|| format!("write {what} {}", path.display()))
}

/// shared-mime-info definition of `application/x-panpak`.
const MIME_XML: &str = include_str!("../../data/mime/panpak.xml");
/// `remove` deletes the installed file only while it still contains this text.
const MIME_MARKER: &str = "Installed by `panpak desktop-integration install`";
const MIME_FILE: &str = "panpak.xml";

/// Runs `update-mime-database` of the system (`hostprog`) on `mime_dir`. Warns, without failing, if the
/// program is not installed.
fn update_mime_database(mime_dir: &Path) -> Result<()> {
    let Some(mut tool) =
        crate::remove::find_tool("update-mime-database").map(std::process::Command::new)
    else {
        eprintln!("panpak: update-mime-database not found; run it on {} to refresh the MIME database (package shared-mime-info)", mime_dir.display());
        return Ok(());
    };
    match tool.arg(mime_dir).status() {
        Ok(st) if st.success() => Ok(()),
        Ok(st) => anyhow::bail!(
            "update-mime-database failed ({st}) on {}",
            mime_dir.display()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("panpak: update-mime-database not found; run it on {} to refresh the MIME database (package shared-mime-info)", mime_dir.display());
            Ok(())
        }
        Err(e) => Err(e).context("run update-mime-database"),
    }
}

/// `panpak desktop-integration install|remove`: per-user MIME type definition
/// under `$XDG_DATA_HOME/mime/packages`. Never writes outside the user data dir.
fn cmd_desktop_integration(install: bool) -> Result<()> {
    let mime_dir = dirs::data_dir().context("no data dir")?.join("mime");
    let file = mime_dir.join("packages").join(MIME_FILE);
    if install {
        fs::create_dir_all(file.parent().unwrap())?;
        if fs::read_to_string(&file).ok().as_deref() == Some(MIME_XML) {
            println!("already installed: {}", file.display());
        } else {
            fs::write(&file, MIME_XML).with_context(|| format!("write {}", file.display()))?;
            println!("installed: {}", file.display());
        }
        update_mime_database(&mime_dir)?;
        return Ok(());
    }
    match fs::read_to_string(&file) {
        Ok(s) if s.contains(MIME_MARKER) => {
            fs::remove_file(&file).with_context(|| format!("remove {}", file.display()))?;
            println!("removed: {}", file.display());
            update_mime_database(&mime_dir)?;
        }
        Ok(_) => println!("left alone (not installed by panpak): {}", file.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("not installed: {}", file.display())
        }
        Err(e) => return Err(e).with_context(|| format!("read {}", file.display())),
    }
    Ok(())
}

/// A yes or no question on the terminal, "no" by default: the letters after it and the words of a yes are those of its language. `own`: `question` is a text of the catalog, in
/// the language of the person.
fn asked_yes(question: &str, own: bool) -> Result<bool> {
    use panpak_core::{i18n, messages::YES_NO};
    let letters = if own { i18n::tr(YES_NO) } else { YES_NO.into() };
    print!("{question} {letters} ");
    std::io::stdout().flush()?;
    let mut ans = String::new();
    std::io::stdin().read_line(&mut ans)?;
    Ok(i18n::is_yes(&ans, own))
}

/// Ask a yes/no question on the terminal (`asked_yes`). Without a terminal the caller needs `--yes`.
fn confirm(question: &str, own: bool, yes: bool, cancelled: ErrorCode, what: &str) -> Result<()> {
    if yes {
        return Ok(());
    }
    ensure_code!(
        !json::asked() && std::io::IsTerminal::is_terminal(&std::io::stdin()),
        ErrorCode::E5004,
        "non-interactive stdin: pass --yes after checking the {what}"
    );
    ensure_code!(
        asked_yes(question, own)?,
        cancelled,
        "{what} not accepted: cancelled"
    );
    Ok(())
}

/// What the app gets as a session bus on this machine, in one line, for `install`, `update`, `apply` and `inspect`. It says what Panpak does,
/// not what the kernel blocks: without the view the bus is not filtered, and the level of the app says the rest (PANPAK-FORMAT.md §9.2).
fn bus_filter_state(view: bool, perms: Option<&panpak_core::Permissions>) -> String {
    use panpak_core::dbus::ProxyStatus::*;
    if panpak_core::allows_session_bus(perms) {
        return "the whole bus (the manifest lists its socket)".to_string();
    }
    if !view {
        return "not filtered (no isolated view)".to_string();
    }
    let user_bus =
        std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|rt| Path::new(&rt).join("bus").exists());
    match panpak_core::dbus::proxy_status() {
        Usable { .. } if user_bus => "filtered (xdg-dbus-proxy): appearance and inhibit portals, and what the permissions above ask for".to_string(),
        Usable { .. } => "none (no systemd user bus at $XDG_RUNTIME_DIR/bus)".to_string(),
        NotFound => "none (xdg-dbus-proxy is not installed: no portals, notifications or tray icon)".to_string(),
        TooOld { version, .. } => format!("none (xdg-dbus-proxy {}.{}.{} is older than 0.1.5)", version.0, version.1, version.2),
        Broken { .. } => "none (xdg-dbus-proxy does not work; see `panpak doctor`)".to_string(),
    }
}

/// How the permissions are written on this terminal.
fn perm_style() -> panpak_core::permissions::Style {
    panpak_core::permissions::Style::detect(std::io::IsTerminal::is_terminal(&std::io::stdout()))
}

/// Whether the installed app of this id has the consent to start without the isolated view (`panpak allow`, or a yes at a start): the
/// consent holds through updates, so `inspect <id>`, `install` and `update` of a package of the same id show it; `inspect` of a package file
/// does not, as the stub keeps the consent only for a start of the installed app. Gives its date; empty when that cannot be read, because the file alone is the consent.
fn allowed_outside(app_id: &str) -> Option<String> {
    panpak_core::validate_app_id(app_id).ok()?;
    let appdir = store_dir().ok()?.join("apps").join(app_id);
    panpak_core::outside::is_allowed(&appdir).then(|| {
        panpak_core::outside::allowed_at(&appdir)
            .map_or(String::new(), panpak_core::outside::local_date)
    })
}

/// What to say about how the app of `man` gets full access; none for one that cannot have it (`under_t`: `fullaccess::possible`). The question comes at a start in the isolated
/// view, until the person said no (a no stays for every package of that id), and not in protected mode.
fn full_access_how(
    man: &panpak_core::Manifest,
    under_t: usize,
    entries: &[panpak_core::Entry],
) -> Option<&'static str> {
    use panpak_core::fullaccess::{answer, pages_protected, possible, Answer};
    if !possible(man, under_t, true) || !pages_protected(man, entries) {
        return None;
    }
    if !panpak_core::view_status().usable() {
        return man
            .origin
            .is_some()
            .then_some(panpak_core::messages::FULL_ACCESS_HOW);
    }
    let refused = store_dir()
        .is_ok_and(|s| answer(&s.join("apps").join(&man.app.id), man) == Some(Answer::No));
    let protected = protected::status_of(&man.app.id).is_ok_and(|s| s.is_some());
    Some(
        if refused || protected || panpak_core::fullaccess::on_request(man) {
            panpak_core::messages::FULL_ACCESS_HOW
        } else {
            panpak_core::messages::FULL_ACCESS_WILL_ASK
        },
    )
}

/// `panpak full-access-ask <app-id>`, run by the stub at a start and waited for: the question of an app that asks for full access to the computer and that nobody answered yet
/// (PANPAK-FORMAT.md §3.1.14). In the terminal where there is one, else in a window; it opens on the no. A closed window and the end of the input are no answer: the app opens
/// protected and the question comes back. Where nobody can be asked a notification says how to answer. The stub reads the answer from the file, never from the status of this.
fn cmd_full_access_ask(app_id: &str) -> Result<()> {
    use crate::dialog::{ask_choice_in_a_window, Choice};
    use panpak_core::{
        fullaccess::{answer, give, may_be_given, on_request, refuse},
        i18n::{fill, is_yes, tr},
        messages as m,
    };
    use std::io::IsTerminal;
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let appdir = store.join("apps").join(app_id);
    let Some(man) = installed_manifest(&appdir) else {
        return Ok(());
    };
    if !may_be_given(&man)
        || on_request(&man)
        || answer(&appdir, &man).is_some()
        || protected::status_of(app_id)?.is_some()
    {
        return Ok(());
    }
    // One question at a time: another start of the app, while the person is asked, opens protected.
    let Ok(_asking) = panpak_core::applock::question(&store, app_id) else {
        return Ok(());
    };
    // What the person is asked about: the installed version, and what waits to take its place.
    let about = || {
        (
            panpak_core::durable::resolve_link(&appdir.join("current")).ok(),
            panpak_core::pending::staged_record(&appdir),
        )
    };
    let asked = about();
    // Only the domain that this package names: a later version of the same key may name another one, which nobody asked.
    let named =
        (man.trust.as_ref().and_then(|t| t.domain.as_deref())).map(panpak_core::domain::ascii_form);
    let confirmed = panpak_core::trust::read_known(&appdir)?
        .and_then(|s| s.confirmed)
        .map(|d| panpak_core::domain::ascii_form(&d))
        .filter(|d| Some(d) == named.as_ref());
    let name = remove::clean(&man.app.name);
    let vals = [
        ("name", name.clone()),
        ("id", app_id.to_string()),
        ("domain", confirmed.clone().unwrap_or_default()),
    ];
    let say = |t| fill(&tr(t), &vals);
    let tell_not_asked = || {
        remove::notify_lines(
            &say(m::FULL_ACCESS_NOT_ASKED),
            &[&say(m::FULL_ACCESS_HAS_NOT), &say(m::FULL_ACCESS_TO_GIVE)],
        );
    };
    let by = match (&man.origin, &confirmed) {
        (Some(_), _) => m::FULL_ACCESS_CONVERTED,
        (None, Some(_)) => m::FULL_ACCESS_BY_DOMAIN,
        (None, None) => m::FULL_ACCESS_BY_NOBODY,
    };
    let text = [
        say(m::FULL_ACCESS_ASK_WHAT),
        say(by),
        say(m::FULL_ACCESS_ASK_NO),
    ];
    // Not from the background of a shell (`app &`): reading the terminal there would stop the start. SAFETY: both only return a number.
    let foreground = || unsafe { libc::tcgetpgrp(0) == libc::getpgrp() };
    let terminal =
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && foreground();
    let choice = if terminal {
        eprintln!("{}\n{}", say(m::FULL_ACCESS_ASK), text.join("\n"));
        // What was typed before the question is no answer. SAFETY: tcflush only drops the input that waits on the terminal.
        unsafe { libc::tcflush(0, libc::TCIFLUSH) };
        eprint!("{} ", tr(m::FULL_ACCESS_PROMPT));
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            // A whole line: the end of the input after some keys is no answer.
            Ok(_) if !line.ends_with('\n') => Choice::Nothing,
            Ok(_) if is_yes(&line, true) => Choice::Second,
            Ok(_) => Choice::First,
            _ => Choice::Nothing,
        }
    } else {
        ask_choice_in_a_window(
            app_id,
            &say(m::FULL_ACCESS_ASK),
            &text.join("\n\n"),
            &tr(m::FULL_ACCESS_BUTTON_NO),
            &tr(m::FULL_ACCESS_BUTTON_YES),
        )
    };
    let yes = match choice {
        Choice::Second => true,
        Choice::First => false,
        Choice::Nothing => return Ok(()),
        Choice::NotShown => {
            tell_not_asked();
            return Ok(());
        }
    };
    // The question took time: an answer that came by `panpak allow` or `deny` meanwhile stays.
    let locks = panpak_core::applock::store_shared(&store, panpak_core::applock::WAIT)
        .and_then(|s| Ok((s, panpak_core::applock::lock(&store, app_id)?)));
    let held = match locks {
        Ok(l) => l,
        Err(e) => {
            if !terminal {
                tell_not_asked();
            }
            return Err(e);
        }
    };
    if answer(&appdir, &man).is_some() {
        return Ok(());
    }
    // A no is for every package of that id. A yes is only for what the person was asked about.
    if yes && (about() != asked || protected::status_of(app_id)?.is_some()) {
        drop(held);
        if terminal {
            let how = say(m::FULL_ACCESS_NOT_ASKED_HOW);
            eprintln!("{}. {how}", say(m::FULL_ACCESS_NOT_ASKED));
        } else {
            tell_not_asked();
        }
        return Ok(());
    }
    let told = if yes {
        give(&appdir, &man)?;
        say(m::FULL_ACCESS_GIVEN)
    } else {
        refuse(&appdir)?;
        say(m::FULL_ACCESS_REFUSED)
    };
    drop(held);
    if terminal {
        eprintln!("{told}");
    } else if !yes {
        // How to change it, also for who has no terminal open.
        remove::notify(&name, &told);
    }
    Ok(())
}

/// The date on which the person gave the installed app full access, when its next start uses it: not in protected mode, nor when the installed package cannot have it. Empty when
/// the date cannot be written.
fn full_access_since(app_id: &str) -> Option<String> {
    use panpak_core::fullaccess::{answer, asks, possible, Answer};
    panpak_core::validate_app_id(app_id).ok()?;
    let store = store_dir().ok()?;
    let appdir = store.join("apps").join(app_id);
    if !panpak_core::release::is_chosen(&appdir, panpak_core::fullaccess::FILE) {
        return None;
    }
    let rec = panpak_core::durable::resolve_link(&appdir.join("current")).ok()?;
    let o = panpak_core::record::open_verified(&rec).ok()?;
    let Some(Answer::Yes(at)) = answer(&appdir, &o.manifest).filter(|_| asks(&o.manifest)) else {
        return None;
    };
    let under_t = under_t_in_store(&o.footer.root, &o.raw_index);
    // Without the isolated view a package that is not converted does not start at all.
    let starts = o.manifest.origin.is_some() || panpak_core::view_status().usable();
    // A change of the key that was stopped half way: no full access until it is settled, as at the start.
    let settled = panpak_core::trust::read_known(&appdir)
        .is_ok_and(|s| s.is_some_and(|s| s.roots.len() == 1));
    let holds = starts
        && settled
        && possible(&o.manifest, under_t, true)
        && panpak_core::parse_index(&o.raw_index)
            .is_ok_and(|(_, e)| panpak_core::fullaccess::pages_protected(&o.manifest, &e))
        && protected::status_of(app_id).ok()?.is_none();
    holds.then(|| panpak_core::outside::local_date(at))
}

/// Print what the package may do and may not do, from the table of permissions, then how it is isolated and its extra start arguments.
fn print_permissions(
    man: &panpak_core::Manifest,
    under_t: usize,
    x11: Option<panpak_core::xcbpath::Sign>,
) {
    let man = &panpak_core::host::seen_here(man);
    for l in panpak_core::permissions::render_block(
        panpak_core::i18n::current(),
        perm_style(),
        man,
        panpak_core::permissions::Enforced::detect(),
        panpak_core::permissions::Shown {
            documents: panpak_core::permissions::documents_available(),
            starts: panpak_core::outside::starts_without_view(man, under_t),
            allowed: allowed_outside(&man.app.id).as_deref(),
            full: None,
            full_how: None,
            x11_sockets_open: x11_opens_sockets(x11),
            explain: false,
        },
    ) {
        println!("{l}");
    }
    print_isolation(man, x11);
}

/// Print how the package is isolated on this machine, and its extra start arguments and variables. `x11`: the sign of `x11_sign`.
fn print_isolation(man: &panpak_core::Manifest, x11: Option<panpak_core::xcbpath::Sign>) {
    let man = &panpak_core::host::seen_here(man);
    let view = panpak_core::view_status();
    let iso = panpak_core::socket_isolation(
        panpak_core::detect_abi().ok(),
        man.permissions.as_ref(),
        view.usable(),
        x11.is_some_and(|s| s.reads_path()),
    );
    println!("isolation layers: {}", iso.layers());
    if let panpak_core::ViewStatus::Unusable(why) = &view {
        println!("NOTE: no isolated view: {}", why.reason());
        // The commands come with what they reach (every program that runs bubblewrap).
        let (remedy, detail) = why.remedy_lines(Path::new("/"));
        for l in remedy.iter().chain(detail.iter()) {
            println!("      {l}");
        }
    }
    if let Some(w) = iso.level.warning() {
        println!("{w}");
    }
    println!(
        "session bus: {}",
        bus_filter_state(view.usable(), man.permissions.as_ref())
    );
    if let Some(l) = &man.launch {
        let args = l.args.as_deref().unwrap_or_default();
        if !args.is_empty() {
            println!("extra start arguments: {}", args.join(" "));
        }
        for (k, v) in l.env.iter().flatten() {
            println!("extra environment: {k}={v}");
        }
    }
}

/// The SBOM of a package that is served over HTTP, read with range requests: the footer, the manifest and its signature, the index, and only the chunks of the SBOM file
/// (the rest of the package is not downloaded). The signature is checked against the key that the manifest names, which shows that the file is whole and was signed by
/// whoever holds that key; the key itself is not checked against anything here, so the fingerprint is printed.
fn remote_sbom(
    url: &str,
    allow_insecure: bool,
    timeout_secs: u64,
) -> Result<(Vec<u8>, panpak_core::Manifest, [u8; 32])> {
    let agent = agent_for(url, allow_insecure, timeout_secs)?;
    let (foot, total) = http_suffix(&agent, url, panpak_core::FOOTER_LEN)?;
    let ft = panpak_core::parse_footer(total, &foot)?;
    panpak_core::check_layout(total, &ft)?;
    ensure!(
        ft.man_len <= panpak_core::MAX_MANIFEST_TOML,
        "remote manifest too large"
    );
    ensure!(
        ft.index_len <= panpak_core::MAX_INDEX_COMP,
        "remote index too large"
    );
    let mut downloaded = foot.len() as u64;
    let mut range = |start: u64, end: u64| -> Result<Vec<u8>> {
        let (b, t) = http_range(&agent, url, start, end)?;
        ensure!(t == total, "file changed during download ({total} vs {t})");
        downloaded += b.len() as u64;
        Ok(b)
    };
    let man_b = range(ft.man_off, ft.man_off + ft.man_len - 1)?;
    let sig_b = range(ft.man_off + ft.man_len, total - panpak_core::FOOTER_LEN - 1)?;
    let man = panpak_core::read_signed_manifest(&ft, &man_b, &sig_b)?;
    panpak_core::require_format(&man)?;
    let key = panpak_core::parse_pubkey(
        panpak_core::trust::require(&man)?
            .root
            .first()
            .context("[trust] has no root")?,
    )?;
    let signed = panpak_core::package_message(ft.version, ft.flags, &ft.root, &man_b);
    key.verify_strict(&signed, &ed25519_dalek::Signature::from_bytes(&panpak_core::parse_sig_block(&sig_b)?))
        .map_err(|_| coded(ErrorCode::E1001, "invalid remote signature: the package is not whole or was not signed by the key it names"))?;
    panpak_core::check_format(&man)?;
    panpak_core::trust::check(&man)?;
    panpak_core::check_release(&man)?;
    panpak_core::validate_manifest(&man)?;
    ensure!(
        man.sbom.is_some(),
        "this package has no SBOM: it was made before `panpak pack` wrote one"
    );
    let index_comp = range(ft.index_off, ft.index_off + ft.index_len - 1)?;
    let index_raw = panpak_core::decode_capped(&index_comp, panpak_core::MAX_INDEX_RAW)?;
    ensure_code!(blake3::hash(&index_raw).as_bytes() == &ft.root, ErrorCode::E0004, "remote root hash mismatch: corrupt or tampered download, retry; if it persists do not trust the file");
    let (chunks, entries) = panpak_core::parse_index(&index_raw)?;
    let want = Path::new(panpak_core::sbom::PATH);
    let entry = entries
        .iter()
        .find(|e| e.path == want)
        .with_context(|| format!("{} is not in the package", panpak_core::sbom::PATH))?;
    let Kind::File { chunks: ids } = &entry.kind else {
        bail!("{} is not a regular file", panpak_core::sbom::PATH)
    };
    let raw_total: u64 = ids
        .iter()
        .map(|&i| chunks.get(i as usize).map_or(u64::MAX, |c| c.raw as u64))
        .fold(0, u64::saturating_add);
    ensure!(
        raw_total <= panpak_core::sbom::MAX_SBOM as u64,
        "the SBOM is larger than {} bytes",
        panpak_core::sbom::MAX_SBOM
    );
    let mut dec = panpak_core::ChunkDecoder::new()?;
    let (mut bytes, mut raw) = (Vec::new(), Vec::new());
    let mut wanted: Vec<&panpak_core::Chunk> = ids
        .iter()
        .map(|&i| chunks.get(i as usize).context("bad chunk id"))
        .collect::<Result<_>>()?;
    for c in wanted.drain(..) {
        ensure!(
            c.off
                .checked_add(c.comp as u64)
                .is_some_and(|e| e <= ft.index_off),
            "chunk outside region: {c:?}"
        );
        dec.decode(
            &range(c.off, c.off + c.comp as u64 - 1)?,
            c.raw as u64,
            &mut raw,
        )?;
        panpak_core::verify_chunk(c, &raw)?;
        bytes.extend_from_slice(&raw);
    }
    let summary = panpak_core::sbom::check(&bytes, &man)?;
    eprintln!("panpak: {} {} signed with the key {} (the key is not checked against any you trust); SBOM coverage {}; {downloaded} of {total} bytes downloaded", man.app.name, panpak_core::version_label(&man), panpak_core::fingerprint(&key), summary.coverage);
    Ok((bytes, man, ft.root))
}

/// `panpak sbom [--export] <package | app id | URL>`: the software bill of materials that the manifest signs, as it is in the package (CycloneDX 1.6 JSON), on the
/// standard output. With `--export` the complete document for a scanner: the same, with the name, id and version of the app, a serial number and the time added from the
/// signed manifest (the file of the package has none, so that the same files are the same bytes).
fn cmd_sbom(arg: &str, export: bool, allow_insecure: bool, timeout_secs: u64) -> Result<()> {
    use std::io::Write as _;
    let (bytes, man, root) = if arg.starts_with("https://") || arg.starts_with("http://") {
        remote_sbom(arg, allow_insecure, timeout_secs)?
    } else {
        let given = Path::new(arg);
        let path = if given.is_file() {
            given.to_path_buf()
        } else {
            store_dir()?.join("apps").join(arg).join("current")
        };
        ensure_code!(path.exists(), ErrorCode::E5001, "{arg}: not a package file, not an installed app and not an address (see `panpak list`)");
        let mut o = panpak_core::record::open_verified(&path)?;
        ensure!(
            o.manifest.sbom.is_some(),
            "this package has no SBOM: it was made before `panpak pack` wrote one"
        );
        let found = if o.is_record {
            let tree = store_dir()?
                .join("trees")
                .join(panpak_core::hex(&o.footer.root));
            ensure_code!(tree.join(".complete").exists(), ErrorCode::E2007, "the files of the installed version are missing from the store: run `panpak repair {arg}`");
            panpak_core::sbom::load_from_tree(&tree, &o.manifest)?
        } else {
            panpak_core::sbom::load_from_package(&mut o.file, &o.raw_index, &o.manifest)?
        };
        (
            found.context("this package has no SBOM")?,
            o.manifest.clone(),
            o.footer.root,
        )
    };
    let bytes = if export {
        // SOURCE_DATE_EPOCH (https://reproducible-builds.org/specs/source-date-epoch/) makes the export reproducible too.
        let now = std::env::var("SOURCE_DATE_EPOCH")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
            });
        panpak_core::sbom::export(&bytes, &man, &root, now)?
    } else {
        bytes
    };
    std::io::stdout()
        .write_all(&bytes)
        .context("write the SBOM")?;
    Ok(())
}

/// `panpak inspect [--json] <package or app id>`: what a package is, who signed it, what it may do and may not do, and how it is isolated.
/// One line for `inspect` of a converted app when scripts of the app set `LD_LIBRARY_PATH` themselves (a launcher of the AppImage: Shotcut's `usr/bin/shotcut`). The
/// scripts are the ones that the signed index marks (no file is read).
fn scripts_with_own_library_path(o: &panpak_core::record::Opened) -> Option<String> {
    let found = panpak_core::libpath::scripts_setting_the_path(&o.raw_index).ok()?;
    if found.is_empty() {
        return None;
    }
    let shown: Vec<&str> = found.iter().take(3).map(String::as_str).collect();
    let more = if found.len() > 3 {
        format!(" and {} more", found.len() - 3)
    } else {
        String::new()
    };
    Some(format!("note: {}{more} set{} LD_LIBRARY_PATH itself, so the library path of panpak does not reach the programs they start (the scripts of the app are not rewritten)", shown.join(", "), if found.len() > 1 { "" } else { "s" }))
}

/// The report of the modules of an opened package or record (checked against the hash that the manifest signs); `None` when there is none or it cannot be read.
fn modules_report_of(o: &mut panpak_core::record::Opened) -> Option<panpak_core::modules::Report> {
    if o.is_record {
        let tree = store_dir()
            .ok()?
            .join("trees")
            .join(panpak_core::hex(&o.footer.root));
        if !tree.join(".complete").exists() {
            return None;
        }
        panpak_core::modules::load_from_tree(&tree, &o.manifest)
            .ok()
            .flatten()
    } else {
        panpak_core::modules::load_from_package(&mut o.file, &o.raw_index, &o.manifest)
            .ok()
            .flatten()
    }
}

/// The libraries that only modules ask for and that neither the package nor this system has: the modules that ask for them will not load. From the signed report; no
/// file of the tree is read.
fn modules_not_available(
    report: Option<&panpak_core::modules::Report>,
) -> Vec<panpak_core::modules::Unbundled> {
    let Some(report) = report else {
        return Vec::new();
    };
    if report.unbundled.is_empty() {
        return Vec::new();
    }
    let host = panpak_core::abi::host_libs();
    report
        .unbundled
        .iter()
        .filter(|u| !host.contains_key(&u.lib))
        .cloned()
        .collect()
}

/// The secondary programs of an app that will not work on this system (PANPAK-FORMAT.md §7.2), each with the libraries it lacks: neither the package nor the
/// system has them. From the signed report and the libraries of the system now: a library installed later takes the program off the list. Only for a converted
/// package (§7.9): for a built one such a library is an error where the app is made ready.
fn programs_not_working(
    report: &panpak_core::modules::Report,
    converted: bool,
) -> Vec<(String, Vec<String>)> {
    if !converted || report.secondary.iter().all(|s| s.libs.is_empty()) {
        return Vec::new();
    }
    let host = panpak_core::abi::host_libs();
    report.programs_missing(|l| host.contains_key(l))
}

/// What `install` says when some programs of the app will not work here (`programs_not_working`); the comparison with the original file is for a converted app.
fn install_not_working_text(
    name: &str,
    converted: bool,
    missing: &[(String, Vec<String>)],
) -> String {
    let mut t = format!(
        "panpak install: {} program(s) of {name} will not work on this computer: libraries of the system that they need are missing{}. {name} itself starts normally. If the libraries are installed later, these programs work too, without installing {name} again.",
        missing.len(),
        if converted { ", as with the original AppImage" } else { "" }
    );
    for (program, libs) in missing {
        t.push_str(&format!("\n  {program}: missing {}", libs.join(", ")));
    }
    t
}

/// The line of `doctor` when the runtime folder of the session is where the view cannot make it (the stub refuses the start with
/// `PANPAK-E3003`): in the home, or below `/var/tmp` or `/dev/shm`, by its name or by its real path. `None` when it is not.
fn runtime_dir_not_for_view() -> Option<String> {
    let rt = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    if !rt.is_absolute() {
        return None;
    }
    let real = fs::canonicalize(&rt).unwrap_or_else(|_| rt.clone());
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute() && h != Path::new("/"));
    let real_home = home.as_ref().and_then(|h| fs::canonicalize(h).ok());
    let in_home = [Some(&rt), Some(&real)].into_iter().flatten().any(|p| {
        home.as_ref().is_some_and(|h| p.starts_with(h))
            || real_home.as_ref().is_some_and(|h| p.starts_with(h))
    });
    let written = ["/var/tmp", "/dev/shm"]
        .into_iter()
        .find(|w| rt.starts_with(w) || real.starts_with(w));
    let place = if in_home {
        "in your home folder".to_string()
    } else {
        format!("below {}, a folder that apps write", written?)
    };
    // SAFETY: getuid has no failure and no side effect.
    let uid = unsafe { libc::getuid() };
    let shown: String = rt
        .display()
        .to_string()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    Some(format!("runtime folder: XDG_RUNTIME_DIR is {shown}, {place}; the isolated view cannot make it there, so apps in the view do not start (PANPAK-E3003). Set XDG_RUNTIME_DIR to a folder outside your home that only you can open (on most systems the login makes /run/user/{uid}) where it is set now, such as a shell profile or a session script, then log out and back in"))
}

/// The line of `doctor` for the apps with their own sandbox (PANPAK-FORMAT.md §9.10): available when the isolated view works and, in a view, the test child
/// of every profile can make its namespaces (this program, run in the view by bwrap with `own-sandbox-probe`). Where AppArmor restricts user namespaces, the
/// cause is the state of the sandbox helper when it is not usable; wherever its folder is there, a second line says which accounts may run it.
fn own_sandbox_doctor_line(view: bool) {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    use panpak_core::HelperState;
    let helper = panpak_core::userns_restricted().then(panpak_core::helper_state);
    let cause = match helper {
        _ if !view => Some(m::DOCTOR_OWN_SANDBOX_NO_VIEW),
        Some(HelperState::Missing) => Some(m::DOCTOR_OWN_SANDBOX_HELPER_MISSING),
        Some(HelperState::NotLoaded) => Some(m::DOCTOR_OWN_SANDBOX_HELPER_NOT_LOADED),
        Some(HelperState::NotAllowed) => Some(m::DOCTOR_OWN_SANDBOX_HELPER_NOT_ALLOWED),
        _ if !own_sandbox_probe_in_view() => Some(m::DOCTOR_OWN_SANDBOX_NO_USERNS),
        _ => None,
    };
    match cause {
        None => println!("OK   {}", tr(m::DOCTOR_OWN_SANDBOX_AVAILABLE)),
        Some(c) => println!(
            "NOTE {}",
            fill(
                &tr(m::DOCTOR_OWN_SANDBOX_NOT_AVAILABLE),
                &[("cause", tr(c).into_owned())]
            )
        ),
    }
    // The copy that the starts use, where "Allow" would find nothing to install.
    if view
        && helper == Some(HelperState::Missing)
        && store_dir().is_ok_and(|s| copy_without_helper(&dsk::stable_panpak(&s)))
    {
        println!(
            "     {} ({})",
            tr(m::INCOMPLETE_COPY),
            panpak_core::SANDBOX_HELPER_FILE
        );
    }
    if let Some(access) = panpak_core::helper_access() {
        let accounts = helper_accounts_text(
            panpak_core::i18n::current(),
            &access,
            account_name,
            group_name,
        );
        println!(
            "     {}",
            fill(&tr(m::DOCTOR_HELPER_ACCOUNTS), &[("accounts", accounts)])
        );
    }
    if view && helper == Some(HelperState::NotAllowed) {
        // SAFETY: getuid has no failure case.
        let me = account_name(unsafe { libc::getuid() }).unwrap_or_else(|| "$USER".to_string());
        let dir = Path::new(panpak_core::SANDBOX_HELPER)
            .parent()
            .unwrap_or(Path::new("/"));
        // The mask stays `--x` (approved 2026-12-15): without it setfacl would give back the rights of an entry that the mask cut.
        let command = format!(
            "sudo setfacl -m u:{me}:x,m::x {} {}",
            dir.display(),
            panpak_core::SANDBOX_HELPER
        );
        println!(
            "     {}",
            fill(&tr(m::DOCTOR_HELPER_ALLOW), &[("command", command)])
        );
    }
}

/// The list of the line "accounts that can use it" of `doctor`: root first, then the accounts and the groups with an entry, by name (an account
/// that no longer exists by its number, said so); "every account" alone when every other account may.
fn helper_accounts_text(
    lang: Option<&panpak_core::i18n::Catalog>,
    access: &panpak_core::HelperAccess,
    user: impl Fn(u32) -> Option<String>,
    group: impl Fn(u32) -> Option<String>,
) -> String {
    use panpak_core::i18n::fill;
    use panpak_core::messages as m;
    let tr = |id| panpak_core::i18n::tr_in(lang, id);
    if access.others {
        return tr(m::DOCTOR_HELPER_EVERY_ACCOUNT).into_owned();
    }
    let mut out = vec![user(0).unwrap_or_else(|| "root".to_string())];
    for &u in access.users.iter().filter(|u| **u != 0) {
        out.push(
            user(u).unwrap_or_else(|| fill(&tr(m::DOCTOR_HELPER_GONE), &[("uid", u.to_string())])),
        );
    }
    for &g in &access.groups {
        let name = group(g).unwrap_or_else(|| g.to_string());
        out.push(fill(&tr(m::DOCTOR_HELPER_GROUP), &[("name", name)]));
    }
    out.join(", ")
}

/// The name of an account, from the system's list of accounts; `None` when no account has this number.
fn account_name(uid: u32) -> Option<String> {
    let mut buf = vec![0u8; 16384];
    // SAFETY: an all-zero passwd is a valid value for the call to fill.
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: a passwd, a buffer of the length given and a result pointer, all alive to the end of the call; the name is read only on success.
    let rc =
        unsafe { libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr().cast(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() || pw.pw_name.is_null() {
        return None;
    }
    // SAFETY: on success pw_name points to a NUL-terminated string inside `buf`, still alive.
    let name = unsafe { std::ffi::CStr::from_ptr(pw.pw_name) };
    Some(
        name.to_string_lossy()
            .chars()
            .filter(|c| !c.is_control())
            .collect(),
    )
}

/// The name of a group, from the system's list of groups; `None` when no group has this number.
fn group_name(gid: u32) -> Option<String> {
    let mut buf = vec![0u8; 65536];
    // SAFETY: an all-zero group is a valid value for the call to fill.
    let mut gr: libc::group = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::group = std::ptr::null_mut();
    // SAFETY: a group, a buffer of the length given and a result pointer, all alive to the end of the call; the name is read only on success.
    let rc =
        unsafe { libc::getgrgid_r(gid, &mut gr, buf.as_mut_ptr().cast(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() || gr.gr_name.is_null() {
        return None;
    }
    // SAFETY: on success gr_name points to a NUL-terminated string inside `buf`, still alive.
    let name = unsafe { std::ffi::CStr::from_ptr(gr.gr_name) };
    Some(
        name.to_string_lossy()
            .chars()
            .filter(|c| !c.is_control())
            .collect(),
    )
}

/// The test child in a view of its own: the user and PID namespaces of the view, the system read-only, and this program run in it with `own-sandbox-probe`.
/// The view is built as the one of such an app: through the sandbox helper where it is usable.
fn own_sandbox_probe_in_view() -> bool {
    let Ok(me) = std::env::current_exe() else {
        return false;
    };
    let Ok(mut bwrap) = panpak_core::view_command(true) else {
        return false;
    };
    bwrap
        .args([
            "--unshare-user",
            "--unshare-pid",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--ro-bind",
            "/proc/sys",
            "/proc/sys",
            "--tmpfs",
            "/tmp",
            "--",
        ])
        .arg(&me)
        .arg("own-sandbox-probe")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The lines of `inspect` for the states of the running copies: one line (and its detail) for each state found, in a fixed order; with no copy open, the
/// line that says so. `no_permission`: the app has the permission `inner_sandbox` and this system does not let it use it.
fn own_sandbox_lines(
    states: &[panpak_core::inner_sandbox::Running],
    no_permission: bool,
) -> Vec<String> {
    use panpak_core::i18n::tr;
    use panpak_core::inner_sandbox::Running;
    use panpak_core::messages as m;
    if no_permission && states.iter().all(|s| *s == Running::NotOn) {
        return vec![
            tr(m::OWN_SANDBOX_NO_PERMISSION).into_owned(),
            format!("  {}", tr(m::OWN_SANDBOX_NO_PERMISSION_DETAIL)),
        ];
    }
    if states.is_empty() {
        return vec![tr(m::OWN_SANDBOX_CLOSED).into_owned()];
    }
    let mut out = Vec::new();
    for (state, line, detail) in [
        (Running::On, m::OWN_SANDBOX_ON, None),
        (
            Running::Partly,
            m::OWN_SANDBOX_PARTLY,
            Some(m::OWN_SANDBOX_PARTLY_DETAIL),
        ),
        (
            Running::NotOn,
            m::OWN_SANDBOX_NOT_ON,
            Some(m::OWN_SANDBOX_NOT_ON_DETAIL),
        ),
        (
            Running::OffByApp,
            m::OWN_SANDBOX_OFF_BY_APP,
            Some(m::OWN_SANDBOX_OFF_BY_APP_DETAIL),
        ),
        (
            Running::OffByYou,
            m::OWN_SANDBOX_OFF_BY_YOU,
            Some(m::OWN_SANDBOX_OFF_BY_YOU_DETAIL),
        ),
    ] {
        if states.contains(&state) {
            out.push(tr(line).into_owned());
            out.extend(detail.map(|d| format!("  {}", tr(d))));
        }
    }
    out
}

/// The same for the copies with full access, which have nothing of Panpak around them. None: a copy that could not be read.
fn own_sandbox_lines_outside(
    states: &[Option<panpak_core::inner_sandbox::Running>],
) -> Vec<String> {
    use panpak_core::i18n::tr;
    use panpak_core::inner_sandbox::Running;
    use panpak_core::messages as m;
    let mut out = Vec::new();
    for (state, line, detail) in [
        (Some(Running::On), m::OWN_SANDBOX_ON, None),
        (
            Some(Running::Partly),
            m::OWN_SANDBOX_PARTLY,
            Some(m::OWN_SANDBOX_PARTLY_DETAIL),
        ),
        (
            Some(Running::NotOn),
            m::OWN_SANDBOX_NOT_ON,
            Some(m::OWN_SANDBOX_NOT_ON_OUTSIDE),
        ),
        (
            Some(Running::OffByApp),
            m::OWN_SANDBOX_OFF_BY_APP,
            Some(m::OWN_SANDBOX_OFF_BY_APP_OUTSIDE),
        ),
        (None, m::OWN_SANDBOX_NOT_READ, None),
    ] {
        if states.contains(&state) {
            out.push(tr(line).into_owned());
            out.extend(detail.map(|d| format!("  {}", tr(d))));
        }
    }
    out
}

fn cmd_inspect(arg: &str, json: bool) -> Result<()> {
    use panpak_core::permissions as perms;
    let given = Path::new(arg);
    // In a document a file is what comes after `--`, and anything else is an app: a file with the name of an app in the current folder does not take its place.
    let is_file = if json {
        json::after_dashes()
    } else {
        given.is_file()
    };
    let path = if is_file {
        // Not a pipe or a device: opening one could wait for ever.
        ensure_code!(
            given.is_file(),
            ErrorCode::E5001,
            "{arg}: not a package file"
        );
        given.to_path_buf()
    } else {
        if json {
            // An id is an id, also when a file has that name.
            let id = panpak_core::validate_app_id(arg);
            ensure_code!(
                id.is_ok() || !Path::new(arg).is_file(),
                ErrorCode::E5001,
                "{arg}: with --json a file goes after --"
            );
            id?;
        }
        let path = store_dir()?.join("apps").join(arg).join("current");
        ensure_code!(
            !json || path.exists(),
            ErrorCode::E2004,
            "{arg} is not installed"
        );
        path
    };
    ensure_code!(
        path.exists(),
        ErrorCode::E5001,
        "{arg}: not a package file and not an installed app (see `panpak list`)"
    );
    let mut opened = panpak_core::record::open_verified(&path)?;
    let mut man = opened.manifest.clone();
    if !is_file {
        // What the person allowed is shown as what the package asks for.
        panpak_core::release::apply_own_programs(&mut man, &store_dir()?.join("apps").join(arg));
    }
    let report = modules_report_of(&mut opened);
    let unavailable = modules_not_available(report.as_ref());
    let not_working = report
        .as_ref()
        .map(|r| programs_not_working(r, man.origin.is_some()))
        .unwrap_or_default();
    let key = man
        .trust
        .as_ref()
        .and_then(|t| t.root.first().cloned())
        .unwrap_or_default();
    let fp = panpak_core::parse_pubkey(&key)
        .map(|vk| panpak_core::fingerprint(&vk))
        .unwrap_or_else(|_| "?".into());
    let (lang, style) = (panpak_core::i18n::current(), perm_style());
    let enf = perms::Enforced::detect();
    // The page of an app holds for this session. The text of `inspect` says the rule where X11 is not given.
    let here = panpak_core::host::seen_here(&man);
    if json || has_x11(&here) {
        man = here;
    }
    let mut items = perms::items_with(lang, &man, perms::documents_available());
    perms::set_audio_detail(lang, &mut items, enf, &man);
    let under_t = under_t_without_view(&opened.footer.root, &opened.raw_index);
    let starts = panpak_core::outside::starts_without_view(&man, under_t);
    // The consent is the installed app's: a package file asks at its own start (PANPAK-FORMAT.md §7.9), so only `inspect <id>` uses it.
    let allowed = allowed_outside(&man.app.id).filter(|_| !is_file);
    let full = full_access_since(&man.app.id).filter(|_| !is_file);
    let raw = opened.raw_index.clone();
    let x11 = {
        let entries = panpak_core::parse_index(&opened.raw_index)
            .map(|(_, e)| e)
            .ok();
        if opened.is_record {
            let tree = store_dir()?
                .join("trees")
                .join(panpak_core::hex(&opened.footer.root));
            x11_sign(&man, entries.as_deref(), &mut read_from_store_tree(tree))
        } else {
            x11_sign(
                &man,
                entries.as_deref(),
                &mut read_from_package(&mut opened.file, &raw),
            )
        }
    };
    perms::set_x11_detail(lang, &mut items, x11_opens_sockets(x11));
    // Only for an installed app: the person took it out of the menu with `panpak hide`.
    let menu_hidden =
        !is_file && store_dir().is_ok_and(|s| dsk::is_menu_hidden(&s.join("apps").join(arg)));
    // What takes the identity with the portals from an installed app (its entry or its launcher), if anything.
    let identity = if is_file {
        None
    } else {
        desktop_path(&man.app.id)
            .ok()
            .zip(dirs::home_dir())
            .and_then(|(e, h)| dsk::identity_problem(&e, &h.join(".local/bin").join(&man.app.id)))
    };
    // The sides of the glibc, Wayland and GLib families (PANPAK-FORMAT.md §7.7): from the resolution of the start for an installed app, from the
    // manifest for a file.
    let families = if is_file {
        families::from_manifest(&man)
    } else {
        families::of_tree(
            &store_dir()?
                .join("trees")
                .join(panpak_core::hex(&opened.footer.root)),
            &man,
        )
    };
    if json {
        #[derive(serde::Serialize)]
        struct NotWorking {
            program: String,
            missing: Vec<String>,
        }
        #[derive(serde::Serialize)]
        struct Inspected<'a> {
            id: &'a str,
            name: String,
            version: String,
            key_fingerprint: &'a str,
            /// The app as in the list, when `arg` is an installed one.
            app: Option<frontend::App>,
            permissions: frontend::Permissions,
            modules_not_available: Vec<String>,
            programs_not_working: Vec<NotWorking>,
            sbom_coverage: Option<&'a str>,
            menu_hidden: bool,
            identity_problem: Option<&'static str>,
            families: families::Document<'a>,
        }
        let protection = panpak_core::protection::of(
            lang,
            &man,
            enf,
            starts,
            allowed.as_deref(),
            full.as_deref(),
        );
        if full.is_none() {
            perms::add_no_view_row(lang, &mut items, enf, starts, allowed.is_some());
        }
        return json::print(Inspected {
            id: &man.app.id,
            name: json::third_party(&man.app.name),
            version: if panpak_core::version_is_made(&man) {
                String::new()
            } else {
                json::third_party(&man.app.version)
            },
            key_fingerprint: &fp,
            app: if is_file {
                None
            } else {
                frontend::one(&man.app.id)?
            },
            permissions: frontend::permissions(
                &man,
                &items,
                enf,
                protection,
                full.is_some(),
                !is_file,
            ),
            modules_not_available: unavailable
                .iter()
                .map(|u| json::third_party(&u.lib))
                .collect(),
            programs_not_working: not_working
                .iter()
                .map(|(p, libs)| NotWorking {
                    program: json::third_party(p),
                    missing: libs.iter().map(|l| json::third_party(l)).collect(),
                })
                .collect(),
            sbom_coverage: man.sbom.as_ref().map(|s| s.coverage.as_str()),
            menu_hidden,
            identity_problem: identity.map(|w| match w {
                dsk::IdentityProblem::EntryMissing => "entry_missing",
                dsk::IdentityProblem::EntryHidden => "entry_hidden",
                dsk::IdentityProblem::LauncherMissing => "launcher_missing",
            }),
            families: families::document(&families),
        });
    }
    println!(
        "{} {} ({})",
        man.app.name,
        panpak_core::version_label(&man),
        man.app.id
    );
    println!("signed with the key {fp}");
    println!("key: {key}");
    if let Some(why) = identity {
        println!("menu: {}", identity_line(why, &man.app.name, &man.app.id));
    }
    if menu_hidden {
        println!("menu: hidden from the menu by your choice; all its functions work (`panpak show {}` puts it back)", man.app.id);
    }
    if !is_file
        && store_dir()
            .ok()
            .and_then(|s| fast_start_off(&s, arg))
            .is_some()
    {
        let why = panpak_core::i18n::tr(panpak_core::messages::FAST_START_OFF);
        println!(
            "{}",
            panpak_core::i18n::fill(
                &panpak_core::i18n::tr(panpak_core::messages::INSPECT_START_LINE),
                &[("why", why.into_owned())]
            )
        );
    }
    // An app that shows web pages: the state of the running copies (PANPAK-FORMAT.md §9.10), read now and never saved. An app without the permission has a line only
    // when one of its processes shows pages.
    let own = panpak_core::inner_sandbox::of(&man);
    let profile = own.unwrap_or(&panpak_core::inner_sandbox::CHROMIUM);
    let states = panpak_core::inner_sandbox::running(profile, &man.app.id);
    let mut outside = Vec::new();
    // The copies with full access run outside the view, and are known by the files that they run.
    if !is_file && panpak_core::fullaccess::asks(&man) {
        let tree = store_dir()?
            .join("trees")
            .join(panpak_core::hex(&opened.footer.root));
        outside = panpak_core::inner_sandbox::running_outside(profile, &tree);
        // Open and not found, as a copy of the version before an update: "closed" would be false.
        if own.is_some() && states.is_empty() && outside.is_empty() && app_is_open(&man.app.id) {
            outside.push(None);
        }
    }
    if !states.is_empty() || own.is_some() && outside.is_empty() {
        let no_permission = own.is_some()
            && panpak_core::userns_restricted()
            && panpak_core::helper_state() != panpak_core::HelperState::Usable;
        for line in own_sandbox_lines(&states, no_permission) {
            println!("{line}");
        }
    }
    for line in own_sandbox_lines_outside(&outside) {
        println!("{line}");
    }
    if !is_file {
        let tree = store_dir()?
            .join("trees")
            .join(panpak_core::hex(&opened.footer.root));
        let (chunks, entries) = panpak_core::parse_index(&opened.raw_index)?;
        if webengine::would_have_it_now(&man, (&chunks, &entries), &tree) {
            println!(
                "{}",
                panpak_core::i18n::tr(panpak_core::messages::OWN_SANDBOX_CONVERTED_BEFORE)
            );
        }
    }
    if let Some(d) = man.trust.as_ref().and_then(|t| t.domain.as_deref()) {
        println!(
            "domain: {} (named by the author; `panpak install` asks it to confirm the key)",
            panpak_core::domain::ascii_form(d)
        );
    }
    if let Some(s) = &man.sbom {
        println!(
            "SBOM: {} coverage (`panpak sbom --export {arg}` gives it to a scanner)",
            s.coverage
        );
    }
    if let Some(o) = &man.origin {
        println!(
            "converted from {} (NOT verified by the author; signed by the converter, not upstream)",
            o.converted_from
        );
        if let Some(u) = &o.update_info {
            println!("{}", panpak_core::updinfo::shown(u));
        }
        // The scripts of the app are not rewritten; one that sets LD_LIBRARY_PATH itself overrides the library path of panpak for the programs it starts.
        if let Some(line) = scripts_with_own_library_path(&opened) {
            println!("{line}");
        }
    }
    for l in families::lines(&families, panpak_core::i18n::current()) {
        println!("{l}");
    }
    println!();
    let lines = perms::render_block(
        lang,
        style,
        &man,
        enf,
        perms::Shown {
            documents: perms::documents_available(),
            starts,
            allowed: allowed.as_deref(),
            full: full.as_deref(),
            full_how: if opened.is_record {
                panpak_core::fullaccess::may_be_given(&man)
                    .then(|| panpak_core::parse_index(&raw).ok())
                    .flatten()
                    .and_then(|(_, entries)| {
                        let under_t = under_t_in_store(&opened.footer.root, &raw);
                        full_access_how(&man, under_t, &entries)
                    })
            } else {
                // A package that is not installed: whether it can have it is known when its files are there, at the end of `install`.
                None
            },
            x11_sockets_open: x11_opens_sockets(x11),
            explain: true,
        },
    );
    for l in &lines {
        println!("{l}");
    }
    if full.is_none() {
        println!();
        print_isolation(&man, x11);
    } else if let Some(args) =
        (man.launch.as_ref().and_then(|l| l.args.as_ref())).filter(|a| !a.is_empty())
    {
        println!("extra start arguments: {}", args.join(" "));
    }
    if !not_working.is_empty() {
        println!();
        println!("programs that will not work on this system (libraries of the system that they need are missing; the app starts, and these programs do not):");
        for (program, libs) in &not_working {
            println!("  {program}: missing {}", libs.join(", "));
        }
    }
    if !unavailable.is_empty() {
        println!();
        println!("not available on this system (only modules of the app ask for them; the app starts, and these modules do not load):");
        for u in &unavailable {
            let more = if u.count > u.by.len() {
                format!(" and {} more", u.count - u.by.len())
            } else {
                String::new()
            };
            println!("  {}: asked by {}{more}", u.lib, u.by.join(", "));
        }
    }
    Ok(())
}

/// New permissions are never accepted by `--yes` (that flag is for the key of a new app).
/// They need an answer at a terminal, or `--accept-new-permissions`.
fn accept_new_permissions(
    old: &panpak_core::Manifest,
    new: &panpak_core::Manifest,
    sockets: bool,
    yes: bool,
    accept: bool,
    what: &str,
) -> Result<()> {
    use panpak_core::{i18n::tr, permissions as perms};
    if perms::added(old, new).is_empty() && !sockets {
        return Ok(());
    }
    let lang = panpak_core::i18n::current();
    println!(
        "{}",
        tr(match what {
            "update" => "This update asks for more than the version you have:",
            "repair" => panpak_core::messages::REPAIR_ASKS,
            _ => "This package asks for more than the version you have:",
        })
    );
    let (line, rows) = perms::render_added(
        lang,
        perm_style(),
        old,
        new,
        sockets,
        perms::Enforced::detect(),
    );
    if let Some(l) = line {
        println!("{l}");
    }
    for r in rows {
        println!("  {r}");
    }
    println!(
        "{}",
        tr(if what == "repair" {
            panpak_core::messages::REPAIR_NO
        } else {
            "If you do not accept, you stay on the current version."
        })
    );
    if accept {
        return Ok(());
    }
    let terminal = !json::asked() && std::io::IsTerminal::is_terminal(&std::io::stdin());
    ensure_code!(
        terminal && !yes,
        ErrorCode::E5004,
        "new permissions need your confirmation: --yes does not accept them. Run the command at a terminal and answer the question, or pass --accept-new-permissions after reading the list above"
    );
    confirm(
        &tr("Accept them?"),
        true,
        false,
        ErrorCode::E1003,
        "new permissions",
    )
}

/// The data that the package of an install opens, as it was decided with the person (PANPAK-FORMAT.md 6.11).
enum DataChoice {
    /// The space of its owner. `true`: a person was asked again, and the question does not come back.
    Its(Space, bool),
    /// The data that a person gave to it.
    Given(Space),
    /// A space of its own.
    New {
        /// There are data that nobody was asked about: the question comes back.
        pending: bool,
        /// A person chose to start from scratch: nobody has to be told that there are other data.
        asked: bool,
    },
}

/// Whose data the package of `man` opens, with the questions that it needs. `who` says who confirms the package. `use_data` is `--use-existing-data`; with no terminal, or with `yes`, nobody
/// is asked, and the app starts without data.
fn choose_data(
    store: &Path,
    man: &Manifest,
    package: &str,
    who: &str,
    use_data: bool,
    yes: bool,
) -> Result<DataChoice> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    use panpak_core::owners::{Doubt, Place};
    let place = panpak_core::owners::place_for(store, man, package)?;
    if let Some(trouble) = panpak_core::owners::trouble(store, &man.app.id)? {
        // Data of its own, or data that the person gives to it by name: only a warning is at stake.
        let given = matches!(&place, Place::None(others) if use_data && others.len() == 1);
        let scratch = matches!(place, Place::None(_)) && !given;
        ask_in_trouble(store, man, &trouble, scratch, yes)?;
        if scratch {
            return Ok(DataChoice::New {
                pending: false,
                asked: true,
            });
        }
    }
    let (its, others) = match place {
        Place::Its(s, others) => (Some(s), others),
        Place::None(others) => (None, others),
        // All of its owner: a person may choose, else the one that every start takes.
        Place::Several(all) => {
            let ask = !yes && std::io::IsTerminal::is_terminal(&std::io::stdin());
            // The answer is kept: the others come after this one from now on (`choice_made`).
            let n = if ask {
                println!(
                    "There is more than one set of data of {}, all of the author of this package:",
                    man.app.id
                );
                for (n, h) in all.iter().enumerate() {
                    println!("  {}. {}", n + 1, space_line(h));
                }
                typed_choice(1, all.len())? - 1
            } else {
                0
            };
            println!("data in use: {}", space_line(&all[n]));
            return Ok(DataChoice::Its(all[n].space.clone(), ask));
        }
    };
    let id = &man.app.id;
    let scratch = |asked: bool| match &its {
        Some(s) => DataChoice::Its(s.clone(), asked),
        None => DataChoice::New {
            pending: !asked && !others.is_empty(),
            asked,
        },
    };
    if others.is_empty() {
        if use_data && its.is_none() {
            let there = panpak_core::owners::spaces(store, id)?;
            let lines: Vec<String> = there.iter().filter(|h| h.data).map(space_line).collect();
            ensure_code!(lines.is_empty(), ErrorCode::E2013, "the data of {id} on this computer is of another author, so --use-existing-data does not give it to this package. Nothing was installed. Without the option it starts without data.\n{}", lines.join("\n"));
        }
        return Ok(scratch(false));
    }
    let list = |out: &mut String| {
        for (n, (h, _)) in others.iter().enumerate() {
            out.push_str(&format!("  {}. {}\n", n + 1, space_line(h)));
        }
    };
    if use_data {
        if let [(h, _)] = others.as_slice() {
            return Ok(DataChoice::Given(h.space.clone()));
        }
        let mut text = format!("there is data of {id} in more than one place, so --use-existing-data does not say which. Nothing was installed. Run the install at a terminal, without --yes, to choose:\n");
        list(&mut text);
        bail_code!(ErrorCode::E2013, "{}", text.trim_end());
    }
    if yes || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return Ok(scratch(false));
    }
    let app = remove::clean(&man.app.name);
    let (h, why) = &others[0];
    if others.len() > 1 {
        let mut text = String::new();
        list(&mut text);
        println!(
            "There is data of {id} that may be of {app}:\n{text}  0. {}",
            tr(m::DATA_CHOICE_SCRATCH)
        );
        let n = typed_choice(0, others.len())?;
        return Ok(match n {
            0 => scratch(true),
            n => DataChoice::Given(others[n - 1].0.space.clone()),
        });
    }
    let size = remove::human(space_bytes(&h.space)?);
    if *why == Doubt::OtherKind {
        let text = if man.origin.is_some() {
            m::DATA_TO_CONVERTED
        } else {
            m::DATA_OTHER_KIND
        };
        println!(
            "{}",
            fill(
                &tr(text),
                &[
                    ("app", app),
                    ("size", size),
                    ("who", who.to_string()),
                    ("id", id.clone())
                ]
            )
        );
        if let Some(key) = man.trust.as_ref().and_then(|t| t.root.first()) {
            let key = panpak_core::fingerprint(&panpak_core::parse_pubkey(key)?);
            println!("{}", fill(&tr(m::DATA_CHOICE_KEY), &[("key", key)]));
        }
        // Nothing is chosen beforehand: an empty answer asks again.
        return Ok(match typed_choice(1, 2)? {
            1 => DataChoice::Given(h.space.clone()),
            _ => scratch(true),
        });
    }
    let question = fill(&tr(m::DATA_ASK), &[("id", id.clone()), ("size", size)]);
    Ok(if asked_yes(&question, true)? {
        DataChoice::Given(h.space.clone())
    } else {
        scratch(true)
    })
}

/// What Panpak wrote down about the id cannot be used (`owners::trouble`): the one question, for every reason. No by default; with nobody to ask the install stops. `scratch`: the package
/// has no data of its own that Panpak knows of.
fn ask_in_trouble(
    store: &Path,
    man: &Manifest,
    trouble: &panpak_core::owners::Trouble,
    scratch: bool,
    yes: bool,
) -> Result<()> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    let app = remove::clean(&man.app.name);
    let mut text = format!("{} {}", trouble.text(), tr(m::NOTES_ASK));
    if scratch {
        let mut more = vec![fill(&tr(m::NOTES_SCRATCH), &[("app", app.clone())])];
        let paths: Vec<String> = panpak_core::owners::spaces(store, &man.app.id)?
            .iter()
            .filter(|h| h.data)
            .map(|h| {
                panpak_core::owners::userdata(store)
                    .join(h.space.name())
                    .display()
                    .to_string()
            })
            .collect();
        if !paths.is_empty() {
            more.push(fill(
                &tr(m::NOTES_DATA_STAY),
                &[("paths", paths.join(", "))],
            ));
        }
        text = format!("{text}\n{}", more.join(" "));
    }
    ensure_code!(
        !yes && std::io::IsTerminal::is_terminal(&std::io::stdin()),
        ErrorCode::E2013,
        "{text}\n{}",
        tr(m::NOTES_NO_ANSWER)
    );
    println!("{text}");
    confirm(
        &fill(
            &tr(m::NOTES_QUESTION),
            &[("app", app), ("id", man.app.id.clone())],
        ),
        true,
        false,
        ErrorCode::E1003,
        "install",
    )
}

/// A number from `least` to `most` typed at the terminal. Three answers that are none stop the command, and nothing is changed.
fn typed_choice(least: usize, most: usize) -> Result<usize> {
    for _ in 0..3 {
        print!("> ");
        std::io::stdout().flush()?;
        let mut ans = String::new();
        if std::io::stdin().read_line(&mut ans)? == 0 {
            break;
        }
        if let Some(n) = ans
            .trim()
            .parse()
            .ok()
            .filter(|n| (least..=most).contains(n))
        {
            return Ok(n);
        }
    }
    bail_code!(ErrorCode::E1003, "no choice was made: nothing was changed")
}

fn space_bytes(space: &Space) -> Result<u64> {
    Ok(panpak_core::app_dirs(space)?
        .roots()
        .iter()
        .map(|d| tree_bytes(d))
        .sum())
}

/// One line about a space, for a person who chooses: its name, its size, whose it is.
fn space_line(h: &panpak_core::owners::Held) -> String {
    use panpak_core::owners::Found;
    let size = remove::human(space_bytes(&h.space).unwrap_or(0));
    let whose = match &h.found {
        Found::Owner(o) => format!(
            "of the {} signed by {}",
            if o.converted {
                "AppImage converted and"
            } else {
                "app"
            },
            panpak_core::parse_pubkey(&o.key)
                .map(|k| panpak_core::fingerprint(&k))
                .unwrap_or_else(|_| "an unknown key".into())
        ),
        Found::None => "nothing says whose it is".into(),
        Found::Broken => "the file that names its owner is damaged".into(),
        Found::Newer => "a newer Panpak wrote down whose it is".into(),
        Found::Unreadable(_) => "the file that says whose it is cannot be read".into(),
    };
    format!("{} ({size}): {whose}", h.space.name())
}

/// Give the data of `space` to the package of `man`, after a person said so: no copy of an app uses them, and the permissions of the app before in the portals go first. When they
/// cannot be taken away nothing is given.
fn give_data(store: &Path, space: &Space, man: &Manifest, package: &str) -> Result<()> {
    let _copies = remove::lock_no_copies_of(space, "giving its data to another app")?;
    panpak_core::permstore::clear(&space.desktop_id()).map_err(|e| {
        coded(
            ErrorCode::E2013,
            format!("Nothing was changed. The data was not given to this app, because Panpak could not take back the permissions that your desktop had given to the app before ({e:#})."),
        )
    })?;
    panpak_core::owners::give(store, space, man, package)
}

fn tree_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => tree_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// `panpak allow-unsafe-versions [--yes] <app-id>`: set aside the floor that the author of the app gave, as it is now. A higher one holds again, and so does this
/// one when a version that carries it is installed (`release::entered`). It is also the way out of a floor that a thief of the key set.
fn cmd_allow_unsafe(app_id: &str, yes: bool) -> Result<()> {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m, owners, trust,
    };
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let _store_lock = panpak_core::applock::store_shared(&store, panpak_core::applock::WAIT)?;
    let _app_lock = panpak_core::applock::lock(&store, app_id)?;
    let appdir = store.join("apps").join(app_id);
    let man = installed_manifest(&appdir);
    // The pin holds the floor also when the installed record cannot be read, and after a first install that was stopped: an install looks at it there. With no pin it
    // looks at the file beside the data.
    let pinned = known_key(&appdir, app_id)?.filter(|s| s.pin().is_some());
    let by_data = man.is_none() || pinned.is_none();
    let mut known = Vec::new();
    // What is damaged goes with the answer; what another panpak, or another moment, can read is not set aside unseen.
    if let Some(t) =
        owners::trouble(&store, app_id)?.filter(|t| by_data && *t != owners::Trouble::Damaged)
    {
        bail_code!(ErrorCode::E2013, "{} {}", t.text(), tr(m::NOTES_NOTHING));
    }
    if by_data {
        for h in owners::spaces(&store, app_id)? {
            let line = space_line(&h);
            if let owners::Found::Owner(o) = h.found {
                known.push((*o, line));
            }
        }
    }
    owners::can_waive_kept(&store, app_id)?;
    let of_app = pinned.as_ref().map(|s| {
        (
            owners::effective(s.floor, s.waived_floor),
            s.floor_version.clone(),
        )
    });
    // There the two files may differ: the higher floor is the one that is told.
    let holds: Vec<&(owners::Owner, String)> = known
        .iter()
        .filter(|(o, _)| owners::effective(o.floor, o.waived_floor) > 0)
        .collect();
    if holds.len() > 1 {
        println!(
            "More than one author left a warning for {app_id}; the answer is for all of them:"
        );
        for (_, line) in &holds {
            println!("  {line}");
        }
    }
    let of_data = known.iter().map(|(o, _)| {
        (
            owners::effective(o.floor, o.waived_floor),
            o.floor_version.clone(),
        )
    });
    let (floor, version) = of_app
        .into_iter()
        .chain(of_data)
        .max_by_key(|(f, _)| *f)
        .unwrap_or((0, None));
    if floor == 0 && !owners::any_kept_holds(&store, app_id) {
        bail!(
            "{}",
            fill(&tr(m::UNSAFE_NOTHING), &[("id", app_id.to_string())])
        );
    }
    let name = man
        .as_ref()
        .map_or_else(|| app_id.to_string(), |x| remove::clean(&x.app.name));
    let question = match version.filter(|_| floor > 0) {
        Some(v) => fill(
            &tr(m::UNSAFE_ASK),
            &[("name", name.clone()), ("version", v)],
        ),
        None => fill(&tr(m::UNSAFE_ASK_SOME), &[("name", name.clone())]),
    };
    if yes {
        // What it means is said to a script too.
        println!("{question}");
    }
    confirm(
        &question,
        true,
        yes,
        ErrorCode::E1003,
        "removal of the warning",
    )?;
    if pinned.is_some() {
        trust::modify(&appdir, |s| s.waived_floor = s.floor)?;
    }
    if let Some(x) = &man {
        panpak_core::release::set_internet_back_on(&appdir, false)?;
        panpak_core::release::sync_protected(
            &appdir,
            x.release.as_ref().map_or(0, |r| r.revision),
        )?;
        refresh_menu_entry(app_id);
        // The word of the person is in the trust record: the file beside the data follows, now or at a later command.
        let _ = owners::sync(&store, app_id);
    }
    for (o, _) in &mut known {
        o.waived_floor = o.floor;
        owners::write(&store, o)?;
    }
    owners::waive_kept(&store, app_id)?;
    println!("{}", fill(&tr(m::UNSAFE_DONE), &[("name", name)]));
    Ok(())
}

/// `panpak allow-own-programs [--undo] [--yes] <app-id>`: a converted app may start the programs that it wrote (PANPAK-FORMAT.md §3.1.8), or no longer.
fn cmd_allow_own_programs(app_id: &str, undo: bool, yes: bool) -> Result<()> {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m,
        release::{choose, OWN_PROGRAMS},
    };
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let _store_lock = panpak_core::applock::store_shared(&store, panpak_core::applock::WAIT)?;
    let _app_lock = panpak_core::applock::lock(&store, app_id)?;
    let appdir = store.join("apps").join(app_id);
    let Some(man) = installed_manifest(&appdir) else {
        bail_code!(ErrorCode::E2004, "{app_id} is not installed")
    };
    let vals = [
        ("name", remove::clean(&man.app.name)),
        ("id", app_id.to_string()),
    ];
    let say = |text| fill(&tr(text), &vals);
    if undo {
        choose(&appdir, OWN_PROGRAMS, false)?;
    }
    ensure!(
        man.origin.is_some(),
        "{}",
        say(m::OWN_PROGRAMS_NOT_CONVERTED)
    );
    let by_package = (man.permissions.as_ref()).is_some_and(|p| p.exec_written == Some(true));
    if undo || by_package {
        let text = match (undo, by_package) {
            (true, true) => m::OWN_PROGRAMS_BY_PACKAGE_UNDO,
            (true, false) => m::OWN_PROGRAMS_UNDONE,
            _ => m::OWN_PROGRAMS_BY_PACKAGE,
        };
        println!("{}", say(text));
        return Ok(());
    }
    let in_protected_mode = protected::status_of(app_id)?.is_some();
    let question = say(m::OWN_PROGRAMS_ASK);
    if yes {
        // What it means is said to a script too.
        println!("{question}");
    }
    confirm(&question, true, yes, ErrorCode::E1003, "the permission")?;
    choose(&appdir, OWN_PROGRAMS, true)?;
    println!(
        "{}",
        say(if in_protected_mode {
            m::OWN_PROGRAMS_PROTECTED
        } else {
            m::OWN_PROGRAMS_DONE
        })
    );
    Ok(())
}

/// The person installs another file over an app: the full access that the app had ends, and they are told.
fn end_full_access(appdir: &Path, man: &panpak_core::Manifest) -> Result<()> {
    use panpak_core::i18n::{fill, tr};
    if panpak_core::fullaccess::end_yes(appdir)? && panpak_core::fullaccess::asks(man) {
        let vals = [
            ("name", remove::clean(&man.app.name)),
            ("id", man.app.id.clone()),
        ];
        println!(
            "{}",
            fill(&tr(panpak_core::messages::FULL_ACCESS_REFUSED), &vals)
        );
    }
    Ok(())
}

/// The manifest of the version installed now, if there is one.
fn installed_manifest(appdir: &Path) -> Option<panpak_core::Manifest> {
    let rec = panpak_core::durable::resolve_link(&appdir.join("current")).ok()?;
    panpak_core::record::open_verified(&rec)
        .ok()
        .map(|o| o.manifest)
}

/// The space of an installed app, and the first one of the id when no app is installed.
fn app_space(id: &str) -> Result<Space> {
    panpak_core::owners::space_of_app(&store_dir()?, id)
}

/// What `panpak data` was told.
#[derive(Default)]
struct DataOptions<'a> {
    yes: bool,
    /// Delete data that nobody can say whose they are.
    unknown_owner: bool,
    /// The name of a space, from the list of `panpak data <app-id>`.
    space: Option<&'a str>,
}

/// `panpak data <app-id>`: every set of data of an id, and whose they are.
fn cmd_data_list(app_id: &str) -> Result<()> {
    panpak_core::validate_app_id(app_id)?;
    let store = store_dir()?;
    let mut n = 0;
    let all = panpak_core::owners::spaces(&store, app_id)?;
    for (at, h) in all.iter().enumerate() {
        if !h.data && matches!(h.found, panpak_core::owners::Found::None) {
            continue;
        }
        n += 1;
        println!("{}", space_line(h));
        if panpak_core::owners::installed(&store, app_id)
            && panpak_core::owners::of_installed_app(&store, &h.space)
        {
            println!("  used by the installed app");
        } else if panpak_core::owners::not_in_use(&all, at) {
            println!("  not in use: the same author has other data here, which is used");
        }
        let dirs = panpak_core::app_dirs(&h.space)?;
        println!("  data:  {}", dirs.root.display());
        println!("  cache: {}", dirs.cache.display());
    }
    if n == 0 {
        println!("there is no data of {app_id}");
    }
    Ok(())
}

/// The space that `panpak data path|clear|unlock` works on: the one that was named, else the one of the installed app, else the only one that is there.
fn data_space(store: &Path, app_id: &str, named: Option<&str>) -> Result<Space> {
    panpak_core::validate_app_id(app_id)?;
    if let Some(n) = named {
        return Space::parse(n).filter(|s| s.id() == app_id).ok_or_else(|| {
            coded(
                ErrorCode::E5002,
                format!("{n:?} does not name data of {app_id}: the names are in the list of `panpak data {app_id}`"),
            )
        });
    }
    if panpak_core::owners::names_a_space(store, app_id) {
        return panpak_core::owners::space_of_app(store, app_id);
    }
    let mut there: Vec<_> = panpak_core::owners::spaces(store, app_id)?
        .into_iter()
        .filter(|h| h.data || !matches!(h.found, panpak_core::owners::Found::None))
        .collect();
    match there.len() {
        0 => Space::first(app_id),
        1 => Ok(there.remove(0).space),
        _ => {
            let lines: Vec<String> = there.iter().map(space_line).collect();
            bail_code!(
                ErrorCode::E5002,
                "there is data of {app_id} in more than one place: say which with --space <name>\n{}",
                lines.join("\n")
            )
        }
    }
}

/// `panpak data path|clear <app-id>`: the private folders of an app.
fn cmd_data(action: &str, app_id: &str, opt: &DataOptions) -> Result<()> {
    let store = store_dir()?;
    let space = data_space(&store, app_id, opt.space)?;
    let dirs = panpak_core::app_dirs(&space)?;
    if action == "path" {
        println!("data:  {}", dirs.root.display());
        println!("cache: {}", dirs.cache.display());
        return Ok(());
    }
    // What the question is about: whose the data are, and whether the app that is there uses them.
    let look = |store: &Path, space: &Space| {
        (
            format!("{:?}", panpak_core::owners::read(store, space.name())),
            panpak_core::owners::of_installed_app(store, space),
        )
    };
    let seen = look(&store, &space);
    let unsure = panpak_core::owners::not_certain(&store, &space);
    if let (Some(why), false) = (&unsure, opt.unknown_owner) {
        bail_code!(ErrorCode::E2013, "the data of {app_id} was not deleted: {why}. To look at it: panpak data {app_id}. To delete it all the same: panpak data clear --unknown-owner{} {app_id}", opt.space.map(|s| format!(" --space {s}")).unwrap_or_default());
    }
    println!("This deletes the settings and data of {app_id}:");
    for root in dirs.roots() {
        println!("  {} ({})", root.display(), remove::human(tree_bytes(root)));
    }
    // Here they go too: it is the way for who wants everything away.
    match remove::documents_in(&dirs.root).map(|d| d.0) {
        Some(0) => {}
        Some(1) => println!(
            "{}",
            panpak_core::i18n::tr(panpak_core::messages::DOCUMENTS_GO_ONE)
        ),
        Some(n) => println!(
            "{}",
            panpak_core::i18n::fill(
                &panpak_core::i18n::tr(panpak_core::messages::DOCUMENTS_GO),
                &[("n", n.to_string())]
            )
        ),
        None => println!(
            "{}",
            panpak_core::i18n::tr(panpak_core::messages::DOCUMENTS_GO_MANY)
        ),
    }
    if let Some(why) = &unsure {
        println!("It is not certain whose it is: {why}.");
    }
    // `--yes` answers for data whose owner is known, never for these.
    confirm(
        "Delete them?",
        false,
        opt.yes && unsure.is_none(),
        ErrorCode::E1003,
        "deletion",
    )?;
    // The locks of a removal: no start makes the folders again while they go, and no copy of the app is using them.
    let _app_lock = panpak_core::applock::lock(&store, app_id)?;
    let _copies = remove::lock_no_copies_of(&space, "the deletion of its data")?;
    // The question took time: the data may be of another app now.
    ensure_code!(
        seen == look(&store, &space),
        ErrorCode::E2013,
        "the owner of the data of {app_id} changed while you were asked: nothing was deleted. Run the command again"
    );
    let removed = dirs.clear()?;
    println!("deleted {} folder(s)", removed.len());
    panpak_core::owners::after_data_deleted(&store, &space)?;
    use panpak_core::owners::Found;
    let kept = matches!(
        panpak_core::owners::read(&store, space.name()),
        Found::Newer | Found::Unreadable(_)
    );
    // The file of the installed app stops nothing: the app says whose the data is.
    if kept && !panpak_core::owners::of_installed_app(&store, &space) {
        println!("the file that names the owner stays, because Panpak cannot use it: a package file of {app_id} does not start by itself, and an install asks first");
    }
    Ok(())
}

/// `panpak data-choice <package>` (started by the stub before the package file starts by itself, never by a person): the question about data that nothing says whose it is. The
/// status: 0 when they were given to the package, 3 for "Start from scratch", 4 with no answer.
fn cmd_data_choice(pkg: &Path) -> Result<i32> {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    let store = store_dir()?;
    let mut f = File::open(pkg).with_context(|| format!("open {}", pkg.display()))?;
    let ft = panpak_core::read_footer(&mut f)?;
    let (man, _) = panpak_core::verify(&mut f, &ft)?;
    let package = panpak_core::hex(&panpak_core::record::signed_hash_of(pkg)?);
    let ask = panpak_core::owners::to_ask_at_a_start(&store, &man, &package)?;
    // With more than one there is nothing that two buttons can ask: `panpak data` lists them, and `install` asks.
    let [one] = ask.as_slice() else {
        return Ok(4);
    };
    let key = man
        .trust
        .as_ref()
        .and_then(|t| t.root.first())
        .context("no key")?;
    let app = remove::clean(&man.app.name);
    let text = format!(
        "{}\n\n{}",
        fill(
            &tr(m::DATA_CHOICE),
            &[
                ("app", app.clone()),
                ("id", man.app.id.clone()),
                ("size", remove::human(space_bytes(&one.space)?))
            ]
        ),
        fill(
            &tr(m::DATA_CHOICE_KEY),
            &[(
                "key",
                panpak_core::fingerprint(&panpak_core::parse_pubkey(key)?)
            )]
        )
    );
    let terminal = std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stderr());
    let choice = if terminal {
        eprintln!(
            "{text}\n  1. {}\n  2. {}",
            tr(m::DATA_CHOICE_USE),
            tr(m::DATA_CHOICE_SCRATCH)
        );
        let mut ans = String::new();
        eprint!("[2] ");
        std::io::stdin().read_line(&mut ans)?;
        if ans.trim() == "1" {
            crate::dialog::Choice::Second
        } else {
            crate::dialog::Choice::First
        }
    } else {
        // The first button is the default. Never a notification: it would hold the start until it is answered, or for minutes.
        crate::dialog::ask_choice_in_a_window(
            &man.app.id,
            &app,
            &text,
            &tr(m::DATA_CHOICE_SCRATCH),
            &tr(m::DATA_CHOICE_USE),
        )
    };
    match choice {
        crate::dialog::Choice::First => return Ok(3),
        crate::dialog::Choice::Nothing | crate::dialog::Choice::NotShown => return Ok(4),
        crate::dialog::Choice::Second => {}
    }
    let _app_lock = panpak_core::applock::lock(&store, &man.app.id)?;
    // The question took time: the same data, still of nobody.
    let still = panpak_core::owners::to_ask_at_a_start(&store, &man, &package)?;
    ensure!(
        still.iter().any(|h| h.space == one.space),
        "the data is of somebody now: nothing was changed"
    );
    give_data(&store, &one.space, &man, &package)?;
    Ok(0)
}

/// What the command was told about the domain check: `--offline` (do not ask) and `--despite-domain-mismatch` (go on when the domain contradicts the key).
static DOMAIN_OFFLINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DOMAIN_DESPITE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What asking the domain of the author came to.
enum DomainResult {
    Confirmed { domain: String },
    NotConfirmed { why: String },
    Contradicted { text: String },
}

/// The three outcomes of PANPAK-FORMAT.md §3.2.1 for `key` of the app in `man`. Asks only when the package names a domain, the settings and the command allow it,
/// and the key is of the form of a key. Says (once, in the store) what the request tells the server.
fn confirm_domain(store: &Path, man: &Manifest, key: &str) -> DomainResult {
    use panpak_core::i18n::{fill, tr};
    use panpak_core::messages as m;
    use std::sync::atomic::Ordering;
    let not = |why: String| DomainResult::NotConfirmed { why };
    let Some(domain) = man
        .trust
        .as_ref()
        .and_then(|t| t.domain.as_deref())
        .map(panpak_core::domain::ascii_form)
    else {
        return not(tr(m::DOMAIN_WHY_NO_DOMAIN).into_owned());
    };
    if DOMAIN_OFFLINE.load(Ordering::Relaxed) {
        return not(tr(m::DOMAIN_WHY_OFFLINE).into_owned());
    }
    if !panpak_core::config::load().confirm_domain {
        return not(tr(m::DOMAIN_WHY_OFF).into_owned());
    }
    let vals = |detail: &str| {
        vec![
            ("domain", domain.clone()),
            ("app", man.app.id.clone()),
            ("detail", detail.to_string()),
        ]
    };
    let Ok(key) = panpak_core::domain::canonical_key(key) else {
        return not(fill(
            &tr(m::DOMAIN_WHY_MALFORMED),
            &vals("the key of the package"),
        ));
    };
    let noted = store.join("domain-check-noted");
    if !noted.exists() {
        println!("{}", fill(&tr(m::DOMAIN_PRIVACY), &vals("")));
        let _ = fs::create_dir_all(store);
        let _ = fs::write(&noted, b"");
    }
    let tls = match settings_tls() {
        Ok(t) => t,
        Err(e) => {
            return not(fill(
                &tr(m::DOMAIN_WHY_UNREACHABLE),
                &vals(&format!("{e:#}")),
            ))
        }
    };
    let text = match domaincheck::fetch(&domain, tls) {
        Ok(t) => t,
        Err(domaincheck::Failure::Unreachable(d)) => {
            return not(fill(&tr(m::DOMAIN_WHY_UNREACHABLE), &vals(&d)))
        }
        Err(domaincheck::Failure::Redirected) => {
            return not(fill(&tr(m::DOMAIN_WHY_REDIRECT), &vals("")))
        }
        Err(domaincheck::Failure::TooBig) => {
            return not(fill(&tr(m::DOMAIN_WHY_TOO_BIG), &vals("")))
        }
    };
    let file = match panpak_core::domain::parse(&text, &domain) {
        Ok(f) => f,
        Err(e) => return not(fill(&tr(m::DOMAIN_WHY_MALFORMED), &vals(&format!("{e:#}")))),
    };
    use panpak_core::domain::Verdict;
    match file.judge(&man.app.id, &key) {
        Verdict::Confirmed => DomainResult::Confirmed { domain },
        Verdict::NotListed => not(fill(&tr(m::DOMAIN_WHY_NOT_LISTED), &vals(""))),
        Verdict::OtherKeys => DomainResult::Contradicted {
            text: fill(&tr(m::DOMAIN_CONTRADICTED_OTHER), &vals("")),
        },
        Verdict::Replaced => DomainResult::Contradicted {
            text: fill(&tr(m::DOMAIN_CONTRADICTED_REPLACED), &vals("")),
        },
    }
}

/// A new key (a succession) is asked of the domain of the author, before anything of the new version is noted: a domain that says otherwise stops the command, and `refused` says what did not
/// happen.
fn ask_domain_of_a_new_key(
    store: &Path,
    man: &Manifest,
    new_key: &str,
    refused: &'static str,
) -> Result<()> {
    use panpak_core::i18n::{fill, tr};
    match confirm_domain(store, man, new_key) {
        DomainResult::Confirmed { domain } => println!(
            "{}",
            fill(
                &tr(panpak_core::messages::DOMAIN_CONFIRMED_SUCCESSION),
                &[("domain", domain), ("app", man.app.id.clone())]
            )
        ),
        // The chain is valid, so the update is; what the domain did not do is said in the words for a succession (not the ones for a first install), with the reason.
        DomainResult::NotConfirmed { why } => println!(
            "{} ({why})",
            tr(panpak_core::messages::DOMAIN_SUCCESSION_NOT_CONFIRMED)
        ),
        DomainResult::Contradicted { text } => refuse_contradiction(&text, refused)?,
    }
    Ok(())
}

/// A contradiction stops the command (`PANPAK-E1006`) unless the person said `--despite-domain-mismatch`; `refused` says what did not happen.
fn refuse_contradiction(text: &str, refused: &'static str) -> Result<()> {
    use panpak_core::i18n::tr;
    if DOMAIN_DESPITE.load(std::sync::atomic::Ordering::Relaxed) {
        println!("{text}");
        println!("{}", tr(panpak_core::messages::DOMAIN_CONTRA_FORCED));
        return Ok(());
    }
    // A warning, already in the words of the person.
    let said = format!("{text}\n{}", tr(refused));
    Err(panpak_core::told(ErrorCode::E1006, said))
}

/// What the person says about the key of a first install: the key they were told (`--expect-key`), or that they trust the one of this file (`--trust-first-key`).
#[derive(Default, Clone, Copy)]
pub struct FirstKey<'a> {
    pub expect: Option<&'a str>,
    pub trust_first: bool,
    /// Show the key and its fingerprint even when the domain of the author confirms it.
    pub show_key: bool,
    /// Give the data that are there to the app, also when nothing says that they are of it (`--use-existing-data`).
    pub use_data: bool,
}

/// The host that updates come from, as the author wrote it in `[update].url`.
pub(crate) fn update_host(url: &str) -> Option<String> {
    url.parse::<http::Uri>().ok()?.host().map(str::to_string)
}

/// The line that says where the updates of an app come from (English and Italian): the host of `[update].url` and who named it, or that there are none.
fn updates_line(url: Option<&str>) -> String {
    use panpak_core::i18n::{fill, tr};
    match url.and_then(update_host) {
        Some(host) => fill(&tr(panpak_core::messages::UPDATES_FROM), &[("host", host)]),
        None => tr(panpak_core::messages::UPDATES_NONE).into_owned(),
    }
}

/// The tree of a package read from an address: its record is written (`dest`, not named by any link yet), the chunks of the files that the store does
/// not have are downloaded into `staging/`, and `prepare` makes the tree from them and from the blobs of the store, as for an update. Then the icons and,
/// for a newer version of an installed app, the history are read from the tree. Anything that fails takes out the record (unless it was there before:
/// the same version installed again) and what was downloaded; the tree that no record names goes with the next collection.
#[allow(clippy::too_many_arguments)]
fn install_from_remote(
    store: &Path,
    stub: &Path,
    remote: &Remote,
    man: &panpak_core::Manifest,
    raw_index: &[u8],
    index_comp: &[u8],
    dest: &Path,
    history: Option<(panpak_core::release::Installed, panpak_core::Release)>,
) -> Result<()> {
    let (chunks, all_entries) = panpak_core::parse_index(raw_index)?;
    let root_hex = panpak_core::hex(&remote.ft.root);
    let langs = install_langs(store, &remote.ft.root);
    let entries = kept_entries(&all_entries, &langs);
    let langs_arg = langs.to_arg();
    let staging = store.join("staging").join(&man.app.id).join(&root_hex);
    // The tree is made from a record of this publication under a work name in `packages/` (`<record>.tmp<pid>`, which `gc` takes out if the process
    // dies). The record itself is written only when the tree, the icons and the history are checked: the same record may be there already, named by `current` (the same
    // version installed again).
    let record =
        panpak_core::record::record_bytes(index_comp, &remote.man_b, &remote.sig_b, remote.ft.root);
    let mut work_name = dest.as_os_str().to_os_string();
    work_name.push(format!(".tmp{}", std::process::id()));
    let work_record = PathBuf::from(work_name);
    let none = std::collections::HashSet::new();
    let (needed, from_store, _) = chunks_to_fetch(
        &store.join("blobs"),
        &chunks,
        &entries,
        &none,
        &std::collections::HashSet::new(),
    );
    let work = || -> Result<()> {
        remote.fetch(&staging, &needed)?;
        panpak_core::durable::write_file(&work_record, &record, 0o644)?;
        let prepare = || {
            run_prepare(
                stub,
                &[
                    work_record.as_os_str(),
                    "--chunks".as_ref(),
                    staging.as_os_str(),
                    "--languages".as_ref(),
                    langs_arg.as_ref(),
                ],
            )
        };
        let mut prepared = prepare();
        // A blob of the store that is damaged: the stub takes it out of `blobs/` and finds the chunks of the file missing. They are downloaded, and it is
        // tried again: never worse than downloading them in the first place.
        if prepared.is_err() && from_store > 0 {
            remote.fetch(
                &staging,
                &chunks_left_out(&chunks, &entries, &needed, &none),
            )?;
            prepared = prepare();
        }
        prepared?;
        let tree = store.join("trees").join(&root_hex);
        icons::read_from_tree(&tree, man)?;
        if let Some((installed, rel)) = &history {
            let h = panpak_core::release::read_tree_history(&tree, rel)?;
            panpak_core::release::check_continuity(installed, rel.revision, h.as_deref())?;
        }
        // One rename: the record was made durable when it was written; then its folder.
        fs::rename(&work_record, dest).with_context(|| format!("rename to {}", dest.display()))?;
        panpak_core::durable::fsync_dir(dest.parent().context("a record has a folder")?)?;
        Ok(())
    };
    let done = work();
    let _ = fs::remove_file(&work_record);
    // Only the folder of this download: an update of the same app may be downloading into another one (it lets go of the lock of the app meanwhile).
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir(store.join("staging").join(&man.app.id));
    done?;
    println!(
        "downloaded {} of {} ({from_store} files were already on this computer)",
        remote.downloaded.load(std::sync::atomic::Ordering::Relaxed),
        remote.total
    );
    Ok(())
}

/// The groups of translations that an install writes: those of the person, and those of a tree of the same root that is there already (the same
/// version installed again keeps what it had).
fn install_langs(store: &Path, root: &[u8; 32]) -> panpak_core::langs::Langs {
    let user = panpak_core::langs::current_user_langs();
    let tree = store.join("trees").join(panpak_core::hex(root));
    if tree.join(".complete").exists() {
        tree_langs(&tree).union(&user)
    } else {
        user
    }
}

/// Where `install` takes a package from: a file, or an address that serves it by ranges.
#[derive(Clone, Copy)]
enum Origin<'a> {
    File(&'a Path),
    Url {
        url: &'a str,
        allow_insecure: bool,
        timeout_secs: u64,
    },
}

fn cmd_install(
    origin: Origin<'_>,
    yes: bool,
    accept_new: bool,
    runtime_opt: Option<&Path>,
    allow: panpak_core::release::Allow,
    first: FirstKey<'_>,
) -> Result<PathBuf> {
    let mut first_install = false;
    let done = install(
        origin,
        yes,
        accept_new,
        runtime_opt,
        allow,
        first,
        &mut first_install,
    );
    if done.is_err() && first_install {
        // Its files, which no version names. The locks of the install are let go.
        gc::after(&store_dir()?, &[]);
    }
    done
}

/// `first_install`: set when there was nothing of this app before.
fn install(
    origin: Origin<'_>,
    yes: bool,
    accept_new: bool,
    runtime_opt: Option<&Path>,
    allow: panpak_core::release::Allow,
    first: FirstKey<'_>,
    first_install: &mut bool,
) -> Result<PathBuf> {
    use panpak_core::i18n::{fill, tr};
    let t0 = std::time::Instant::now();
    let mark = |what: &str| {
        if panpak_core::debug_enabled() {
            eprintln!(
                "panpak: debug: install +{:6.1} ms  {what}",
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
    };
    // A removal that was interrupted is finished first: it must not delete what this install writes.
    remove::recover();
    let store = store_dir()?;
    // From a file, the whole package is read; from an address, the footer, the manifest, the signature and the index now, and later only the chunks of
    // the files that the store does not have. The checks of the signature and of the index are the same function (`verify_parts`).
    let pkg_path = match origin {
        Origin::File(p) => Some(p),
        Origin::Url { .. } => None,
    };
    let (mut file, remote) = match origin {
        Origin::File(pkg) => (
            Some(File::open(pkg).with_context(|| format!("open {}", pkg.display()))?),
            None,
        ),
        Origin::Url {
            url,
            allow_insecure,
            timeout_secs,
        } => (None, Some(Remote::open(url, allow_insecure, timeout_secs)?)),
    };
    let (ft, man, raw_index, index_comp) = match (&mut file, &remote) {
        (Some(f), _) => {
            let ft = panpak_core::read_footer(f)?;
            let (man, raw_index) = panpak_core::verify(f, &ft)?;
            (ft, man, raw_index, Vec::new())
        }
        (None, Some(r)) => {
            let comp = r.range(r.ft.index_off, r.ft.index_off + r.ft.index_len)?;
            let (man, raw_index) = panpak_core::verify_parts(
                &r.ft,
                &[r.man_b.as_slice(), r.sig_b.as_slice()].concat(),
                &comp,
            )?;
            (r.ft.clone(), man, raw_index, comp)
        }
        (None, None) => unreachable!("an origin is a file or an address"),
    };
    mark("package verified");
    panpak_core::failpoint!("install.verified");
    // Room for the files that are new, before anything is asked or made (the runtime looks once more when it makes them).
    let (idx_chunks, idx_entries) = panpak_core::parse_index(&raw_index)?;
    if !store
        .join("trees")
        .join(panpak_core::hex(&ft.root))
        .join(".complete")
        .exists()
    {
        let kept = kept_entries(&idx_entries, &install_langs(&store, &ft.root));
        let need = panpak_core::writable::new_bytes(&store, &idx_chunks, kept.iter());
        panpak_core::writable::room(&store, need, panpak_core::messages::WRITE_NOT_INSTALLED)?;
    }
    if runtime_opt.is_none() {
        ensure_own_runtime()?;
    }
    if let Some(rt) = runtime_opt {
        // --runtime points at a local build: like --allow-unsigned (warning included).
        eprintln!("panpak: --runtime accepts an unverified local build (use only in development)");
        cmd_install_runtime(rt, None, true, false)?;
    }
    mark("runtime ready");
    // One command at a time changes what is installed of this app (PANPAK-FORMAT.md 6.4).
    let store_lock = panpak_core::applock::store_shared(&store, panpak_core::applock::WAIT)?;
    let app_lock = panpak_core::applock::lock(&store, &man.app.id)?;
    // One that something held up, so that it was not finished above.
    panpak_core::removal::data_are_used(&store, &man.app.id);
    unfinished::refuse_link(&store.join("apps").join(&man.app.id))?;
    // What is installed must be known before a package takes its place. Made with a newer panpak, or not readable now: nothing is replaced. Damaged or missing: the package
    // repairs the app (below).
    let link = store.join("apps").join(&man.app.id).join("current");
    let installed_record = match panpak_core::durable::resolve_link(&link) {
        Ok(rec) => match panpak_core::record::look(&rec) {
            Look::Readable(o) => Some((rec, *o)),
            Look::Missing | Look::Damaged(_) => None,
            other => return Err(panpak_core::record::cannot_read(other, &man.app.id, false)),
        },
        // No link, or one that no panpak of today writes (an absolute one, a file in its place): the install writes it.
        Err(e) => match e.kind() {
            std::io::ErrorKind::NotFound
            | std::io::ErrorKind::InvalidInput
            | std::io::ErrorKind::InvalidData => None,
            _ => {
                return Err(panpak_core::record::cannot_read(
                    Look::NotRead(e.into()),
                    &man.app.id,
                    false,
                ))
            }
        },
    };
    warn_unknown_fields(&match (&mut file, &remote) {
        (Some(f), _) => panpak_core::unknown_manifest_keys(f, &ft),
        (None, r) => r
            .as_ref()
            .map(|r| panpak_core::unknown_manifest_keys_in(&r.man_b))
            .unwrap_or_default(),
    });
    let x11 = {
        let entries = panpak_core::parse_index(&raw_index).map(|(_, e)| e).ok();
        match file.as_mut() {
            Some(f) => x11_sign(
                &man,
                entries.as_deref(),
                &mut read_from_package(f, &raw_index),
            ),
            None => x11_sign(
                &man,
                entries.as_deref(),
                &mut read_from_store_tree(store.join("trees").join(panpak_core::hex(&ft.root))),
            ),
        }
    };
    // Never install/run a stub different from the signed one.
    panpak_core::check_glibc_family(&man, &idx_entries)?;
    let stub_len = idx_chunks
        .iter()
        .map(|c| c.off)
        .min()
        .unwrap_or(ft.index_off);
    // From an address the program at the start of the package is not downloaded: it is never used (the app runs with the runtime of the store).
    if let Some(f) = file.as_mut() {
        panpak_core::verify_stub_range(f, stub_len, &man)?;
    }
    // Check the launcher and desktop entry destinations before touching the store.
    let launcher = dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(&man.app.id);
    let desktop = desktop_path(&man.app.id)?;
    check_replaceable(&launcher, "launcher", &|s| launcher_is_ours(s, &man.app.id))?;
    check_replaceable(&desktop, "desktop entry", &|s| {
        desktop_is_ours(s, &man.app.id, &launcher)
    })?;
    // The icons are read and checked now, before the store is touched.
    // From an address they are read from the tree, once it is made (below), before anything names it.
    if let Some(f) = file.as_mut() {
        icons::read_from_package(f, &raw_index, &man)?;
    }
    let new_trust = panpak_core::trust::require(&man)?;
    let key = new_trust.root.first().context("[trust] has no root")?;
    let fp = panpak_core::fingerprint(&panpak_core::parse_pubkey(key)?);
    // The key that the person was told is checked before anything else is done with the package, for a new app and for an installed one: a package of another key is
    // not installed, no key is pinned and the app is not made ready, whatever else was said (`--yes` included).
    if let Some(expect) = first.expect {
        ensure_code!(
            expect.trim() == key.trim(),
            ErrorCode::E1004,
            "the key of this package is {key}, not the expected {}: nothing was installed and no key was pinned",
            expect.trim()
        );
    }

    let (best_abi, _) = best_runtime(&store)?;
    let need = man
        .runtime
        .as_ref()
        .and_then(|r| r.min_runtime)
        .unwrap_or(1);
    ensure!(
        need <= best_abi,
        "package requires runtime >= {need}, installed {best_abi}: update with `panpak install-runtime`"
    );

    // What the package needs of the system (`[host]`): refused here, with what is needed, what is there and what to do, unless `--force-host`.
    let appdir = store.join("apps").join(&man.app.id);
    say_finished_key_change(&man.app.id, &appdir)?;
    let pinned_before = panpak_core::trust::read_pinned(&appdir)?;
    let host_forced = check_host(
        &man,
        allow.force_host || pinned_before.as_ref().is_some_and(|t| t.forced_host),
    )?;
    let pinned_space = pinned_before.as_ref().and_then(|t| t.space.clone());
    // The signed hash names a converted app: one key signs everything that a person converts.
    let package = match (pkg_path, &remote) {
        (Some(p), _) => panpak_core::record::signed_hash_of(p)?,
        (None, Some(r)) => {
            panpak_core::release::signed_hash(r.ft.version, r.ft.flags, &r.ft.root, &r.man_b)
        }
        (None, None) => unreachable!("an origin is a file or an address"),
    };
    let package = panpak_core::hex(&package);
    // Until the version is in its place, a refusal takes away what this install made.
    let mut unfinished = unfinished::Install::begin(&store, &appdir)?;
    *first_install = unfinished.is_some();
    let revision_before = installed_record
        .as_ref()
        .map(|(_, o)| o.manifest.release.as_ref().map_or(0, |r| r.revision));
    // Whether the app was in protected mode before this command saw the floor of the package: the end of the mode is told only then.
    let mut was_protected = false;
    // The user folders the manifest asks for, found now in the real user-dirs.dirs.
    let (xdg_found, xdg_problems) = resolve_xdg_dirs(&man);
    let mut new_pin = false;
    // The domain that confirmed the key at this first install: the question of full access names it.
    let mut by_domain: Option<String> = None;
    // The data that the package opens, when this install decides it.
    let mut data: Option<DataChoice> = None;
    // The person accepted permissions that the installed version does not have.
    let mut accepted = false;
    let below_warning = || {
        coded(
            ErrorCode::E4003,
            fill(
                &tr(panpak_core::messages::UNSAFE_REFUSED),
                &[
                    ("name", remove::clean(&man.app.name)),
                    ("id", man.app.id.clone()),
                ],
            ),
        )
    };
    // Only a revision below the floor is that: a key record that could not be read is said as such.
    let below = |e: anyhow::Error, warning: &dyn Fn() -> anyhow::Error| {
        if panpak_core::code_of(&e, ErrorCode::E2000) == ErrorCode::E4003 {
            warning()
        } else {
            e
        }
    };
    let mut switch_note: Option<String> = None;
    let mut history_after: Option<(panpak_core::release::Installed, panpak_core::Release)> = None;
    if let Some(have) = pinned_before {
        // A later key of the same author, over an installed version that can be read: an update like any other, which `apply_staged` checks again and which tells the person.
        let (steps, recovered) = have
            .pin()
            .filter(|_| revision_before.is_some())
            .and_then(|p| panpak_core::trust::follow_steps(&man.app.id, &p, new_trust).ok())
            .unwrap_or((0, false));
        let follows = steps > 0;
        ensure_code!(follows || have.roots.iter().any(|r| r.trim() == key.trim()), ErrorCode::E1004, "key DIFFERS from the pinned key: possible attack or changed author; to change the key the author makes a succession (an update), or you remove the app, {}", panpak_core::trust::REMOVE_AND_TRUST_AGAIN);
        ensure_code!(follows || have.recovery.as_deref() == Some(new_trust.recovery.as_str()), ErrorCode::E1004, "the recovery commitment of this package differs from the one this app pinned: only a succession signed by the recovery key changes it");
        if follows {
            ask_domain_of_a_new_key(
                &store,
                &man,
                key,
                panpak_core::messages::DOMAIN_CONTRA_REFUSED_INSTALL,
            )?;
        }
        print_isolation(&man, x11);
        print_xdg_dirs(&xdg_found, &xdg_problems);
        // Installing over an installed app is an update: it is told by the revision (an older package, a fork, a package below the floor or of
        // another channel is refused), and new permissions need a yes.
        if let Some((current, opened)) = &installed_record {
            let old = &opened.manifest;
            let rel = man
                .release
                .as_ref()
                .context("the package has no [release]")?;
            was_protected = panpak_core::release::is_marked_protected(&appdir);
            panpak_core::release::note_release(
                &appdir,
                rel.floor,
                rel.revision,
                panpak_core::version_said(&man),
            )?;
            if panpak_core::release::sync_protected(
                &appdir,
                old.release.as_ref().map_or(0, |r| r.revision),
            )? {
                refresh_menu_entry(&man.app.id);
            }
            let mut installed =
                installed_release(&store, &appdir, current, old, &opened.footer.root, true)?;
            if recovered {
                installed.floor = rel.floor; // see `cmd_apply`
            }
            let manifest_bytes = match (&mut file, &remote) {
                (Some(f), _) => panpak_core::read_at(f, ft.man_off, ft.man_len)?,
                (None, r) => r.as_ref().map(|r| r.man_b.clone()).unwrap_or_default(),
            };
            let signed =
                panpak_core::release::signed_hash(ft.version, ft.flags, &ft.root, &manifest_bytes);
            let standing = panpak_core::release::check_entering(&installed, rel, &signed, allow)?;
            if standing == panpak_core::release::Standing::Newer {
                match file.as_mut() {
                    Some(f) => {
                        let h = panpak_core::release::read_package_history(f, &raw_index, rel)?;
                        panpak_core::release::check_continuity(
                            &installed,
                            rel.revision,
                            h.as_deref(),
                        )?;
                    }
                    // From an address the history is read from the tree, once it is made, as `update` does.
                    None => history_after = Some((installed, rel.clone())),
                }
            }
            if let panpak_core::release::Standing::Switch {
                same_revision: true,
            } = standing
            {
                switch_note = Some(format!(
                    "{} to {} at revision {}",
                    old.release.as_ref().map_or("?", |r| r.channel.as_str()),
                    rel.channel,
                    rel.revision
                ));
            }
            accept_new_permissions(old, &man, false, yes, accept_new, "package")?;
            accepted = !panpak_core::permissions::added(old, &man).is_empty();
        } else if link.symlink_metadata().is_err() {
            // An install that stopped after it pinned the key: a first install, but the floor that was seen holds.
            let rel = man
                .release
                .as_ref()
                .context("the package has no [release]")?;
            panpak_core::release::check_floor(&appdir, rel)
                .map_err(|e| below(e, &below_warning))?;
            panpak_core::release::note_release(
                &appdir,
                rel.floor,
                rel.revision,
                panpak_core::version_said(&man),
            )?;
            // It names its data already, unless it is of an earlier panpak: then another package may have written some since it was stopped.
            if pinned_space.is_none() {
                data = Some(choose_data(
                    &store,
                    &man,
                    &package,
                    &tr(panpak_core::messages::DATA_WHO_UNKNOWN),
                    first.use_data,
                    yes,
                )?);
            }
        } else {
            // A repair: the record of the installed version is damaged or missing, so nobody knows what it could do. The floor holds as always, every permission is asked, and a
            // package older than the latest one seen for the app is a downgrade, as over a version that can be read.
            let rel = man
                .release
                .as_ref()
                .context("the package has no [release]")?;
            panpak_core::release::check_floor(&appdir, rel)
                .map_err(|e| below(e, &below_warning))?;
            // The same version with the same files, by the name of the damaged record, is never a downgrade.
            let same = panpak_core::record::record_name(
                &man.app.id,
                &man.app.version,
                &panpak_core::hex(&ft.root),
            );
            let same = panpak_core::durable::resolve_link(&link)
                .is_ok_and(|r| r.file_name().is_some_and(|n| *n == *same));
            if !same {
                panpak_core::release::check_seen(&appdir, rel, allow)?;
            }
            panpak_core::release::note_release(
                &appdir,
                rel.floor,
                rel.revision,
                panpak_core::version_said(&man),
            )?;
            let mut nothing = man.clone();
            nothing.permissions = None;
            accept_new_permissions(&nothing, &man, false, yes, accept_new, "repair")?;
        }
    } else {
        // What the author said of the versions of this app holds after a removal too, and nobody is asked anything for a version that does not enter.
        let rel = man
            .release
            .as_ref()
            .context("the package has no [release]")?;
        if rel.revision < panpak_core::owners::floor_without_app(&store, &man)? {
            return Err(below_warning());
        }
        println!(
            "app: {} {} ({})",
            man.app.id,
            man.app.name,
            panpak_core::version_label(&man)
        );
        // Who stands behind the key is asked of the domain before anything else is shown or done: the answer leads the prompt.
        let domain = confirm_domain(&store, &man, key);
        // The domain is the main text: on a line of its own, in the form that a browser shows for a name it does not trust to be read as written.
        if let Some(d) = man.trust.as_ref().and_then(|t| t.domain.as_deref()) {
            println!();
            println!("{}", tr(panpak_core::messages::DOMAIN_PUBLISHER));
            println!();
            println!("    {}", panpak_core::domain::ascii_form(d));
            println!();
        }
        let vals = |d: &str| vec![("domain", d.to_string()), ("app", man.app.id.clone())];
        let mut confirmed = false;
        match &domain {
            DomainResult::Confirmed { domain } => {
                confirmed = true;
                by_domain = Some(domain.clone());
                println!(
                    "{}",
                    fill(&tr(panpak_core::messages::DOMAIN_CONFIRMED), &vals(domain))
                );
            }
            DomainResult::NotConfirmed { why } => println!(
                "{} {}",
                fill(
                    &tr(panpak_core::messages::DOMAIN_NOT_CONFIRMED),
                    &[("why", why.clone())]
                ),
                tr(panpak_core::messages::DOMAIN_INSTALL_ONLY_IF)
            ),
            DomainResult::Contradicted { text } => {
                println!("{text}");
                refuse_contradiction(text, panpak_core::messages::DOMAIN_CONTRA_REFUSED_INSTALL)?;
            }
        }
        println!();
        let under_t = under_t_without_view(&ft.root, &raw_index);
        print_permissions(&man, under_t, x11);
        print_xdg_dirs(&xdg_found, &xdg_problems);
        // The key is for the details when the domain confirms it; without that confirmation it is the only thing that says who this is.
        if confirmed && !first.show_key {
            if let DomainResult::Confirmed { domain } = &domain {
                println!(
                    "{}",
                    fill(&tr(panpak_core::messages::DOMAIN_KEY_HIDDEN), &vals(domain))
                );
            }
        } else {
            println!("key: {key}");
            println!("key fingerprint (TOFU, first 16 hex): {fp}");
        }
        println!(
            "{}",
            updates_line(man.update.as_ref().and_then(|u| u.url.as_deref()))
        );
        if let Some(o) = man.origin.as_ref() {
            println!(
                "WARNING: THIRD-PARTY CONVERTED package, not verified by the upstream author:"
            );
            println!("  from: {}", converted_from(&man, o));
            println!("  sha256: {}", o.sha256);
            println!("  signed by upstream: {}", o.signed_by_upstream);
        }
        println!("pin: {}", appdir.join(panpak_core::trust::FILE).display());
        // Whom to trust is said by the person: the key they were told (checked above), or the key of this file. `--yes` is not that.
        let said = first.expect.is_some() || first.trust_first;
        if !said && confirmed {
            // The domain stands behind the key: `--yes` is enough, and without it the person is asked.
            if !yes {
                ensure_code!(
                    std::io::IsTerminal::is_terminal(&std::io::stdin()),
                    ErrorCode::E5004,
                    "non-interactive stdin: pass --yes (the domain confirms the key)"
                );
                ensure_code!(
                    asked_yes("Install this app?", false)?,
                    ErrorCode::E1003,
                    "installation cancelled"
                );
            }
        } else if !said {
            ensure_code!(
                !yes,
                ErrorCode::E1003,
                "the first install of an app has to say whom it trusts: give --expect-key {key} if this is the key the author published, or --trust-first-key if you trust the key of this file; --yes alone is not enough"
            );
            ensure_code!(
                std::io::IsTerminal::is_terminal(&std::io::stdin()),
                ErrorCode::E5004,
                "non-interactive stdin: pass --expect-key <key> (the key the author published) or --trust-first-key"
            );
            ensure_code!(
                asked_yes("Install and trust this key?", false)?,
                ErrorCode::E1003,
                "installation cancelled: key not trusted"
            );
        }
        // The last question, once the key is trusted: nobody gives data to an app that is not installed in the end.
        let who = match &domain {
            DomainResult::Confirmed { domain } => fill(
                &tr(panpak_core::messages::DATA_WHO_DOMAIN),
                &[("domain", domain.clone())],
            ),
            _ => tr(panpak_core::messages::DATA_WHO_UNKNOWN).into_owned(),
        };
        data = Some(choose_data(
            &store,
            &man,
            &package,
            &who,
            first.use_data,
            yes,
        )?);
        new_pin = true;
    }
    // The app is made ready now: the tree, the farm and the cache of the resolution (the first start has nothing left to make), with the
    // runtime that will run it. A failure here leaves no pin, no record, no link.
    mark("checks done");
    let stub = stable_stub_link(&store)?;
    let packages = store.join("packages");
    fs::create_dir_all(&packages)?;
    let record = match (&mut file, &remote) {
        (Some(f), _) => panpak_core::record::make_record(f, &ft)?,
        (None, Some(r)) => {
            panpak_core::record::record_bytes(&index_comp, &r.man_b, &r.sig_b, r.ft.root)
        }
        (None, None) => unreachable!("an origin is a file or an address"),
    };
    let dest = panpak_core::record::place(
        &packages,
        &man.app.id,
        &man.app.version,
        &panpak_core::hex(&ft.root),
        &record,
    )?;
    ensure!(dest.starts_with(&packages), "path outside the store");
    let was_here = dest.exists();
    if let (Some(u), false) = (&mut unfinished, was_here) {
        u.record = Some(dest.clone());
    }
    // The installed version, and whether this package replaces it as an update does: not when it is the same record (the same package again), and not when the installed record
    // cannot be read (`revision_before`) or the app has no pin, because then this install repairs the app.
    let current = appdir.join("current");
    let before = panpak_core::durable::resolve_link(&current).ok();
    let replaces = before.as_ref().is_some_and(|b| *b != dest);
    let over = replaces && revision_before.is_some() && !new_pin;
    let _copies = if replaces && !over {
        Some(remove::lock_no_copies(&man.app.id, "the install")?)
    } else {
        None
    };
    match (pkg_path, &remote) {
        (Some(pkg), _) => {
            let langs = install_langs(&store, &ft.root).to_arg();
            run_prepare(
                &stub,
                &[pkg.as_os_str(), "--languages".as_ref(), langs.as_ref()],
            )?
        }
        (None, Some(r)) => install_from_remote(
            &store,
            &stub,
            r,
            &man,
            &raw_index,
            &index_comp,
            &dest,
            history_after.take(),
        )?,
        (None, None) => unreachable!("an origin is a file or an address"),
    }
    mark("prepared");
    if let (true, Some((_, old))) = (over, &installed_record) {
        let sockets = opens_more_sockets(
            &store,
            (&old.manifest, &old.footer.root, &old.raw_index),
            (&man, &ft.root, &raw_index),
        );
        // The rest was asked before the files were unpacked. After a no nothing of this package is kept but files that no version names.
        let asked = accept_new_permissions(&man, &man, sockets, yes, accept_new, "package");
        if let Err(e) = asked {
            if !was_here {
                let _ = fs::remove_file(&dest);
            }
            return Err(e);
        }
        accepted |= sockets;
    }
    panpak_core::failpoint!("install.prepared");
    // The space of the app, before its pin: a stop here leaves a file that names the package, and the next install finds it by its key. The questions and the download took time: a
    // package file started by itself may have made the space meanwhile.
    let mut told = false;
    let space = match data {
        None => None,
        Some(DataChoice::Given(s)) => {
            give_data(&store, &s, &man, &package)?;
            Some(s)
        }
        Some(DataChoice::Its(s, asked)) => {
            if asked {
                panpak_core::owners::choice_made(&store, &s)?;
            }
            Some(s)
        }
        Some(DataChoice::New { pending, asked }) => Some(
            match panpak_core::owners::place_for(&store, &man, &package)? {
                panpak_core::owners::Place::Its(s, _) => s,
                panpak_core::owners::Place::Several(mut all) => all.remove(0).space,
                panpak_core::owners::Place::None(_) => {
                    told = !asked
                        && panpak_core::owners::spaces(&store, &man.app.id)?
                            .iter()
                            .any(|h| h.data);
                    let made = panpak_core::owners::new_space(&store, &man, &package, pending)?;
                    if let Some(u) = &unfinished {
                        u.made(&made)?;
                    }
                    made
                }
            },
        ),
    };
    if told {
        println!(
            "{}",
            fill(
                &tr(panpak_core::messages::DATA_NONE_HERE),
                &[
                    ("app", remove::clean(&man.app.name)),
                    ("id", man.app.id.clone())
                ]
            )
        );
    }
    panpak_core::failpoint!("install.owner_cleared");
    if new_pin {
        let rel = man
            .release
            .as_ref()
            .context("the package has no [release]")?;
        // What was known of this owner before the app was removed.
        let space = space
            .as_ref()
            .context("the data of the app was not chosen")?;
        let known = match panpak_core::owners::read(&store, space.name()) {
            panpak_core::owners::Found::Owner(o) if o.is_owner(&man) => Some(o),
            _ => None,
        };
        // With kept warnings that cannot be used the person was asked.
        let kept = panpak_core::owners::kept_for(&store, &man).unwrap_or_default();
        panpak_core::trust::modify(&appdir, |st| {
            st.space = Some(space.name().to_string());
            st.roots = vec![key.trim().to_string()];
            st.recovery = Some(new_trust.recovery.clone());
            st.source = panpak_core::trust::SOURCE_AUTHOR.to_string();
            if let Some(o) = known.as_ref().and_then(|o| o.warnings_for(&man)) {
                st.floor = o.floor;
                st.floor_version = o.floor_version.clone();
                st.waived_floor = o.waived_floor;
                st.seen_revision = st.seen_revision.max(o.seen_revision);
            }
            if kept.floor > st.floor {
                (st.floor, st.floor_version) = (kept.floor, None);
                st.waived_floor = kept.waived;
            }
            st.forced_host = host_forced;
            st.confirmed = by_domain.clone();
            st.installed = panpak_core::bgstate::now();
        })?;
        panpak_core::release::note_release(
            &appdir,
            rel.floor,
            rel.revision,
            panpak_core::version_said(&man),
        )?;
    } else {
        panpak_core::trust::modify(&appdir, |st| {
            // Over another version the note is written when that one is replaced (`apply_staged`).
            if !over {
                st.switch_note = switch_note.clone();
            }
            if let Some(s) = &space {
                st.space = Some(s.name().to_string());
            }
            // While the installed version stays (a copy of it runs), it keeps what it was allowed.
            st.forced_host = host_forced || (over && st.forced_host);
        })?;
    }
    panpak_core::failpoint!("install.pin_written");
    // The folders of the new version count from when it replaces the installed one.
    if !over {
        write_xdg_pin(&appdir, &xdg_found)?;
    }
    if man.update.as_ref().is_some_and(|u| u.url.is_some()) {
        write_update_url(&appdir, &man)?;
    }

    // One copy of the content: the tree. What stays of the package is its record (index, manifest, signature), written whole and synced
    // before `current` names it; the tree it describes was synced by `prepare`. From an address the record was written before `prepare`.
    if file.is_some() {
        panpak_core::durable::write_file(&dest, &record, 0o644)?;
    }
    panpak_core::failpoint!("install.record_written");
    // Installing over an installed app: the copies of icons that an earlier panpak made for the version being replaced go now, while that version is still
    // named by `current` (after the switch its bytes are no longer known).
    // (Over a version that stays while a copy runs they are still used: they go below, when `previous` names that version.)
    if !over {
        icons::forget_legacy_told(&store, &man.app.id);
    }
    // Over an installed version this is an update: the package is staged and applied as one, so the version before stays in `previous`, and while a copy of the app runs the
    // installed version stays too: two versions of one app never run at once (PANPAK-FORMAT.md 6.6).
    if over {
        let (_, old) = installed_record
            .as_ref()
            .context("missing current: reinstall")?;
        // Full access was given to what is installed now, not to another file.
        end_full_access(&appdir, &man)?;
        // The state, the link, and the yes last: a stop between them leaves a version that asks.
        panpak_core::pending::write_state(
            &appdir,
            accepted,
            is_security_update(&dest, &old.manifest),
            false,
        )?;
        panpak_core::failpoint!("install.state_written");
        panpak_core::durable::replace_symlink(&dest, &panpak_core::pending::link_path(&appdir))?;
        if accepted {
            panpak_core::pending::accept(&appdir)?;
        }
        panpak_core::failpoint!("install.pending_linked");
        match apply_staged(
            &store,
            &man.app.id,
            yes,
            accept_new,
            false,
            allow,
            Some(was_protected),
        ) {
            Ok(Applied::Done { .. }) => {
                panpak_core::trust::modify(&appdir, |st| st.forced_host = host_forced)?;
            }
            // Anything but a copy that runs took the staging away: the package is not installed.
            Ok(Applied::Skipped(why)) if panpak_core::pending::staged_record(&appdir).is_none() => {
                bail_code!(ErrorCode::E2000, "{} was not installed: {why}", man.app.id)
            }
            Ok(Applied::Open(why) | Applied::Skipped(why)) => {
                println!(
                    "{} {} is staged and not applied yet: {why}",
                    man.app.id,
                    panpak_core::version_label(&man)
                );
                warn_if_built_without_view(&man, &ft.root, &raw_index);
                return Ok(launcher);
            }
            Err(e) => {
                panpak_core::pending::clear(&appdir)?;
                return Err(e);
            }
        }
    }
    if before.as_ref() != Some(&dest) && !over {
        end_full_access(&appdir, &man)?;
    }
    // current -> record: launchers follow it, update/rollback move it.
    if let (false, Some(rel)) = (over, &man.release) {
        panpak_core::release::entered(&appdir, rel.floor)?; // before the version is in place, as in `apply_staged`
    }
    panpak_core::durable::replace_symlink(&dest, &current)?;
    panpak_core::failpoint!("install.version_named");
    if let Some(u) = unfinished.take() {
        u.done()?;
    }
    panpak_core::starts::reset_failed(&appdir);
    mark("record and current link written");
    panpak_core::failpoint!("install.current_linked");
    // Whose the data are, from now on. A failure is not one of the install: every later command tries again, and `doctor` says it.
    if let Err(e) = panpak_core::owners::sync(&store, &man.app.id) {
        if panpak_core::debug_enabled() {
            eprintln!("panpak: the owner of the data of {}: {e:#}", man.app.id);
        }
    }
    if let Some(apps) = appdir.parent() {
        panpak_core::durable::fsync_dir(apps)?;
    }
    // After a repair too: what the person chose for the mode ends with it.
    if !over {
        protected::mode_ended(&appdir, &man, was_protected);
    }

    fs::create_dir_all(launcher.parent().unwrap())?;
    ensure_stable_panpak(&store)?;
    // The entry first, then the launcher: the portals know an app by its entry (`panpak.<id>.desktop`), and the launcher is the way to start it, so an
    // app that can be started always has the entry that names it (docs/DESKTOP-INTEGRATION.md, section 3).
    // Its name is of the space, which was chosen above.
    let desktop = desktop_path(&man.app.id)?;
    fs::create_dir_all(desktop.parent().unwrap())?;
    let schemes = manifest_schemes(&man);
    let mimes = manifest_mime_types(&man);
    let twin = twin_state(&man);
    let text = entry_text(
        &store,
        &man.app.id,
        &man.app.name,
        &launcher,
        &schemes,
        &mimes,
        manifest_wm_class(&man),
        install_icon(&store, &man, &ft.root).as_deref(),
        twin,
        panpak_core::fullaccess::no_files(&store.join("apps").join(&man.app.id), &man),
    )?;
    let before = fs::read_to_string(&desktop).ok();
    write_replacing(&desktop, &text, 0o644, "desktop entry", &|s| {
        desktop_is_ours(s, &man.app.id, &launcher)
    })?;
    note_stale_menu(before.as_deref(), &text);
    panpak_core::failpoint!("install.entry_written");
    write_replacing(
        &launcher,
        &dsk::launcher_sh(&man.app.id, &stub, &current)?,
        0o755,
        "launcher",
        &|s| launcher_is_ours(s, &man.app.id),
    )?;
    icons::forget_legacy_told(&store, &man.app.id);
    // An entry written under the old name by an earlier version is replaced by this one.
    let moved = remove_legacy_desktop(&man.app.id, &launcher)?;
    if moved {
        println!(
            "note: the desktop entry is now panpak.{}.desktop; the old {}.desktop was removed",
            man.app.id, man.app.id
        );
    }
    if !schemes.is_empty() || !mimes.is_empty() || moved {
        refresh_desktop_database(desktop.parent().unwrap());
    }

    panpak_core::failpoint!("install.launcher_written");
    mark("links, launcher, entry and icons written");
    println!("installed: {} (runtime {best_abi})", man.app.id);
    // How it gets full access, at the first install only, and here: its programs are looked at in the files of the app, which are there now.
    if new_pin && panpak_core::fullaccess::may_be_given(&man) {
        if let Some(how) =
            full_access_how(&man, under_t_in_store(&ft.root, &raw_index), &idx_entries)
        {
            use panpak_core::messages::{FULL_ACCESS_HOW, FULL_ACCESS_NOT_ASKED_HOW};
            // Here the line stands alone, not under the row of the permission.
            let how = if how == FULL_ACCESS_HOW {
                FULL_ACCESS_NOT_ASKED_HOW
            } else {
                how
            };
            let vals = [("id", man.app.id.clone())];
            println!(
                "{}",
                panpak_core::i18n::fill(&panpak_core::i18n::tr(how), &vals)
            );
        }
    }
    println!("launcher: {}", launcher.display());
    // The programs of the app that will not work here, from the signed report of the tree that `prepare` made (PANPAK-FORMAT.md §7.2).
    let tree = store.join("trees").join(panpak_core::hex(&ft.root));
    if let Ok(Some(report)) = panpak_core::modules::load_from_tree(&tree, &man) {
        let missing = programs_not_working(&report, man.origin.is_some());
        if !missing.is_empty() {
            eprintln!(
                "{}",
                install_not_working_text(&man.app.name, man.origin.is_some(), &missing)
            );
        }
    }
    warn_if_built_without_view(&man, &ft.root, &raw_index);
    if over {
        // As after an update: what nothing names any more goes, with this command's locks let go, and the cache of the app is emptied (PANPAK-FORMAT.md section 6.9).
        drop(app_lock);
        drop(store_lock);
        gc::after(&store, &[]);
        if let Err(e) =
            app_space(&man.app.id).and_then(|s| panpak_core::cachewipe::after_change(&s))
        {
            eprintln!(
                "panpak: the cache of {} was not emptied: {}",
                man.app.id,
                panpak_core::err_text(&e)
            );
        }
    }
    Ok(launcher)
}

/// The line of `doctor` for a library that only modules ask for and that nothing provides here: which library, and which modules will not load (from
/// the signed report of the modules; the first ones, then how many more).
fn not_available_line(lib: &str, unbundled: &[panpak_core::modules::Unbundled]) -> String {
    match unbundled.iter().find(|u| u.lib == lib) {
        Some(u) if !u.by.is_empty() => {
            let more = if u.count > u.by.len() {
                format!(" and {} more", u.count - u.by.len())
            } else {
                String::new()
            };
            format!("lib {lib}: not available here; the modules that ask for it will not load: {}{more}", u.by.join(", "))
        }
        _ => format!("lib {lib}: not available here (only modules ask for it; they will not load)"),
    }
}

/// The line of `doctor` for a library that the resolution chose. A library of the glibc family of the package (`.panpak/glibc/`, reached from
/// the system's side through the farm) says so, with its path in the tree; the others keep their source as it is.
fn lib_source_line(lib: &str, source: &panpak_core::abi::Source, tree: &Path) -> String {
    if let panpak_core::abi::Source::Host(p) = source {
        if let Ok(rel) = p.strip_prefix(tree) {
            if rel.starts_with(".panpak/glibc") {
                return format!(
                    "lib {lib}: the glibc family of the package ({})",
                    rel.display()
                );
            }
        }
    }
    format!("lib {lib}: {source:?}")
}

/// `panpak doctor`: system and optional package status.
/// Returns true if all OK, false if any check fails.
/// Every KO prints the suggested fix; exit code left to the caller.
fn cmd_doctor(pkg: Option<&Path>, fix: bool, details: bool) -> Result<bool> {
    let mut ok = true;
    let mut line = |good: bool, msg: &str| {
        println!("{} {msg}", if good { "OK  " } else { "KO  " });
        ok &= good;
    };

    // Kernel + Landlock ABI (real probe, not declared version).
    let release = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "?".into());
    match panpak_core::detect_abi() {
        Ok(abi) => line(true, &format!("kernel {release}, Landlock {abi:?} ({})", abi_features(abi))),
        Err(e) => line(false, &format!("kernel {release}, Landlock unavailable ({}); kernel >= 5.13 with CONFIG_SECURITY_LANDLOCK=y required", panpak_core::err_text(&e))),
    }
    // The permission `gvfs` (network locations, shared folders, drives) needs the file services of the system; without them an app that asks for it works as before.
    if panpak_core::gvfs_installed() {
        println!("OK   GVfs: the file services of the system are installed (an app with the permission `gvfs` can open network locations, shared folders and drives)");
    } else {
        println!("NOTE GVfs: the file services of the system are not installed; an app that asks for the permission `gvfs` runs without network locations, shared folders and drives");
    }
    // Whether the apps with `audio` get the sound server of Panpak here, and what its clients can still do (THREAT-MODEL.md KL-30).
    for l in panpak_core::soundserver::doctor_lines() {
        println!("{l}");
    }
    // An app prints only on the queues of cupsd: a printer that libcups finds on the network but that is not set up is not one (docs/PRINTING.md).
    let found = lpstat_within(&["-e"]);
    let queues = lpstat_within(&["-v"]);
    if let (Some(found), Some(queues)) = (found, queues) {
        let only = discovered_only(&found, &queues);
        if !only.is_empty() {
            println!("NOTE printing: Printers found on the network but not set up on this computer: {}. Apps in Panpak print only on printers that are set up. To set one up, add it in your system's printer settings.", only.join(", "));
        }
    }
    if panpak_core::detect_abi().is_ok_and(|a| a < landlock::ABI::V5) {
        println!("NOTE device ioctl: Landlock V5 (Linux 6.10) is needed to refuse ioctl on devices; on this kernel an app may use the ioctl of any device it can open (/dev/null, /dev/zero, /dev/tty and /dev/dri only are reachable)");
    } else {
        println!("OK   device ioctl: refused on every device except the terminal (/dev/tty) and the GPU (/dev/dri)");
    }
    // The seccomp filter that the inner stub installs before the app. Without kernel support the app does not start.
    if panpak_core::seccomp::kernel_supports() {
        println!("OK   seccomp: filter supported; every app starts with {} system calls refused (io_uring, bpf, ptrace, user namespaces ...)", panpak_core::seccomp::describe().len());
    } else {
        line(false, "seccomp: the kernel has no filter support (CONFIG_SECCOMP_FILTER); apps do not start without the filter (PANPAK-E3002)");
    }
    // The Wayland compositor: with the security context protocol the app gets a socket the compositor knows as sandboxed.
    match (
        std::env::var_os("XDG_RUNTIME_DIR"),
        std::env::var("WAYLAND_DISPLAY")
            .ok()
            .filter(|w| !w.is_empty()),
    ) {
        (Some(rt), Some(w)) => {
            let sock = if Path::new(&w).is_absolute() {
                PathBuf::from(&w)
            } else {
                Path::new(&rt).join(&w)
            };
            match panpak_core::wayland::supported(&sock) {
                Ok(true) => println!("OK   Wayland: the compositor supports security contexts (wp_security_context_v1); each app gets a socket that the compositor knows as sandboxed"),
                Ok(false) => println!("NOTE Wayland: the compositor does not support security contexts (GNOME's Mutter does not yet); apps get the normal socket, so they have the same powers over the desktop as any other Wayland client"),
                Err(e) => println!("NOTE Wayland: cannot ask the compositor at {} ({}); apps get the normal socket", sock.display(), panpak_core::err_text(&e)),
            }
        }
        _ => println!("NOTE Wayland: no WAYLAND_DISPLAY in this session; the check was skipped"),
    }
    // Local sockets: D-Bus, ssh-agent, gpg-agent (see THREAT-MODEL.md). Two layers that work apart:
    // the isolated view (bubblewrap) and Landlock V9.
    let view = panpak_core::view_status_fresh();
    match &view {
        panpak_core::ViewStatus::Usable => {
            let v = panpak_core::bwrap_version().unwrap_or_else(|| "version unknown".to_string());
            println!("OK   isolated view: {v} at {} works (private /tmp and /run, only allowed sockets; the app has its own home, with your fonts, themes and settings in it, read-only)", panpak_core::bwrap().unwrap_or_default().display());
            own_sandbox_doctor_line(true);
            if let Some(why) = runtime_dir_not_for_view() {
                line(false, &why);
            }
        }
        panpak_core::ViewStatus::Unusable(why) => {
            println!("NOTE isolated view: not available, {}", why.reason());
            own_sandbox_doctor_line(false);
            let (remedy, detail) = why.remedy_lines(Path::new("/"));
            for l in &remedy {
                println!("     {l}");
            }
            if let Some(d) = detail.filter(|_| details) {
                println!("     {d}");
            }
            println!("     without it, an app from an AppImage starts only without isolation, after you allow it; the other apps do not start");
            println!("     with it the app has the same home path as everybody, with your fonts, themes and icons inside it");
        }
    }
    // Without the view the line says only that Panpak does not filter the sockets: what Landlock still does there is in THREAT-MODEL.md KL-4,
    // as a fact and not as a promise.
    let iso =
        panpak_core::socket_isolation(panpak_core::detect_abi().ok(), None, view.usable(), false);
    if view.usable() {
        println!(
            "{} local sockets: active layers: {}",
            if iso.level == panpak_core::SocketIsolation::Isolated {
                "OK  "
            } else {
                "NOTE"
            },
            iso.layers()
        );
        if let Some(w) = iso.level.warning() {
            println!("     {w}");
        }
    } else {
        println!("NOTE local sockets: not filtered (no isolated view)");
    }
    // The filtered session bus (portals, notifications): needs the view, a systemd user manager and xdg-dbus-proxy.
    let no_bus = if view.usable() {
        "apps get no session bus"
    } else {
        "the session bus is not filtered for apps (no isolated view)"
    };
    {
        use panpak_core::dbus::ProxyStatus::*;
        match panpak_core::dbus::proxy_status() {
            Usable { path, version } if view.usable() => {
                let user_bus = std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|rt| Path::new(&rt).join("bus").exists());
                if user_bus {
                    println!("OK   D-Bus filter: xdg-dbus-proxy {}.{}.{} at {}; apps get portals (settings, inhibit) and the notifications and tray they ask for", version.0, version.1, version.2, path.display());
                } else {
                    println!("NOTE D-Bus filter: no user bus ($XDG_RUNTIME_DIR/bus), so no systemd user manager to make the scope; apps get no session bus");
                }
            }
            Usable { .. } => println!("NOTE D-Bus filter: xdg-dbus-proxy is there but the isolated view is not available; {no_bus}"),
            NotFound => {
                println!("NOTE D-Bus filter: {}; {no_bus} (no portals, notifications or tray)", panpak_core::hostprog::not_found("xdg-dbus-proxy"));
                let tr = |id| panpak_core::i18n::tr(id).into_owned();
                let remedy = tr(panpak_core::messages::PROXY_REMEDY_MISSING);
                println!("     {}", panpak_core::i18n::fill(&tr(panpak_core::messages::VIEW_TO_GET_IT), &[("remedy", remedy)]));
            }
            TooOld { path, version } => println!("NOTE D-Bus filter: {} is {}.{}.{}, {}.{}.{} or newer is needed; {no_bus}", path.display(), version.0, version.1, version.2, panpak_core::dbus::MIN_PROXY.0, panpak_core::dbus::MIN_PROXY.1, panpak_core::dbus::MIN_PROXY.2),
            Broken { path, why } => println!("NOTE D-Bus filter: {} does not work ({why}); {no_bus}", path.display()),
        }
    }
    // The file dialog and the files given at the start need the folder of the document portal (xdg-document-portal, started by the desktop's portal).
    if panpak_core::permissions::documents_available() {
        println!("OK   file dialog: the document portal folder is there; apps open and save the files you choose in the dialog of your desktop, and receive the files they are opened with and the files you drag onto them");
    } else {
        println!("NOTE file dialog: no document portal folder ($XDG_RUNTIME_DIR/doc/by-app); apps use their own dialog, which sees only the folders they were granted");
    }
    // User namespaces (needed by containers/tooling, not the stub).
    match fs::read_to_string("/proc/sys/user/max_user_namespaces") {
        Ok(v) if v.trim().parse::<u64>().unwrap_or(0) > 0 => {
            line(true, &format!("user namespaces: max {}", v.trim()))
        }
        _ => line(
            false,
            "user namespaces disabled; suggestion: sysctl -w user.max_user_namespaces=15000",
        ),
    }
    // Disk space for the store.
    let store = store_dir()?;
    let _ = fs::create_dir_all(&store);
    match disk_free(&store) {
        Some(free) if free > 100 * 1024 * 1024 => {
            line(true, &format!("disk store: {} free", humansize(free)))
        }
        Some(free) => line(
            false,
            &format!(
                "disk store almost full ({} free); free some space",
                humansize(free)
            ),
        ),
        None => line(false, "unreadable disk store (statvfs failed)"),
    }
    // GPU.
    match fs::read_dir("/dev/dri") {
        Ok(rd) => {
            let devs: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            line(true, &format!("GPU /dev/dri present: {}", devs.join(",")));
        }
        Err(_) => line(true, "GPU /dev/dri absent (software rendering only)"),
    }
    // The paths the sandbox opens for its rules: one that exists but cannot be opened is left out of the
    // rules by the stub (with a warning at each start) and stays denied.
    {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let wayland = std::env::var("WAYLAND_DISPLAY").ok();
        let mut paths: Vec<PathBuf> = panpak_core::SYSTEM_RULE_PATHS
            .iter()
            .map(PathBuf::from)
            .collect();
        paths.extend(panpak_core::implied_sockets(
            None,
            runtime.as_deref(),
            wayland.as_deref(),
        ));
        let bad = panpak_core::unopenable_rule_paths(paths.iter().map(PathBuf::as_path));
        if bad.is_empty() {
            line(true, "sandbox rule paths: all that exist can be opened");
        } else {
            for (path, e) in bad {
                line(
                    false,
                    &format!(
                        "sandbox rule path {} cannot be opened ({e}); the stub leaves its rule out",
                        path.display()
                    ),
                );
            }
        }
    }
    // Host glibc.
    match panpak_core::host::glibc_of_system() {
        Some(ver) => line(true, &format!("libc host: glibc {ver}")),
        None => line(
            false,
            &panpak_core::i18n::tr(panpak_core::messages::DOCTOR_NO_LIBC),
        ),
    }
    // The apps whose glibc family wins (PANPAK-FORMAT.md §7.7): the security updates of the system's glibc do not reach them. In one line; with
    // `--details`, the side of each family of every app that carries one. Only the apps whose tree carries a family are read. With a package,
    // its own lines below say it.
    if pkg.is_none() {
        let cat = panpak_core::i18n::current();
        let mut family: Vec<String> = Vec::new();
        let mut shown: Vec<(String, bool, Vec<String>)> = Vec::new();
        for id in protected::installed_ids() {
            let appdir = store.join("apps").join(&id);
            let Ok(rec) = panpak_core::durable::resolve_link(&appdir.join("current")) else {
                continue;
            };
            let Ok(o) = panpak_core::record::open_verified(&rec) else {
                continue;
            };
            let tree = store.join("trees").join(panpak_core::hex(&o.footer.root));
            let (glibc, others) = families::carries(&tree, details);
            if !glibc && !others {
                continue;
            }
            let f = families::of_tree(&tree, &o.manifest);
            let name: String = o
                .manifest
                .app
                .name
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            let wins = f.glibc.as_ref().is_some_and(|g| g.family);
            if wins {
                family.push(name.clone());
            }
            if details {
                shown.push((name, wins, families::lines(&f, cat)));
            }
        }
        if let Some(l) = families::doctor_line(&family, cat) {
            println!("NOTE {l}");
            for (name, _, lines) in shown.iter().filter(|s| s.1) {
                for l in lines {
                    println!("     {name}: {l}");
                }
            }
        }
        for (name, _, lines) in shown.iter().filter(|s| !s.1) {
            for l in lines {
                println!("OK   {name}: {l}");
            }
        }
    }
    // The installed version of each app: can this panpak read it, and are its files there. (`panpak doctor <app>` compares every file with the signed index.)
    for id in protected::installed_ids() {
        let appdir = store.join("apps").join(&id);
        let Ok(rec) = panpak_core::durable::resolve_link(&appdir.join("current")) else {
            continue;
        };
        let has_files = |root: &str| {
            let complete = store.join("trees").join(root).join(".complete");
            !matches!(complete.try_exists(), Ok(false))
        };
        let found = panpak_core::record::look(&rec);
        // A version of a newer Panpak may have a key record that this one does not read, and one that could not be read now may be such a version: only that is said.
        if !matches!(found, Look::Newer(_) | Look::NotRead(_)) {
            let installed = match &found {
                Look::Readable(o) => o.manifest.trust.as_ref(),
                _ => None,
            };
            if let Some(why) = remove::key_problem(&appdir, &id, installed) {
                line(false, &format!("{id}: {why}"));
            }
        }
        match found {
            Look::Readable(o) => {
                if !has_files(&panpak_core::hex(&o.footer.root)) {
                    let updates = fs::read_to_string(appdir.join("update.url"))
                        .is_ok_and(|u| !u.trim().is_empty());
                    line(
                        false,
                        &format!("{id}: {}", remove::files_missing(&id, updates)),
                    );
                }
            }
            Look::Newer(_) => line(false, &format!("{id}: {}", remove::UNREAD_NEWER)),
            Look::Damaged(_) => line(false, &format!("{id}: {}", remove::UNREAD_DAMAGED)),
            Look::Missing => line(false, &format!("{id}: {}", remove::UNREAD_MISSING)),
            Look::NotRead(e) => line(
                false,
                &format!(
                    "{id}: {} ({})",
                    remove::UNREAD_NOW,
                    panpak_core::err_text(&e)
                ),
            ),
        }
    }
    // What each installed app needs of the system (`[host]`): what the machine lacks, whether the person installed the app anyway, and what this session lacks.
    let facts = panpak_core::host::Facts::detect();
    for id in protected::installed_ids() {
        let appdir = store.join("apps").join(&id);
        let Some(m) = installed_manifest(&appdir) else {
            continue;
        };
        let forced = panpak_core::trust::read(&appdir).is_some_and(|t| t.forced_host);
        host_report(&m, forced, &facts, &mut line);
    }
    // The menu entry and the launcher of each app: the portals know an app by its entry (`Hidden=true` or a missing entry takes the identity away; `NoDisplay=true` does
    // not), so a menu editor that deleted or hid the entry has switched off notifications and the portals of tomorrow for that app. Nothing is repaired unless `--fix`.
    for id in protected::installed_ids() {
        let appdir = store.join("apps").join(&id);
        let Some(m) = installed_manifest(&appdir) else {
            continue;
        };
        let (Ok(entry), Some(home)) = (desktop_path(&id), dirs::home_dir()) else {
            continue;
        };
        let name: String = m.app.name.chars().filter(|c| !c.is_control()).collect();
        match dsk::identity_problem(&entry, &home.join(".local/bin").join(&id)) {
            None if dsk::is_menu_hidden(&appdir) => println!("NOTE {name}: out of the menu by your choice; all its functions work (`panpak show {id}` puts it back)"),
            None => {}
            Some(why) => {
                let what = identity_what(why);
                if fix {
                    match restore_menu_entry(&id) {
                        Ok(()) => line(true, &format!("{name}: {what}; written again")),
                        Err(e) => line(false, &format!("{name}: {what}, and it could not be written again: {}", panpak_core::err_text(&e))),
                    }
                } else {
                    line(false, &identity_line(why, &name, &id));
                }
            }
        }
    }
    // The apps that have full access to the computer, by the choice of the person (PANPAK-FORMAT.md §3.1.14).
    for id in protected::installed_ids() {
        if full_access_since(&id).is_some() {
            use panpak_core::i18n::{fill, tr};
            let name = installed_manifest(&store.join("apps").join(&id))
                .map_or_else(|| id.clone(), |m| remove::clean(&m.app.name));
            let vals = [("name", name), ("id", id)];
            println!(
                "NOTE {}",
                fill(&tr(panpak_core::messages::FULL_ACCESS_GIVEN), &vals)
            );
        }
    }
    // Without the isolated view only a package converted from an AppImage starts, without isolation and after the person allowed it (PANPAK-FORMAT.md
    // §7.9): one line says it for each. Any other app does not start (PANPAK-E2009): the start says it in plain words, the details are here (for an app
    // whose programs find their loader at `/t`, how many). The ELF files of the tree are read only on a machine without the view.
    if !panpak_core::view_status().usable() {
        for id in protected::installed_ids() {
            if full_access_since(&id).is_some() {
                continue;
            }
            let appdir = store.join("apps").join(&id);
            let Ok(rec) = panpak_core::durable::resolve_link(&appdir.join("current")) else {
                continue;
            };
            let Ok(o) = panpak_core::record::open_verified(&rec) else {
                continue;
            };
            let Ok((_, entries)) = panpak_core::parse_index(&o.raw_index) else {
                continue;
            };
            let n = panpak_core::interp::programs_in_tree(
                &store.join("trees").join(panpak_core::hex(&o.footer.root)),
                &entries,
            );
            let name: String = o
                .manifest
                .app
                .name
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            if panpak_core::outside::starts_without_view(&o.manifest, n) {
                use panpak_core::{
                    i18n::{fill, tr},
                    messages as m, outside,
                };
                let text = if outside::is_allowed(&appdir) {
                    let date =
                        outside::allowed_at(&appdir).map_or_else(String::new, outside::local_date);
                    let date = if date.is_empty() { "?".into() } else { date };
                    fill(
                        &tr(m::DOCTOR_NO_VIEW_ALLOWED),
                        &[("name", name), ("date", date), ("id", id.clone())],
                    )
                } else {
                    fill(&tr(m::DOCTOR_NO_VIEW_TO_ASK), &[("name", name)])
                };
                println!("NOTE {text}");
                continue;
            }
            let (plain, detail) = loader_lines(None, &name, n);
            line(false, &plain);
            if details && n > 0 {
                println!("     {detail}");
            }
        }
    }
    // The last start of an app ended in two systemd units (PANPAK-FORMAT.md §9.5): the desktop moved the stub after the start and the stub could not bring it
    // back. The stub leaves a file in the folder of the app in `$XDG_RUNTIME_DIR` (gone at the next start that ends in one unit, and at logout).
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|r| !r.is_empty())
        .map(PathBuf::from)
    {
        for id in protected::installed_ids() {
            if let Some(split) = scope_split(&store, &rt, &id) {
                let (plain, more) = scope_split_lines(None, &split, &id);
                println!("NOTE {plain}");
                if details {
                    println!("     {more}");
                }
            }
            // Its last start had no sound: the sound server of Panpak did not start within a minute (PANPAK-FORMAT.md §9.2); the note goes when
            // the server answers.
            let sound = panpak_core::stalelocks::app_runtime_dir(
                &rt,
                &app_space(&id).or_else(|_| Space::first(&id))?,
            )
            .join(panpak_core::soundserver::LATE_NOTE);
            if let Some(why) = read_note(&sound) {
                let name = background::installed_name_version(&store.join("apps").join(&id))
                    .map(|(n, _)| n)
                    .unwrap_or_else(|| id.clone());
                let name: String = name.chars().filter(|c| !c.is_control()).collect();
                println!(
                    "{}",
                    panpak_core::soundserver::late_line(&name, &clean_note(why.trim_end()))
                );
            }
        }
    }
    // A copy of panpak in the store newer than this one: the background jobs run that copy, and this one does not touch it.
    if let StoreCopy::Newer(have, built) = store_copy_state(&store) {
        use panpak_core::i18n::{fill, tr};
        use panpak_core::messages as m;
        let [mine, have] = panpak_core::outside::two_builds(
            (env!("CARGO_PKG_VERSION"), build_epoch()),
            (&have, built),
        );
        let vals = vec![
            ("mine", mine),
            ("have", have),
            ("how", tr(m::how_to_update()).into_owned()),
        ];
        println!("NOTE {}", fill(&tr(m::DOCTOR_STORE_COPY_NEWER), &vals));
    }
    // An update that needs a newer panpak (PANPAK-FORMAT.md §6.7), seen by this panpak: the line says how to update panpak; `--details` adds the levels of the
    // format. A note: the app keeps working at its version.
    for id in protected::installed_ids() {
        let appdir = store.join("apps").join(&id);
        let st = panpak_core::bgstate::read(&appdir);
        if !st.needs_newer_now() {
            continue;
        }
        let Some((name, _)) = background::installed_name_version(&appdir) else {
            continue;
        };
        use panpak_core::i18n::{fill, tr};
        use panpak_core::messages as m;
        let vals = vec![
            ("name", name),
            ("version", st.needs_version.clone()),
            ("how", tr(m::how_to_update()).into_owned()),
            ("need", st.needs_level.to_string()),
            ("have", st.needs_have.to_string()),
        ];
        let said = if panpak_core::made_form(&st.needs_version) {
            ""
        } else {
            &st.needs_version
        };
        println!(
            "NOTE {}",
            fill(&tr(m::for_version(m::DOCTOR_NEEDS_NEWER, said)), &vals)
        );
        if details && st.needs_kind == "format" {
            println!("     {}", fill(&tr(m::DOCTOR_NEEDS_LEVELS), &vals));
        }
    }
    // The environment of the start script (PANPAK-FORMAT.md §7.5): an app whose record of its current version was refused, or whose probes failed for a fault
    // of the machine up to the limit, starts the normal way. One plain line, with no value of the app; `--details` adds the reason (the variable and the value
    // that refused it, or the last fault). `--fix` forgets the record: the next start probes again.
    for id in protected::installed_ids() {
        if let Some((name, rec, detail)) = fast_start_off(&store, &id) {
            println!(
                "NOTE {name}: {}",
                panpak_core::i18n::tr(panpak_core::messages::FAST_START_OFF)
            );
            if details {
                println!("     {detail}");
            }
            if fix {
                let path = panpak_core::envrecord::record_path(&store, &rec.key.root);
                match fs::remove_file(&path) {
                    Ok(()) => println!(
                        "     {}",
                        panpak_core::i18n::fill(
                            &panpak_core::i18n::tr(panpak_core::messages::FAST_START_FORGOTTEN),
                            &[("name", name.clone())]
                        )
                    ),
                    Err(e) => line(
                        false,
                        &panpak_core::i18n::fill(
                            &panpak_core::i18n::tr(panpak_core::messages::FAST_START_NOT_FORGOTTEN),
                            &[
                                ("name", name.clone()),
                                ("path", path.display().to_string()),
                                ("why", e.to_string()),
                            ],
                        ),
                    ),
                }
            }
        }
    }
    // The compiled Python files of the trees (PANPAK-FORMAT.md §7.6): `--fix` takes them away (a power loss can leave a file that the mark does not cover,
    // or a disk can spoil one), with the count of failures, so a stopped folder gets another chance; the next start of each app makes them again. The list
    // of the first files stays: it depends on the tree only. A folder whose lock is held (a compile runs) is left alone.
    if fix {
        let mut n = 0;
        if let Ok(rd) = fs::read_dir(store.join("pyc")) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let is_root = name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit());
                if !is_root || !fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir()) {
                    continue;
                }
                let lock = std::os::unix::fs::OpenOptionsExt::custom_flags(
                    fs::OpenOptions::new().read(true),
                    libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
                .open(store.join("pyc").join(format!("{name}.lock")));
                // SAFETY: flock on a descriptor owned by `l`, released when it goes.
                if lock.as_ref().is_ok_and(|l| unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(l), libc::LOCK_EX | libc::LOCK_NB) } != 0) {
                    continue;
                }
                let _ = fs::remove_file(store.join("pyc").join(format!("{name}.fails")));
                if fs::remove_dir_all(e.path()).is_ok() {
                    n += 1;
                }
            }
        }
        if n > 0 {
            println!(
                "     {}",
                panpak_core::i18n::fill(
                    &panpak_core::i18n::tr(panpak_core::messages::PYC_FORGOTTEN),
                    &[("n", n.to_string())]
                )
            );
        }
    }
    // Installed runtime.
    match best_runtime(&store) {
        Ok((abi, p)) => {
            line(
                true,
                &format!("installed runtime: ABI {abi} ({})", p.display()),
            );
            // The rules of `ensure_own_runtime` may leave it there: said, since a correction may be only in the other one.
            let own = std::env::current_exe()
                .and_then(|e| e.canonicalize())
                .ok()
                .and_then(|e| stub_beside(&e, &store))
                .filter(|o| {
                    stub_abi(o).is_ok_and(|a| a == abi) && fs::read(o).ok() != fs::read(&p).ok()
                });
            if let Some(own) = own {
                let said = |f: &Path| {
                    stub_build_version(f)
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| "it does not say its version".into())
                };
                println!(
                    "NOTE the installed runtime is of another build than this program ({}; this program: {})",
                    remove::clean(&said(&p)),
                    remove::clean(&said(&own))
                );
            }
        }
        // No runtime on a fresh machine is not a fault: the first `panpak install` installs the one that comes with this program.
        Err(_) => {
            println!("NOTE no runtime is installed yet: the first `panpak install` installs it")
        }
    }
    // Whose the data of an app are: said when it cannot be written now, when the file is damaged, and when it was tried more than once. With `--fix` the work is done first.
    for id in protected::installed_ids() {
        use panpak_core::{
            i18n::{fill, tr},
            messages as m,
            owners::{self, State},
        };
        if fix {
            owners::sync_quietly(&store, &id);
        }
        let (why, how) = match owners::state(&store, &id) {
            State::Good => continue,
            State::Waiting(n) if n < 2 => {
                if details {
                    println!("NOTE {id}: Panpak has not written down yet which app this data belongs to; the next start of the app does it");
                }
                continue;
            }
            State::OfAnother => {
                if details {
                    println!("NOTE {id}: this data belonged to another app with the same id; an older Panpak installed this one in its place");
                }
                continue;
            }
            State::Newer => {
                println!("NOTE {id}: a newer Panpak wrote down which app this data belongs to: update Panpak before you remove the app or install it again");
                continue;
            }
            State::Waiting(_) => (
                tr(m::OWNER_WHY_UNKNOWN).into_owned(),
                tr(m::DOCTOR_OWNER_FIX),
            ),
            State::Damaged => (
                tr(m::OWNER_WHY_DAMAGED).into_owned(),
                tr(m::DOCTOR_OWNER_FIX),
            ),
            State::Blocked(e) => (e, tr(m::DOCTOR_OWNER_DISK)),
        };
        let name = installed_manifest(&store.join("apps").join(&id))
            .map_or_else(|| id.clone(), |x| remove::clean(&x.app.name));
        let path = owners::userdata(&store).join(owners::OWNERS);
        let how = fill(&how, &[("path", path.display().to_string())]);
        line(
            false,
            &fill(
                &tr(m::DOCTOR_OWNER),
                &[("name", name), ("why", why), ("how", how)],
            ),
        );
    }
    // The apps that are in protected mode (a floor above the installed version): a fixed state, said at every `doctor`, with the way out.
    for l in protected::doctor_lines() {
        println!("NOTE {l}");
    }
    // Where each app gets its updates (and who named the place), and a change of channel that took a release with the same number and other bytes.
    for l in protected::trust_lines() {
        println!("NOTE {l}");
    }
    // Package: COMPLETE verification (including every chunk: a doctor that
    // approved corrupt chunks would lie; see conformance/invalid-chunk.panpak).
    if let Some(pkg) = pkg {
        // A package file is verified whole; the record of an installed app is verified, and its tree is compared with the signed index.
        let checked = panpak_core::record::open_verified(pkg).and_then(|mut o| {
            let (chunks, entries) = panpak_core::parse_index(&o.raw_index)?;
            panpak_core::check_glibc_family(&o.manifest, &entries)?;
            if o.is_record {
                let tree = store.join("trees").join(panpak_core::hex(&o.footer.root));
                ensure_code!(tree.join(".complete").exists(), ErrorCode::E2007, "the files of the app are missing from the store: run `panpak repair {}`", o.manifest.app.id);
                let (bad, _) = verify_tree(&tree, &chunks, &entries)?;
                ensure_code!(
                    bad.is_empty(),
                    ErrorCode::E2007,
                    "{} file(s) of the tree do not match the signed index, for example {}: run `panpak repair {}`",
                    bad.len(),
                    bad.iter().take(3).map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "),
                    o.manifest.app.id
                );
            } else {
                let stub_len = chunks.iter().map(|c| c.off).min().unwrap_or(o.footer.index_off);
                panpak_core::verify_stub_range(&mut o.file, stub_len, &o.manifest)?;
                let (mut dec, mut raw) = (panpak_core::ChunkDecoder::new()?, Vec::new());
                for c in &chunks {
                    let comp = panpak_core::read_at(&mut o.file, c.off, c.comp as u64)?;
                    dec.decode(&comp, c.raw as u64, &mut raw)?;
                    panpak_core::verify_chunk(c, &raw)?;
                }
            }
            let report = if o.is_record {
                let tree = store.join("trees").join(panpak_core::hex(&o.footer.root));
                if tree.join(".complete").exists() { panpak_core::modules::load_from_tree(&tree, &o.manifest).ok().flatten() } else { None }
            } else {
                panpak_core::modules::load_from_package(&mut o.file, &o.raw_index, &o.manifest)?
            };
            Ok((o.footer, o.manifest, entries, report))
        });
        match checked {
            Ok((ft, man, entries, report)) => {
                line(
                    true,
                    &format!(
                        "verified package: {} {} (root {})",
                        man.app.id,
                        panpak_core::version_label(&man),
                        &panpak_core::hex(&ft.root)[..16]
                    ),
                );
                // What the package needs of the system (`[host]`).
                if let Some(h) = &man.host {
                    let facts = panpak_core::host::Facts::detect();
                    if panpak_core::host::unmet(h, &facts, panpak_core::host::Scope::All).is_empty()
                    {
                        line(
                            true,
                            "host: this system and this session have what the package needs",
                        );
                    }
                    host_report(&man, false, &facts, &mut line);
                }
                if let Ok(locks) = panpak_core::stalelocks::find_for_app(
                    &app_space(&man.app.id).or_else(|_| Space::first(&man.app.id))?,
                ) {
                    if !locks.is_empty() {
                        println!("NOTE {} stale lock file(s) of {} (left by a copy that was killed; the app may refuse to start): run `panpak data unlock {}`", locks.len(), man.app.id, man.app.id);
                    }
                }
                let need: Vec<String> = man
                    .abi
                    .as_ref()
                    .and_then(|a| a.needs.clone())
                    .unwrap_or_default();
                let prefer: Vec<String> = man
                    .abi
                    .as_ref()
                    .and_then(|a| a.prefer_host.clone())
                    .unwrap_or_default();
                // The libraries that no program asks for (only modules do): left out when nothing provides them.
                let allowed: Vec<String> = report
                    .as_ref()
                    .map(|r| r.optional_of(&need, man.origin.is_some()))
                    .unwrap_or_else(|| need.clone());
                let tree = store.join("trees").join(panpak_core::hex(&ft.root));
                // The files of the tree are read through `treefs` (never out of the tree).
                let tree_fs = if tree.is_dir() {
                    Some(panpak_core::treefs::Tree::open(&tree)?)
                } else {
                    None
                };
                if let Some(line) = x11_sign(
                    &man,
                    Some(&entries),
                    &mut read_from_store_tree(tree.clone()),
                )
                .and_then(|sign| x11_doctor_line(&man, sign))
                {
                    println!("{line}");
                }
                if let Some(line) = converted_own_sandbox_line(&man) {
                    println!("{line}");
                }
                let installed = tree_fs
                    .as_ref()
                    .is_some_and(|t| t.exists(Path::new(&man.app.entry)));
                // The libraries the package carries: from the tree when it is on disk (the app has been started), else from the index of the package
                // (before the first start the tree does not exist: reading the folder would call every library of the package missing).
                let host = panpak_core::abi::host_libs();
                // From the tree, the same inventory as the stub's start (a converted tree may leave its glibc out, PANPAK-FORMAT.md §7.9).
                let bundled = if let Some(t) = tree_fs.as_ref().filter(|_| installed) {
                    if man.origin.is_some() {
                        println!("     {}", converted_start(t, &man.app.entry));
                    }
                    let (bundled, bound) =
                        panpak_core::abi::bundled_for_start_with_bound(t, &man, &host);
                    if let Some(what) = bound {
                        println!("{}", glibc_bound_note(&what));
                    }
                    bundled
                } else {
                    panpak_core::abi::bundled_libs_from_entries(&entries)
                };
                // The same resolution as the stub does: the rules, then the symbol check. Without the
                // tree (the app is not installed yet) only the rules can be applied.
                let resolved = if installed {
                    panpak_core::abi::resolve_tree(
                        &mut tree_fs
                            .clone()
                            .map(panpak_core::abi::InfoCache::for_tree)
                            .unwrap_or_default(),
                        Path::new("/"),
                        &tree,
                        &man,
                        &host,
                        &bundled,
                        &[],
                    )
                    .map(Some)
                } else {
                    Ok(None)
                };
                let chosen = match resolved {
                    Ok(Some(r)) => Ok((r.decisions.clone(), Some(r))),
                    Ok(None) => {
                        // Before the tree is there, only the rules. A built package keeps its Qt whole as at install (no file is read for
                        // it); a conversion needs its files for that, so it gets the rules without a kept Qt.
                        let own_qt = if man.origin.is_none() && report.is_some() {
                            panpak_core::abi::own_qt(
                                &mut panpak_core::abi::InfoCache::default(),
                                &tree,
                                &man,
                                &need,
                                &bundled,
                            )
                        } else {
                            Vec::new()
                        };
                        let policy = panpak_core::abi::Policy {
                            own_qt,
                            converted: man.origin.is_some(),
                        };
                        panpak_core::abi::decide_policy(
                            &need,
                            &prefer,
                            &allowed,
                            &host,
                            &bundled,
                            &std::collections::HashMap::new(),
                            &policy,
                        )
                        .map(|d| (d, None))
                    }
                    Err(e) => Err(e),
                };
                match chosen {
                    Ok((ds, resolution)) => {
                        for (n, s) in &ds {
                            line(true, &lib_source_line(n, s, &tree));
                        }
                        let decided: std::collections::HashSet<&str> =
                            ds.iter().map(|(n, _)| n.as_str()).collect();
                        for n in &need {
                            if n.starts_with("ld-linux") || *n == "ld.so" {
                                line(true, &format!("lib {n}: bundle loader (not in farm)"));
                            } else if !decided.contains(n.as_str()) {
                                let unbundled = report
                                    .as_ref()
                                    .map(|r| r.unbundled.as_slice())
                                    .unwrap_or_default();
                                // A library that only secondary programs ask for is said with them, below.
                                let of_programs_only = !unbundled.iter().any(|u| u.lib == *n)
                                    && report.as_ref().is_some_and(|r| {
                                        r.secondary.iter().any(|s| s.libs.contains(n))
                                    });
                                if !of_programs_only {
                                    line(true, &not_available_line(n, unbundled));
                                }
                            }
                        }
                        for (program, libs) in report
                            .as_ref()
                            .map(|r| programs_not_working(r, man.origin.is_some()))
                            .unwrap_or_default()
                        {
                            println!("NOTE program {program}: will not work here; missing libraries: {} (installing them is enough: the app need not be installed again)", libs.join(", "));
                        }
                        if need.is_empty() {
                            line(true, "no dynamic dependencies (static or script)");
                        }
                        // The symbol check of the resolution: what the app and the chosen libraries need.
                        if let Some(r) = &resolution {
                            if !r.changed.is_empty() {
                                println!("NOTE libraries taken from their other copy so that every symbol is defined: {}", r.changed.join(", "));
                            }
                            let d = &r.diagnosis;
                            if d.missing.is_empty() {
                                line(true, &format!("symbols: every symbol that the app and the chosen libraries need is defined ({} files read)", d.modules));
                            } else {
                                line(false, &format!("symbols: {} needed by the app or the chosen libraries are defined by none of them ({} files read); the loader will fail if they are used", d.missing.len(), d.modules));
                                // Grouped by file: the first few files, with a few of their symbols.
                                let mut by_file: Vec<(&str, Vec<&str>)> = Vec::new();
                                for (module, sym, _) in &d.missing {
                                    match by_file.last_mut() {
                                        Some((m, v)) if *m == module.as_str() => {
                                            v.push(sym.as_str())
                                        }
                                        _ => by_file.push((module.as_str(), vec![sym.as_str()])),
                                    }
                                }
                                for (module, syms) in by_file.iter().take(8) {
                                    let shown: Vec<&str> = syms.iter().take(3).copied().collect();
                                    println!(
                                        "       {module}: {} symbols, for example {}",
                                        syms.len(),
                                        shown.join(", ")
                                    );
                                }
                                if by_file.len() > 8 {
                                    println!("       ... and {} more files", by_file.len() - 8);
                                }
                            }
                            // The files left out of the check because they cannot load here (PANPAK-FORMAT.md §7, rule 4): why the count is what it is.
                            if details && !d.unloadable.is_empty() {
                                let n = d.unloadable.len();
                                if n == 1 {
                                    println!("NOTE symbols: 1 file cannot load on this system and was left out of the check (a library it needs is not found or cannot load):");
                                } else {
                                    println!("NOTE symbols: {n} files cannot load on this system and were left out of the check (a library they need is not found or cannot load):");
                                }
                                for (file, lib, cannot) in d.unloadable.iter().take(8) {
                                    let why = if *cannot {
                                        "cannot load"
                                    } else {
                                        "is not found"
                                    };
                                    println!(
                                        "       {}: {} {why}",
                                        panpak_core::modules::escaped(file),
                                        panpak_core::modules::escaped(lib)
                                    );
                                }
                                if n > 8 {
                                    println!("       and {} more", n - 8);
                                }
                            }
                        } else {
                            println!("NOTE symbols: not checked (the app is not installed yet, so its files are not on disk)");
                        }
                        // The sides of the glibc and Wayland families, from the same resolution (PANPAK-FORMAT.md §7.7).
                        if let Some(r) = &resolution {
                            let cat = panpak_core::i18n::current();
                            let f = families::from_resolution(r, &man, &host);
                            let name: String =
                                man.app.name.chars().filter(|c| !c.is_control()).collect();
                            let wins = f.glibc.as_ref().is_some_and(|g| g.family);
                            if let Some(l) = families::doctor_line(
                                &[name].into_iter().filter(|_| wins).collect::<Vec<_>>(),
                                cat,
                            ) {
                                println!("NOTE {l}");
                            }
                            if details {
                                for l in families::lines(&f, cat) {
                                    println!("{} {l}", if wins { "    " } else { "OK  " });
                                }
                            }
                        }
                    }
                    Err(e) => line(
                        false,
                        &format!("unresolved libraries: {}", panpak_core::err_text(&e)),
                    ),
                }
                // What the background job found in the installed files of this app (6.7), when this is its installed version.
                if let Ok(store) = store_dir() {
                    let appdir = store.join("apps").join(&man.app.id);
                    let installed = panpak_core::durable::resolve_link(&appdir.join("current"))
                        .ok()
                        .and_then(|r| fs::canonicalize(r).ok())
                        == fs::canonicalize(pkg).ok();
                    if installed {
                        let bg = panpak_core::bgstate::read(&appdir);
                        if bg.damaged > 0 {
                            line(false, &format!("background verification: {} file(s) do not match the signed index, for example {}; run `panpak repair {}`", bg.damaged, bg.damaged_first, man.app.id));
                        } else if bg.last_round > 0 {
                            println!("OK   background verification: a whole round of the installed files matched the signed index (round ended {} days ago)", bgstate_age_days(bg.last_round));
                        } else {
                            println!("NOTE background verification: no whole round done yet ({} bytes read today)", bg.verified_bytes);
                        }
                    }
                }
                if let Some(o) = man.origin.as_ref() {
                    line(
                        true,
                        &format!(
                            "provenance: converted from {} (NOT verified by the author)",
                            converted_from(&man, o)
                        ),
                    );
                    line(true, &format!("original sha256: {}", o.sha256));
                    if let Some(u) = &o.update_info {
                        // An ignored text is a note, not a fault of the package (PANPAK-FORMAT.md section 3.1.15).
                        let shown = panpak_core::updinfo::shown(u);
                        if panpak_core::updinfo::parse(u).is_ok() {
                            line(true, &shown);
                        } else {
                            println!("NOTE {shown}");
                        }
                    }
                    if !o.signed_by_upstream {
                        line(true, "NOTE: signed by the converter, not upstream");
                    }
                }
            }
            Err(e) => line(
                false,
                &format!(
                    "INVALID package: {}",
                    panpak_core::render(&e, generic_code(Some("doctor")))
                ),
            ),
        }
    }
    Ok(ok)
}

/// The name of an installed app, the record of the environment of its start script and the reason in words, when that record stops the fast start of the
/// current version: a refusal of what the script did, or faults of the machine up to the limit.
fn fast_start_off(
    store: &Path,
    id: &str,
) -> Option<(String, panpak_core::envrecord::Record, String)> {
    let rec =
        panpak_core::durable::resolve_link(&store.join("apps").join(id).join("current")).ok()?;
    let o = panpak_core::record::open_verified(&rec).ok()?;
    let r = panpak_core::envrecord::read(store, &panpak_core::hex(&o.footer.root))?;
    if !r.stops_probes() {
        return None;
    }
    let name: String = o
        .manifest
        .app
        .name
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let detail = refusal_detail(&r);
    Some((name, r, detail))
}

/// The reason of a record that stops the fast start, for `doctor --details` (the texts of the app are already cut and cleaned of control characters).
fn refusal_detail(r: &panpak_core::envrecord::Record) -> String {
    if let Some(f) = &r.failed {
        return format!("the probe of the start script failed {} times in a row, the last time: {}; `panpak doctor --fix` tries again at the next start", f.count, f.last);
    }
    match r.refused.as_ref().map(|why| (why, &why.var, &why.value)) {
        Some((why, Some(k), Some(v))) => format!(
            "the start script was not recorded: {} ({k} = {v})",
            why.reason
        ),
        Some((why, _, _)) => format!("the start script was not recorded: {}", why.reason),
        None => String::new(),
    }
}

fn bgstate_age_days(t: u64) -> u64 {
    panpak_core::bgstate::now().saturating_sub(t) / panpak_core::bgstate::DAY
}

fn abi_features(abi: landlock::ABI) -> &'static str {
    match abi {
        landlock::ABI::V1 => "basic fs",
        landlock::ABI::V2 => "fs + cross-directory link/rename",
        landlock::ABI::V3 => "fs + truncate",
        landlock::ABI::V4 => "fs + TCP network",
        landlock::ABI::V5 => "fs + network + ioctl",
        _ => "fs + network + ioctl + signal/abstract-socket scope (+Unix paths if V9 supported)",
    }
}

fn humansize(n: u64) -> String {
    const U: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u + 1 < U.len() {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", U[u])
}

fn disk_free(p: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::mem::zeroed;
    let c = CString::new(p.as_os_str().as_encoded_bytes()).ok()?;
    unsafe {
        let mut st: libc::statvfs = zeroed();
        if libc::statvfs(c.as_ptr(), &mut st) != 0 {
            return None;
        }
        st.f_bavail.checked_mul(st.f_frsize as u64)
    }
}

/// Make the `icon-theme.cache` of every icon theme of the payload (`share/icons/<theme>/`, anywhere below the root, as `icon_theme_notes` finds them) that has icons and
/// no cache. A link to a file of the same theme counts as that file, as it does for the tool. A theme that the validator of GTK refuses is left alone (the note says so).
fn add_icon_caches(tree: &mut dyn files::Files, payload: &mut Vec<PayloadEntry>) {
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    let mut themes: BTreeMap<PathBuf, ()> = BTreeMap::new();
    let mut cached: BTreeSet<PathBuf> = BTreeSet::new();
    for p in payload.iter() {
        let parts: Vec<&std::ffi::OsStr> = p.entry.path.iter().collect();
        let Some(i) = parts
            .windows(2)
            .position(|w| w[0] == "share" && w[1] == "icons")
        else {
            continue;
        };
        if parts.len() < i + 4 {
            continue;
        }
        let theme: PathBuf = parts[..i + 3].iter().collect();
        if parts.len() == i + 4 && parts[i + 3] == "icon-theme.cache" {
            cached.insert(theme.clone());
        }
        themes.insert(theme, ());
    }
    let index: HashMap<&Path, usize> = payload
        .iter()
        .enumerate()
        .map(|(i, p)| (p.entry.path.as_path(), i))
        .collect();
    let resolve = |from: &Path, target: &Path| -> Option<PathBuf> {
        let mut out: Vec<std::ffi::OsString> =
            from.parent()?.iter().map(|c| c.to_os_string()).collect();
        for c in target.components() {
            match c {
                std::path::Component::Normal(n) => out.push(n.to_os_string()),
                std::path::Component::ParentDir => {
                    out.pop()?;
                }
                _ => return None,
            }
        }
        Some(out.iter().collect())
    };
    let mut new: Vec<PayloadEntry> = Vec::new();
    for theme in themes.keys().filter(|t| !cached.contains(*t)) {
        let mut files: Vec<String> = Vec::new();
        for p in payload.iter().filter(|p| p.entry.path.starts_with(theme)) {
            let is_file = match &p.entry.kind {
                Kind::File { .. } => true,
                Kind::Link(t) => {
                    // A link is a file of the theme when, followed within the payload, it ends at a file.
                    let mut cur = p.entry.path.clone();
                    let mut target = t.clone();
                    let mut ok = false;
                    for _ in 0..8 {
                        let Some(next) = resolve(&cur, Path::new(&target)) else {
                            break;
                        };
                        match index.get(next.as_path()).map(|&i| &payload[i].entry.kind) {
                            Some(Kind::File { .. }) => {
                                ok = true;
                                break;
                            }
                            Some(Kind::Link(t2)) => {
                                cur = next;
                                target = t2.clone();
                            }
                            _ => break,
                        }
                    }
                    ok
                }
                Kind::Dir => false,
            };
            if let (true, Ok(rel)) = (is_file, p.entry.path.strip_prefix(theme)) {
                if let Some(s) = rel.to_str() {
                    files.push(s.to_string());
                }
            }
        }
        let mut read = |rel: &str| -> Option<Vec<u8>> {
            let &i = index.get(theme.join(rel).as_path())?;
            let p = &payload[i];
            payload_bytes(tree, p).ok().flatten()
        };
        match panpak_core::iconcache::build_from_files_with(&files, &mut read) {
            Ok(bytes) if !bytes.is_empty() => new.push(PayloadEntry {
                entry: Entry {
                    path: theme.join("icon-theme.cache"),
                    mode: 0o644,
                    kind: Kind::File { chunks: Vec::new() },
                    info: Default::default(),
                },
                in_tree: false,
                embedded: None,
                data: Some(bytes),
            }),
            Ok(_) => {}
            Err(e) => eprintln!(
                "panpak: note: no icon-theme.cache for {}: {e:#}",
                theme.display()
            ),
        }
    }
    if !new.is_empty() {
        payload.extend(new);
        payload.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
    }
}

/// The icon themes of a tree (`share/icons/<theme>/` with icons below) that have no `icon-theme.cache`. Qt that finds such a folder looks each icon up
/// file by file (measured: 49,000 failed lookups at the start of qBittorrent, 0.1 s); `gtk-update-icon-cache -f -t -i <theme>` makes the cache.
fn icon_theme_notes<'a>(paths: impl Iterator<Item = &'a Path>) -> Vec<String> {
    use std::collections::BTreeSet;
    let (mut with_icons, mut with_cache): (BTreeSet<String>, BTreeSet<String>) =
        (BTreeSet::new(), BTreeSet::new());
    for p in paths {
        let parts: Vec<&str> = p.iter().filter_map(|c| c.to_str()).collect();
        let Some(i) = parts.windows(2).position(|w| w == ["share", "icons"]) else {
            continue;
        };
        let (Some(theme), rest) = (parts.get(i + 2), parts.get(i + 3..).unwrap_or(&[])) else {
            continue;
        };
        let key = parts[..i + 3].join("/");
        if rest == ["icon-theme.cache"] {
            with_cache.insert(key);
        } else if rest.len() >= 2 && !theme.is_empty() {
            with_icons.insert(key);
        }
    }
    with_icons
        .difference(&with_cache)
        .map(|t| format!("the icon theme folder {t} has no icon-theme.cache: Qt will look up each icon file by file at the start (tens of thousands of failed lookups, about 0.1 s); make it with `gtk-update-icon-cache -f -t -i {t}`"))
        .collect()
}

/// A note for the author of a GTK or Qt app that asks for a user folder with `rw`: the file dialog of the desktop (step 11) gives the app the files and
/// folders the user chooses, so the folder may not be needed. `None` when the app asks for none, or has neither toolkit.
fn file_dialog_note<'a>(
    paths: impl Iterator<Item = &'a Path>,
    perms: Option<&panpak_core::Permissions>,
) -> Option<String> {
    let folders: Vec<&str> = perms?
        .xdg_dirs
        .as_deref()?
        .iter()
        .filter(|d| d.access == "rw")
        .map(|d| d.name.as_str())
        .collect();
    if folders.is_empty() {
        return None;
    }
    let toolkit = paths.into_iter().any(|p| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        n.starts_with("libgtk-4.so")
            || n.starts_with("libgtk-3.so")
            || n.starts_with("libQt6Core.so")
            || n.starts_with("libQt5Core.so")
    });
    toolkit.then(|| format!("the file dialog of the desktop can give this app the files the user chooses; consider removing xdg_dirs = [{}] unless the app reads the folder on its own (indexer, project folder, file manager)", folders.join(", ")))
}

/// What a Qt tree lacks of the plugins that Qt finds only by loading them. Empty for a tree without Qt, and for a Qt tree that has them.
/// - The platform theme `xdgdesktopportal`: the runtime sets `QT_QPA_PLATFORMTHEME=xdgdesktopportal` when the app has the filtered
///   session bus; without the plugin Qt falls back to no theme: the portal's dark mode is ignored and the file dialogs of Qt are not the portal's.
/// - With `libQt5Svg`/`libQt6Svg` in the tree: the SVG image format and icon engine plugins, or icons drawn from SVG (a tray icon) are empty.
fn qt_plugin_notes<'a>(paths: impl Iterator<Item = &'a Path>) -> Vec<String> {
    let (mut qt, mut svg_lib, mut theme, mut svg_fmt, mut svg_icon) =
        (false, false, false, false, false);
    for p in paths {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let dir = p
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .unwrap_or("");
        qt |= name.starts_with("libQt6Core.so") || name.starts_with("libQt5Core.so");
        svg_lib |= name.starts_with("libQt6Svg.so") || name.starts_with("libQt5Svg.so");
        theme |= dir == "platformthemes" && name.starts_with("libqxdgdesktopportal");
        svg_fmt |= dir == "imageformats" && name.starts_with("libqsvg.so");
        svg_icon |= dir == "iconengines" && name.starts_with("libqsvgicon.so");
    }
    let mut out = Vec::new();
    if qt && !theme {
        out.push("a Qt app without the platform theme plugin platformthemes/libqxdgdesktopportal.so: the desktop's dark mode will not be followed and Qt's file dialogs will not use the portal (add the plugin to the tree)".to_string());
    }
    if qt && svg_lib && !(svg_fmt && svg_icon) {
        out.push("a Qt app with libQt6Svg but without imageformats/libqsvg.so and iconengines/libqsvgicon.so: icons drawn from SVG (for example a tray icon) will be empty (add the plugins to the tree)".to_string());
    }
    out
}

/// The numbers of a glibc version as `ldd --version` prints it (`2.39`, `2.39-0ubuntu8`).
/// Raw bytes of new chunks that are gathered before they are compressed together.
const BATCH_BYTES: usize = 32 << 20;

/// The value of `--level`: a zstd level that the compressor accepts.
fn parse_level(v: Option<&String>) -> Result<i32> {
    let v = v.ok_or_else(|| coded(ErrorCode::E5002, "--level <1 to 22>"))?;
    match v.parse::<i32>() {
        Ok(l) if (1..=22).contains(&l) => Ok(l),
        _ => bail_code!(
            ErrorCode::E5002,
            "--level must be a number from 1 to 22, not {v:?}"
        ),
    }
}

/// What one compression thread holds at a level, in bytes: its zstd context and the batch share (measured: 16 threads peaked at 0.56 GiB at level 3, 0.7 at 9, 1.15 at 12, 1.5 at 15 and 1.8 at 19,
/// all with the memory of the rest of the program in it). The numbers are a little above the measures.
fn thread_cost(level: i32) -> u64 {
    match level {
        ..=9 => 48 << 20,
        10..=15 => 112 << 20,
        16..=19 => 144 << 20,
        // Levels 20 to 22 use a window of 2^27 and larger tables: `zstd --ultra -22` on 40 MB peaked at 738 MiB, at level 19 at 158 MiB (2026-11-24).
        _ => 768 << 20,
    }
}

/// How many threads compress: all the cores, fewer when the memory that is free does not hold a context for each (a person who publishes from a small machine must not end without memory).
/// Half a GiB is left for the rest of the program and the system; at least one thread works.
fn compression_threads(cores: usize, level: i32, available: Option<u64>) -> usize {
    let Some(avail) = available else { return cores };
    let room = avail.saturating_sub(512 << 20);
    ((room / thread_cost(level)) as usize).clamp(1, cores)
}

fn available_memory() -> Option<u64> {
    panpak_core::patch::available_memory()
}

/// One zstd context per thread; a batch of chunks is split between the threads and written in the order of the chunks.
struct ChunkCompressor {
    encoders: Vec<panpak_core::ChunkEncoder>,
}

impl ChunkCompressor {
    fn new(level: i32) -> Result<Self> {
        let cores = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(32);
        let n = compression_threads(cores, level, available_memory());
        let encoders = (0..n)
            .map(|_| panpak_core::ChunkEncoder::new(level))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { encoders })
    }

    /// Compress `batch` and write the frames in order; the chunks of the batch are the last ones of `chunks`.
    fn flush(
        &mut self,
        batch: &mut Vec<Vec<u8>>,
        chunks: &mut [Chunk],
        out: &mut impl Write,
        off: &mut u64,
    ) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let first = chunks.len() - batch.len();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let frames: Vec<Vec<(usize, Vec<u8>)>> = std::thread::scope(|sc| {
            let work: &[Vec<u8>] = batch;
            let handles: Vec<_> = self
                .encoders
                .iter_mut()
                .map(|enc| {
                    let next = &next;
                    sc.spawn(move || -> Result<Vec<(usize, Vec<u8>)>> {
                        let mut done = Vec::new();
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= work.len() {
                                return Ok(done);
                            }
                            done.push((i, enc.encode(&work[i])?.to_vec()));
                        }
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .map_err(|_| anyhow::anyhow!("a compression thread panicked"))
                        .and_then(|r| r)
                })
                .collect::<Result<Vec<_>>>()
        })?;
        let mut ordered: Vec<Option<Vec<u8>>> = vec![None; batch.len()];
        for (i, f) in frames.into_iter().flatten() {
            ordered[i] = Some(f);
        }
        for (k, frame) in ordered.into_iter().enumerate() {
            let frame = frame.context("a chunk was not compressed")?;
            out.write_all(&frame)?;
            chunks[first + k].off = *off;
            chunks[first + k].comp = frame.len() as u32;
            *off += frame.len() as u64;
        }
        batch.clear();
        Ok(())
    }

    /// One block (the index), compressed by the first context.
    fn encode_one(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        Ok(self.encoders[0].encode(data)?.to_vec())
    }
}

fn glibc_numbers(text: &str) -> Option<Vec<u32>> {
    let head: String = text
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let nums: Option<Vec<u32>> = head
        .trim_matches('.')
        .split('.')
        .map(|p| p.parse::<u32>().ok())
        .collect();
    nums.filter(|n| n.len() >= 2)
}

/// How many programs of the tree with this root look for their loader under `/t` (PANPAK-FORMAT.md §7.4), when that tree is complete in the
/// store; 0 when it is not there (a package not installed yet: its programs are counted by the warning after the install).
fn under_t_in_store(root: &[u8; 32], raw_index: &[u8]) -> usize {
    let Ok(store) = store_dir() else { return 0 };
    let tree = store.join("trees").join(panpak_core::hex(root));
    if !tree.join(".complete").exists() {
        return 0;
    }
    panpak_core::parse_index(raw_index)
        .map(|(_, entries)| panpak_core::interp::programs_in_tree(&tree, &entries))
        .unwrap_or(0)
}

/// The same, counted only where the isolated view does not work: in the view `/t` is there, and the count does not matter.
fn under_t_without_view(root: &[u8; 32], raw_index: &[u8]) -> usize {
    if panpak_core::view_status().usable() {
        return 0;
    }
    under_t_in_store(root, raw_index)
}

/// A package that does not start without the isolated view (`outside::starts_without_view`: every package that is not converted from an
/// AppImage, and a converted one with a sandbox of its own or with programs that look for their loader under `/t`) starts only in the view
/// (PANPAK-FORMAT.md §7.4, §7.9, §9.2): when the view does not work, `install` and `update` say so after they succeeded, in a warning and not a
/// refusal.
fn warn_if_built_without_view(man: &panpak_core::Manifest, root: &[u8; 32], raw_index: &[u8]) {
    use panpak_core::{i18n, messages as m};
    if !panpak_core::view_status().usable()
        && !panpak_core::outside::starts_without_view(man, under_t_in_store(root, raw_index))
    {
        eprintln!(
            "panpak: WARNING: {}",
            i18n::fill(
                &i18n::tr(m::BUILT_NEEDS_VIEW),
                &[("app", man.app.name.clone())]
            )
        );
    }
}

/// What `[host]` of the package needs and this system lacks. Refuses (with every missing item, what is there and what to do) unless `force` (`--force-host`, or an
/// app that was installed that way): then it only says so. Returns whether the system lacks something (so that `install` records the forced install).
fn check_host(man: &panpak_core::Manifest, force: bool) -> Result<bool> {
    use panpak_core::{host, i18n, messages as m};
    let Some(h) = &man.host else { return Ok(false) };
    // Only what is a property of the machine: the display and the portals belong to the session, and an install over ssh, from a script or in the build of an image
    // has none (the start looks at them).
    let list = host::unmet(h, &host::Facts::detect(), host::Scope::Machine);
    let app = format!("{} {}", man.app.name, panpak_core::version_label(man));
    if !list.is_empty() && !force {
        return Err(host::refusal(&app, &list, false));
    }
    if list.is_empty() {
        return Ok(false);
    }
    eprintln!(
        "panpak: WARNING: {}",
        i18n::fill(&i18n::tr(m::HOST_FORCED_WARNING), &[("app", app)])
    );
    for u in &list {
        eprintln!("  - {}", u.line());
    }
    Ok(true)
}

/// The lines of `doctor` for a manifest: what the machine lacks is a failure; what the current session lacks is a note (the app needs it when it starts, and the
/// next session may have it).
fn host_report(
    man: &panpak_core::Manifest,
    forced: bool,
    facts: &panpak_core::host::Facts,
    line: &mut dyn FnMut(bool, &str),
) {
    use panpak_core::{host, i18n, messages as m};
    let Some(h) = &man.host else { return };
    for u in host::unmet(h, facts, host::Scope::All) {
        if u.is_session() {
            let (id, vals) = if u.key == "bus" {
                (
                    m::HOST_BUS_START_NOTE,
                    [("app", man.app.name.clone()), ("line", u.line())],
                )
            } else {
                (
                    m::HOST_SESSION_NOTE,
                    [("app", man.app.name.clone()), ("line", u.line())],
                )
            };
            let l = i18n::fill(&i18n::tr(id), &vals);
            println!("NOTE {l}");
        } else {
            let note = if forced {
                format!(" {}", i18n::tr(m::HOST_FORCED_NOTE))
            } else {
                String::new()
            };
            line(
                false,
                &format!("{} ({}): {}{note}", man.app.name, man.app.id, u.line()),
            );
        }
    }
}

/// Generic code for errors that carry no specific one, by subcommand.
fn generic_code(sub: Option<&str>) -> ErrorCode {
    match sub {
        Some("pack" | "convert" | "dump-index" | "dump-manifest" | "dbus-rules") => {
            ErrorCode::E0000
        }
        Some("keygen" | "release" | "install-runtime") => ErrorCode::E1000,
        Some("init" | "build") => ErrorCode::E6000,
        Some(
            "install"
            | "rollback"
            | "repair"
            | "verify"
            | "apply"
            | "gc"
            | "open"
            | "doctor"
            | "desktop-integration"
            | "data"
            | "list"
            | "remove"
            | "ask-remove"
            | "inspect"
            | "permissions"
            | "hide"
            | "show",
        ) => ErrorCode::E2000,
        Some("update" | "check") => ErrorCode::E4000,
        _ => ErrorCode::E5000,
    }
}

fn main() {
    if let Some(bad) = std::env::args_os().find(|a| a.to_str().is_none()) {
        let e = coded(
            ErrorCode::E5001,
            format!("an argument is not valid UTF-8: {}", bad.to_string_lossy()),
        );
        if std::env::args_os().any(|a| a == "--json" || a == "--json=1") {
            json::print_error(&e, ErrorCode::E5001);
        }
        eprintln!("{}", panpak_core::render(&e, ErrorCode::E5001));
        std::process::exit(1);
    }
    let sub = std::env::args().nth(1);
    // A check for developers, not in the help: it reads a package file and the copy of another system, and neither the store nor the configuration.
    if sub.as_deref() == Some("floor-check") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(floorcheck::main(&args));
    }
    let done = real_main();
    // Ended by a signal: what the command was writing is being taken away, and its error is not one to print.
    outfile::interrupt::wait_if_asked();
    // Whatever the command changed of the key or of the floor of an app is written beside its data too, and an app from before these files gets its own. Apart from
    // the result of the command, which it never changes.
    if may_update_store(&std::env::args().collect::<Vec<_>>()) {
        if let Some(store) = store_dir()
            .ok()
            .filter(|s| panpak_core::writable::refuse_sudo(s).is_ok())
        {
            for id in protected::installed_ids() {
                if panpak_core::owners::needs_sync(&store, &id) {
                    panpak_core::owners::sync_quietly(&store, &id);
                }
            }
        }
    }
    if let Err(mut e) = done {
        if let (true, Ok(store)) = (
            may_update_store(&std::env::args().collect::<Vec<_>>()),
            store_dir(),
        ) {
            e = panpak_core::writable::explain(&store, e);
        }
        // The document first: writing the text for people may fail (nobody reads standard error).
        if json::asked() {
            // Text mode calls every trouble of an update one of the network; a front end would offer to try again.
            let generic = match generic_code(sub.as_deref()) {
                ErrorCode::E4000 => ErrorCode::E2000,
                g => g,
            };
            json::print_error(&e, generic);
            if e.is::<json::Cancelled>() {
                return;
            }
        }
        if panpak_core::ran_out_of_space(&e) {
            eprintln!("out of space: free disk space and retry");
        }
        eprintln!("{}", panpak_core::render(&e, generic_code(sub.as_deref())));
        std::process::exit(1);
    }
}

/// Whether this command may run as root in the home of another account (`writable::refuse_sudo`). Those that only say something may. Those of an author, which write where they are told, may when
/// nobody typed `sudo`, as in a container. Every other one may not, and neither may a command that is added later.
fn left_to_root(command: Option<&str>) -> bool {
    let says = matches!(
        command,
        None | Some(
            "help" | "--version" | "version" | "--build-epoch" | "licenses" | "sbom" | "dbus-rules"
        )
    );
    let of_an_author = matches!(
        command,
        Some(
            "init"
                | "build"
                | "pack"
                | "convert"
                | "resign"
                | "release"
                | "dump-index"
                | "dump-manifest"
        )
    );
    says || (of_an_author && std::env::var_os("SUDO_UID").is_none())
}

/// The commands that change the installation (the apps, the store, the menu, the configuration): only they bring a newer panpak (and its runtime) into
/// the store. Every other command does not: those that only read, those of an author (`pack`, `convert`, `build`, `resign`, `release`, `init`,
/// `key`, `keygen`), the ones that the stub starts with the copy in the store, and a command that is not known. A command added later does not either,
/// until it is named here.
fn may_update_store(args: &[String]) -> bool {
    let has = |flag: &str| args.iter().skip(2).any(|a| a == flag);
    match args.get(1).map(String::as_str) {
        Some(
            "install"
            | "update"
            | "apply"
            | "rollback"
            | "repair"
            | "remove"
            | "ask-remove"
            | "hide"
            | "show"
            | "open"
            | "install-runtime"
            | "desktop-integration"
            | "keep-previous"
            | "allow-internet"
            | "allow-unsafe-versions"
            | "allow-own-programs"
            | "protected-action"
            | "background",
        ) => true,
        Some("doctor") => has("--fix"),
        Some("gc") => !has("--dry-run"),
        Some("data") => matches!(args.get(2).map(String::as_str), Some("clear" | "unlock")),
        Some("config") => args.get(2).map(String::as_str) == Some("set"),
        _ => false,
    }
}

fn real_main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().collect();
    phrase::refuse_words(&args)?;
    json::prepare(&mut args)?;
    // Help does nothing else: before anything is read from or written to the store, the configuration or the home (`convert --help` used to make the personal key).
    let is_help = |a: Option<&String>| matches!(a.map(String::as_str), Some("--help" | "-h"));
    if (args.len() == 2 && (is_help(args.get(1)) || args[1] == "help"))
        || (args.len() >= 3 && !args[1].starts_with('-') && is_help(args.get(2)))
    {
        println!("{}", usage());
        return Ok(());
    }
    // The commands that open the store bring the launchers and entries of a copied store to it. Not the end-of-run jobs, nor the start-time apply.
    let opens_store = matches!(
        args.get(1).map(String::as_str),
        Some(
            "list"
                | "doctor"
                | "update"
                | "rollback"
                | "repair"
                | "verify"
                | "remove"
                | "open"
                | "permissions"
                | "data"
                | "gc"
                | "config"
                | "install"
                | "inspect"
                | "hide"
                | "show"
        )
    ) || (args.get(1).map(String::as_str) == Some("apply")
        && !args.iter().any(|a| a == "--at-start"));
    // Only a command that changes the installation brings a newer panpak into the store (`may_update_store`): a build from a test folder, run to read
    // or to make a package, must not replace the copy and the runtime of the person's installation.
    // `build.sh` asks for it on purpose (PANPAK_REFRESH_STORE=1 with `config`) after a build from the sources.
    let asked = std::env::var_os("PANPAK_REFRESH_STORE").is_some_and(|v| v == "1");
    if asked || !left_to_root(args.get(1).map(String::as_str)) {
        panpak_core::writable::refuse_sudo(&store_dir()?)?;
    }
    // An install that cannot write where it has to stops here, before the first change.
    if args.get(1).map(String::as_str) == Some("install") {
        panpak_core::writable::check_install(&store_dir()?)?;
    }
    if !matches!(
        args.get(1).map(String::as_str),
        Some("--version" | "--build-epoch")
    ) && (asked || may_update_store(&args))
    {
        refresh_store_copy();
    }
    if opens_store {
        reconcile_integration(!asked && !may_update_store(&args));
    }
    match args.get(1).map(|s| s.as_str()) {
        Some("--version") if args.len() == 2 => {
            println!("panpak {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("version") => match &args[2..] {
            [a] if a == "--json" => json::cmd_version(),
            _ => bail_code!(ErrorCode::E5001, "version --json (for people: panpak --version)"),
        },
        Some("--build-epoch") if args.len() == 2 => {
            // Seconds since 1970 of this build's code, or nothing when the build did not know it.
            if let Some(e) = build_epoch() {
                println!("{e}");
            }
            Ok(())
        }
        Some("keygen") => match (args.get(2).map(|s| s.as_str()), args.get(3), args.len()) {
            (Some("-o"), Some(f), 4) => cmd_key_new(Path::new(f)),
            _ => bail_code!(ErrorCode::E5002, "keygen -o <secret-file> (the same as `key new -o <secret-file>`; the secret is never printed)\n{usage}", usage = usage()),
        },
        Some("key") => match (args.get(2).map(|s| s.as_str()), args.get(3).map(|s| s.as_str()), args.get(4), args.len()) {
            (Some("new"), None, _, 3) => {
                let path = default_secret_path()?;
                let dir = path.parent().context("key folder")?;
                fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
                cmd_key_new(&path)
            }
            (Some("new"), Some("-o"), Some(f), 5) => cmd_key_new(Path::new(f)),
            _ => bail_code!(ErrorCode::E5002, "key new [-o <secret-file>] (without -o: ~/.config/panpak/secret.key)\n{usage}", usage = usage()),
        },
        Some("pack") => {
            let dir = args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "pack <folder>"))?;
            let mut stub = None;
            let mut secret_file = None;
            let mut change = Change::default();
            let (mut recovery, mut sign_command, mut public_key) = (None::<String>, None::<String>, None::<String>);
            let mut previous: Option<String> = None;
            let mut level = ZSTD_LEVEL;
            let mut out = None;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "--stub" => {
                        stub = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--stub <file>"))?.as_str());
                        i += 2;
                    }
                    "--secret-file" => {
                        secret_file = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--secret-file <f>"))?.clone());
                        i += 2;
                    }
                    "--rotate-from-file" => {
                        change.file = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--rotate-from-file <f>"))?.clone());
                        i += 2;
                    }
                    "--rotate-from-command" => {
                        change.command = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--rotate-from-command <command>"))?.clone());
                        i += 2;
                    }
                    "--rotate-from-key" => {
                        change.key = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--rotate-from-key ed25519:<hex>"))?.clone());
                        i += 2;
                    }
                    "--recover" | "--recover-with" if change.recover.is_some() => {
                        bail_code!(ErrorCode::E5002, "--recover and --recover-with are two ways to give the 24 words: give one, once");
                    }
                    "--recover" => {
                        change.recover = Some(Recover::Terminal);
                        i += 1;
                    }
                    "--recover-with" => {
                        change.recover = Some(Recover::File(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--recover-with <file with the 24 words> (or --recover, which asks for them)"))?.clone()));
                        i += 2;
                    }
                    "--recovery" => {
                        recovery = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--recovery blake3:<hash>"))?.clone());
                        i += 2;
                    }
                    "--sign-command" => {
                        sign_command = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--sign-command <command>"))?.clone());
                        i += 2;
                    }
                    "--public-key" => {
                        public_key = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--public-key ed25519:<hex>"))?.clone());
                        i += 2;
                    }
                    "--previous" => {
                        previous = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--previous <package>"))?.clone());
                        i += 2;
                    }
                    "--level" => {
                        level = parse_level(args.get(i + 1))?;
                        i += 2;
                    }
                    "-o" => {
                        out = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "-o <out>"))?.as_str());
                        i += 2;
                    }
                    // Not repeated: after --recover it may be a mistyped word.
                    x if !x.starts_with('-') => bail_code!(ErrorCode::E5001, "an argument that is not an option after the folder\n{usage}", usage = usage()),
                    x => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                }
            }
            let out_p = out.map(PathBuf::from);
            if matches!(change.recover, Some(Recover::Terminal)) {
                // What can be told before is told before, not after 24 words.
                let s = stub.ok_or_else(|| coded(ErrorCode::E5002, "missing --stub"))?;
                for f in [Path::new(dir).join("panpak.toml"), PathBuf::from(s)] {
                    ensure_code!(f.is_file(), ErrorCode::E5001, "{} is not there", f.display());
                }
            }
            let (secret, trust) = match sign_command {
                Some(cmd) => {
                    ensure_code!(secret_file.is_none(), ErrorCode::E5002, "--sign-command signs with the key of the command: no --secret-file with it\n{usage}", usage = usage());
                    let public = public_key.clone().ok_or_else(|| coded(ErrorCode::E5002, "--sign-command needs --public-key ed25519:<the key the command signs with>"))?;
                    let recovery = recovery.clone().ok_or_else(|| coded(ErrorCode::E5002, "--sign-command needs --recovery blake3:<the commitment of your recovery key> (it is in the file `<secret key>.recovery` that `panpak key new` made)"))?;
                    panpak_core::trust::parse_commitment(&recovery).map_err(|e| coded(ErrorCode::E5002, format!("--recovery: {e}")))?;
                    (String::new(), TrustArgs { recovery, recovery_given: true, command: Some((cmd, public)), ..change.args()? })
                }
                None => {
                    ensure_code!(public_key.is_none(), ErrorCode::E5002, "--public-key is for --sign-command\n{usage}", usage = usage());
                    let (secret, path) = load_personal_secret(secret_file.as_deref())?;
                    let trust = trust_args(&path, recovery.as_deref(), change)?;
                    (secret, trust)
                }
            };
            cmd_pack(Path::new(dir), Path::new(stub.ok_or_else(|| coded(ErrorCode::E5002, "missing --stub"))?), &secret, &trust, out_p.as_deref(), Vec::new(), previous.as_deref().map_or(Previous::None, |p| Previous::File(Path::new(p))), level, false)?;
            Ok(())
        }
        Some("install-runtime") => {
            // The file may come before or after the flags.
            let mut src: Option<&String> = None;
            let mut key = None;
            let mut allow_unsigned = false;
            let mut allow_downgrade = false;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--release-key" => {
                        key = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--release-key <ed25519:...>"))?.clone());
                        i += 2;
                    }
                    "--allow-unsigned" => {
                        allow_unsigned = true;
                        i += 1;
                    }
                    "--allow-downgrade" => {
                        allow_downgrade = true;
                        i += 1;
                    }
                    "--yes" => {
                        i += 1; // Accepted for compatibility (no prompt here).
                    }
                    x if x.starts_with("--") => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    _ if src.is_none() => {
                        src = Some(&args[i]);
                        i += 1;
                    }
                    _ => bail_code!(ErrorCode::E5002, "install-runtime takes one file"),
                }
            }
            let src = src.ok_or_else(|| coded(ErrorCode::E5002, "install-runtime <file> (a stub or a release .tar.gz, not a folder)"))?;
            cmd_install_runtime(
                Path::new(src),
                key.as_deref(),
                allow_unsigned,
                allow_downgrade,
            )?;
            Ok(())
        }
        Some("release") => {
            let mut version = None;
            let mut secret_file = None;
            let mut target = None;
            let mut outdir = None;
            let mut official = false;
            let mut app = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--official" => { official = true; i += 1; }
                    "--app-package" => { app = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--app-package <package of the Panpak app>"))?.as_str()); i += 2; }
                    "--version" => { version = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--version <v>"))?.as_str()); i += 2; }
                    "--secret-file" => { secret_file = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--secret-file <f>"))?.clone()); i += 2; }
                    "--target" => { target = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--target <t>"))?.as_str()); i += 2; }
                    "--out-dir" => { outdir = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--out-dir <d>"))?.as_str()); i += 2; }
                    x => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                }
            }
            let outdir = outdir.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
            let secret = load_secret(secret_file.as_deref())?;
            cmd_release(version.ok_or_else(|| coded(ErrorCode::E5002, "missing --version"))?, &secret, target, &outdir, official, app.map(Path::new))?;
            Ok(())
        }
        Some("licenses") => {
            ensure_code!(args.len() <= 3, ErrorCode::E5001, "licenses [package]\n{usage}", usage = usage());
            cmd_licenses(args.get(2).map(Path::new))
        }
        Some("repair") => {
            let (mut from, mut insecure, mut timeout, mut id) = (None, false, 30u64, None);
            let mut it = args[2..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--from" => from = Some(PathBuf::from(it.next().ok_or_else(|| coded(ErrorCode::E5002, "--from needs a package"))?)),
                    "--allow-insecure-http" => insecure = true,
                    "--timeout" => timeout = it.next().and_then(|v| v.parse().ok()).ok_or_else(|| coded(ErrorCode::E5002, "--timeout needs a number of seconds"))?,
                    x if x.starts_with("--") => bail_code!(ErrorCode::E5001, "unknown option {x}"),
                    x => id = Some(x.to_string()),
                }
            }
            let id = id.ok_or_else(|| coded(ErrorCode::E5002, "repair [--from <package>] <app-id>"))?;
            cmd_repair(&id, from.as_deref(), insecure, timeout)
        }
        Some("verify") => {
            let (mut json, mut id) = (false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--json" => json = true,
                    x if x.starts_with("--") => bail_code!(ErrorCode::E5001, "unknown option {x}"),
                    x => id = Some(x.to_string()),
                }
            }
            let id = id.ok_or_else(|| coded(ErrorCode::E5002, "verify [--json] <app-id>"))?;
            cmd_verify(&id, json)
        }
        Some("rollback") => {
            if args.get(2).map(String::as_str) == Some("--ask") {
                let id = args.get(3).ok_or_else(|| coded(ErrorCode::E5002, "rollback --ask <app-id> [--reason <reason>]"))?;
                // `--reason` is given by the stub (`exit:3`, `crash`, `stopped`); a bad one is ignored, the question is asked without it.
                let reason = (args.get(4).map(String::as_str) == Some("--reason")).then(|| args.get(5)).flatten().and_then(|r| panpak_core::starts::Reason::parse(r));
                return cmd_rollback_ask(id, reason);
            }
            let id = args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "rollback <app-id>"))?;
            if json::operation() {
                return frontend::rollback(&args[2..]);
            }
            cmd_rollback(id, None)?;
            Ok(())
        }
        Some("keep-previous") => {
            let (off, id) = match (args.get(2).map(String::as_str), args.get(3)) {
                (Some("--off"), Some(id)) => (true, id),
                (Some(id), None) if id != "--off" => (false, &id.to_string()),
                _ => bail_code!(ErrorCode::E5002, "keep-previous [--off] <app-id>"),
            };
            panpak_core::validate_app_id(id)?;
            let appdir = store_dir()?.join("apps").join(id);
            ensure!(appdir.is_dir(), "{id} is not installed");
            panpak_core::starts::set_keep_previous(&appdir, !off)?;
            println!("{id}: {}", if off { "the previous version is kept only until the current one has worked (the default)" } else { "the previous version is always kept (`panpak keep-previous --off` undoes it)" });
            Ok(())
        }
        Some("open") => {
            let mut readonly = false;
            let mut rename = false;
            let mut id = None;
            let mut file = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--write" => bail_code!(ErrorCode::E5001, "--write is no longer needed: a file you open with an app can now be saved. Use --read-only to open it for reading only."),
                    "--read-only" => {
                        readonly = true;
                        i += 1;
                    }
                    "--write-rename" => {
                        rename = true;
                        i += 1;
                    }
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    _ if id.is_none() => {
                        id = Some(args[i].as_str());
                        i += 1;
                    }
                    _ if file.is_none() => {
                        file = Some(args[i].as_str());
                        i += 1;
                    }
                    x => bail_code!(ErrorCode::E5001, "unexpected argument: {x}\n{usage}", usage = usage()),
                }
            }
            ensure_code!(!(readonly && rename), ErrorCode::E5001, "--read-only and --write-rename cannot be used together.");
            cmd_open(id.ok_or_else(|| coded(ErrorCode::E5002, "open <app-id> [file]"))?, file, readonly, rename)?;
            Ok(())
        }
        Some("init") => {
            ensure_code!(args.len() <= 3, ErrorCode::E5001, "init [folder]\n{usage}", usage = usage());
            source::init::cmd_init(Path::new(args.get(2).map(String::as_str).unwrap_or(".")))
        }
        Some("build") => {
            let (mut dir, mut secret_file, mut stub, mut out, mut update_lock, mut source_file) = (None, None, None, None, false, None);
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--secret-file" => { secret_file = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--secret-file <f>"))?.clone()); i += 2; }
                    "--stub" => { stub = Some(PathBuf::from(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--stub <file>"))?)); i += 2; }
                    "-o" => { out = Some(PathBuf::from(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "-o <out>"))?)); i += 2; }
                    "--update-lock" => { update_lock = true; i += 1; }
                    // For the tests only, not in the help: the tarball of `source.url` from a local file, its SHA-256 checked as a download's.
                    "--source-file" => { source_file = Some(PathBuf::from(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--source-file <tarball>"))?)); i += 2; }
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    _ if dir.is_none() => { dir = Some(PathBuf::from(&args[i])); i += 1; }
                    x => bail_code!(ErrorCode::E5001, "unexpected argument: {x}\n{usage}", usage = usage()),
                }
            }
            let dir = dir.unwrap_or_else(|| PathBuf::from("."));
            // The arguments are checked before the personal key is made: a key is made when a package is about to be signed.
            ensure_code!(dir.is_dir(), ErrorCode::E5002, "build: {} is not a folder", dir.display());
            let (secret, secret_path) = load_personal_secret(secret_file.as_deref())?;
            let trust = trust_args(&secret_path, None, Change::default())?;
            // The stub to embed: the one given, or the runtime that comes with this program (the file panpak-stub next to it), read where it is: `build`
            // does not install it, so that a build from a test folder leaves the installation alone.
            let stub = match stub {
                Some(s) => s,
                None => own_stub_for_build()?,
            };
            source::build::cmd_build(source::build::BuildArgs { dir: &dir, secret: &secret, trust: &trust, stub: &stub, out: out.as_deref(), update_lock, source_file: source_file.as_deref() })?;
            Ok(())
        }
        Some("convert") => {
            let src = args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "convert <app.AppImage>"))?;
            let mut id = None;
            let mut stub = None;
            let mut secret_file = None;
            let mut name = None;
            let mut version = None;
            let mut entry = None;
            let mut icon = None;
            let mut perms = None;
            let mut wm_class = None;
            let mut appends: Vec<(&str, &Path)> = Vec::new();
            let mut update_url = None;
            let mut update_info = None;
            let mut previous = None;
            let mut level = ZSTD_LEVEL_CONVERT;
            let mut out = None;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "--id" => { id = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--id <reverse-dns>"))?.as_str()); i += 2; }
                    "--stub" => { stub = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--stub <file>"))?.as_str()); i += 2; }
                    "--secret-file" => { secret_file = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--secret-file <f>"))?.clone()); i += 2; }
                    "--name" => { name = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--name <n>"))?.as_str()); i += 2; }
                    "--version" => { version = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--version <v>"))?.as_str()); i += 2; }
                    "--entry" => { entry = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--entry <e>"))?.as_str()); i += 2; }
                    "--allow-missing" => bail_code!(ErrorCode::E5002, "--allow-missing is gone: `pack` works out which libraries only modules ask for (the report in .panpak/modules), and those are left out by itself; a library that a program needs and nothing provides is an error"),
                    "--icon" => { icon = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--icon <file.png|file.svg>"))?.as_str()); i += 2; }
                    "--update-url" => { update_url = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--update-url <https address>"))?.as_str()); i += 2; }
                    "--update-info" => { update_info = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--update-info <type|fields>"))?.as_str()); i += 2; }
                    "--previous" => { previous = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--previous <package>"))?.as_str()); i += 2; }
                    "--permissions" => { perms = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--permissions <file.toml>"))?.as_str()); i += 2; }
                    "--level" => { level = parse_level(args.get(i + 1))?; i += 2; }
                    "--wm-class" => { wm_class = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--wm-class <window class>"))?.as_str()); i += 2; }
                    "--append" => {
                        let v = args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--append <path in the tree>=<file>"))?.as_str();
                        let (path, file) = v.split_once('=').ok_or_else(|| coded(ErrorCode::E5002, "--append <path in the tree>=<file>"))?;
                        appends.push((path, Path::new(file)));
                        i += 2;
                    }
                    "-o" => { out = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "-o <out>"))?.as_str()); i += 2; }
                    x => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                }
            }
            // The arguments are checked before the personal key is made: a key is made when a package is about to be signed.
            let id = id.ok_or_else(|| coded(ErrorCode::E5002, "missing --id"))?;
            let stub = stub.ok_or_else(|| coded(ErrorCode::E5002, "missing --stub"))?;
            panpak_core::validate_app_id(id)?;
            ensure_code!(Path::new(src).is_file(), ErrorCode::E5002, "convert: {src} is not a file");
            ensure_code!(Path::new(stub).is_file(), ErrorCode::E5002, "convert: the stub {stub} is not a file");
            let (secret, secret_path) = load_personal_secret(secret_file.as_deref())?;
            let trust = trust_args(&secret_path, None, Change::default())?;
            cmd_convert(ConvertArgs {
                src: Path::new(src),
                id,
                stub: Path::new(stub),
                secret: &secret,
                trust: &trust,
                name_ov: name,
                version_ov: version,
                entry_ov: entry,
                icon_ov: icon.map(Path::new),
                perms_ov: perms.map(Path::new),
                wm_class_ov: wm_class,
                appends: &appends,
                update_url,
                update_info,
                previous: previous.map(Path::new),
                level,
                out: out.map(PathBuf::from).as_deref(),
            })
            .map_err(treewriter::fd_message)?;
            Ok(())
        }
        Some("desktop-integration") => match (args.get(2).map(|s| s.as_str()), args.len()) {
            (Some("install"), 3) => cmd_desktop_integration(true),
            (Some("remove"), 3) => cmd_desktop_integration(false),
            (Some("install" | "remove"), _) => bail_code!(ErrorCode::E5001, "unexpected argument\n{usage}", usage = usage()),
            (Some(x), _) => bail_code!(ErrorCode::E5001, "unknown action {x}\n{usage}", usage = usage()),
            (None, _) => bail_code!(ErrorCode::E5002, "desktop-integration install|remove"),
        },
        Some("doctor") => {
            let (mut fix, mut details, mut target) = (false, false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--fix" => fix = true,
                    "--details" => details = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x if target.is_none() => target = Some(x.to_string()),
                    _ => bail_code!(ErrorCode::E5001, "doctor takes one package or app id\n{usage}", usage = usage()),
                }
            }
            // A package file, or the id of an installed app (its record and its tree are checked).
            let pkg = target.as_ref().map(|a| {
                let given = PathBuf::from(a);
                if given.is_file() || a.contains('/') || panpak_core::validate_app_id(a).is_err() {
                    given
                } else {
                    store_dir().map(|s| s.join("apps").join(a).join("current")).unwrap_or(given)
                }
            });
            let rc = cmd_doctor(pkg.as_deref(), fix, details)?;
            if !rc {
                std::process::exit(1);
            }
            Ok(())
        }
        Some("inspect") => {
            let (mut json, mut target) = (false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--json" => json = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x if target.is_none() => target = Some(x),
                    _ => bail_code!(ErrorCode::E5001, "inspect takes one package or app id\n{usage}", usage = usage()),
                }
            }
            cmd_inspect(target.ok_or_else(|| coded(ErrorCode::E5002, "inspect [--json] <package or app id>"))?, json)
        }
        Some("permissions") => match args.get(2).map(String::as_str) {
            Some("--markdown") if args.len() == 3 => {
                print!("{}", panpak_core::permissions::markdown());
                Ok(())
            }
            None => {
                let lang = panpak_core::i18n::current();
                // The words of the levels in the language of the person: the column is as wide as the longest one.
                let width = panpak_core::permissions::ROWS.iter().map(|r| r.level.word(lang).chars().count()).max().unwrap_or(0);
                for r in panpak_core::permissions::ROWS {
                    let word = r.level.word(lang);
                    let pad = " ".repeat(width - word.chars().count());
                    println!("{:<18} {word}{pad} {}", r.id, panpak_core::i18n::tr(r.text).replace("{subject}", "..."));
                }
                Ok(())
            }
            Some(x) => bail_code!(ErrorCode::E5001, "unknown argument {x}\n{usage}", usage = usage()),
        },
        Some("icon") => match &args[2..] {
            [a, id] | [id, a] if a == "--json" => frontend::icon(id),
            _ => bail_code!(ErrorCode::E5001, "icon --json <app-id>"),
        },
        Some("sizes") => match &args[2..] {
            [a, id] | [id, a] if a == "--json" => frontend::sizes(id),
            _ => bail_code!(ErrorCode::E5001, "sizes --json <app-id>"),
        },
        // For a front end only: a person opens an app from the menu, or by its launcher.
        Some("start") => match &args[2..] {
            [a, id] | [id, a] if a == "--json" => frontend::start(id),
            _ => bail_code!(ErrorCode::E5001, "start --json <app-id>"),
        },
        Some("check") => frontend::check(&args[2..]),
        Some("ask-remove") => frontend::ask_remove(&args[2..]),
        Some("show-documents") => match &args[2..] {
            [a, id] | [id, a] if a == "--json" => frontend::show_documents(id),
            _ => bail_code!(ErrorCode::E5001, "show-documents --json <app-id>"),
        },
        Some("list") => {
            let mut json = false;
            for a in &args[2..] {
                match a.as_str() {
                    "--json" => json = true,
                    x => bail_code!(ErrorCode::E5001, "unknown argument {x}\n{usage}", usage = usage()),
                }
            }
            remove::cmd_list(json)
        }
        Some("remove") => {
            if json::operation() {
                return frontend::remove(&args[2..]);
            }
            let (mut yes, mut purge, mut ask) = (false, false, false);
            let mut ids: Vec<&str> = Vec::new();
            for a in &args[2..] {
                match a.as_str() {
                    "--yes" => yes = true,
                    "--purge-data" => purge = true,
                    "--ask" => ask = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => ids.push(x),
                }
            }
            ensure_code!(!ask || !(yes || purge), ErrorCode::E5001, "--ask goes alone: it asks in a dialog and never deletes data\n{usage}", usage = usage());
            match ids.as_slice() {
                [id] if ask => remove::cmd_remove_ask(id),
                [id] => remove::cmd_remove(id, purge, yes),
                _ => bail_code!(ErrorCode::E5002, "remove [--purge-data] [--yes] <app-id>\n{usage}", usage = usage()),
            }
        }
        Some("data") => {
            let mut opt = DataOptions::default();
            let mut words: Vec<&str> = Vec::new();
            let mut rest = args[2..].iter();
            while let Some(a) = rest.next() {
                match a.as_str() {
                    "--yes" => opt.yes = true,
                    "--unknown-owner" => opt.unknown_owner = true,
                    "--space" => opt.space = Some(rest.next().ok_or_else(|| coded(ErrorCode::E5002, "--space <name>"))?),
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => words.push(x),
                }
            }
            let clear = matches!(words.as_slice(), ["clear", _]);
            ensure_code!(clear || !(opt.yes || opt.unknown_owner), ErrorCode::E5001, "--yes and --unknown-owner only go with `data clear`");
            match words.as_slice() {
                [action @ ("path" | "clear"), id] => cmd_data(action, id, &opt),
                ["unlock", id] => {
                    let gone = data_space(&store_dir()?, id, opt.space).and_then(|s| panpak_core::stalelocks::unlock_app(&s)).map_err(|e| panpak_core::coded(panpak_core::code_of(&e, ErrorCode::E2000), format!("{e:#}")))?;
                    for g in &gone {
                        println!("removed {}", g.display());
                    }
                    println!("{} stale lock file(s) removed", gone.len());
                    Ok(())
                }
                [] | ["path" | "clear" | "unlock"] => bail_code!(ErrorCode::E5002, "data <app-id> | data path <app-id> | data clear [--yes] [--unknown-owner] <app-id> | data unlock <app-id>   (--space <name>: one of several)"),
                [id] if opt.space.is_none() => cmd_data_list(id),
                _ => bail_code!(ErrorCode::E5001, "unexpected argument\n{usage}", usage = usage()),
            }
        }
        // Started by the stub (never by a person): the question about data of nobody, before a package file starts by itself.
        Some("data-choice") => {
            let pkg = args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "data-choice <package>"))?;
            let status = cmd_data_choice(Path::new(pkg))?;
            std::process::exit(status);
        }
        // Started by the stub, detached: a notification with these words.
        Some("tell") => {
            let (Some(title), Some(text)) = (args.get(2), args.get(3)) else {
                bail_code!(ErrorCode::E5002, "tell <title> <text>")
            };
            dialog::notice(title, text, text, None, std::time::Duration::from_secs(1));
            Ok(())
        }
        Some("update") => {
            if json::operation() {
                return frontend::update(&args[2..]);
            }
            let mut yes = false;
            let mut accept_new = false;
            let mut allow = false;
            let mut force_host = false;
            let mut switch_channel = false;
            let mut stage = false;
            let mut insecure = false;
            let mut timeout = 30u64;
            let mut id = None;
            let mut all = false;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--yes" => {
                        yes = true;
                        i += 1;
                    }
                    "--accept-new-permissions" => {
                        accept_new = true;
                        i += 1;
                    }
                    "--allow-downgrade" => {
                        allow = true;
                        i += 1;
                    }
                    "--force-host" => {
                        force_host = true;
                        i += 1;
                    }
                    "--switch-channel" => {
                        switch_channel = true;
                        i += 1;
                    }
                    "--stage" => {
                        stage = true;
                        i += 1;
                    }
                    "--all" => {
                        all = true;
                        i += 1;
                    }
                    "--offline" => {
                        DOMAIN_OFFLINE.store(true, std::sync::atomic::Ordering::Relaxed);
                        i += 1;
                    }
                    "--despite-domain-mismatch" => {
                        DOMAIN_DESPITE.store(true, std::sync::atomic::Ordering::Relaxed);
                        i += 1;
                    }
                    "--allow-insecure-http" => {
                        insecure = true;
                        i += 1;
                    }
                    "--timeout" => {
                        timeout = args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--timeout <seconds>"))?.parse().map_err(|_| coded(ErrorCode::E5001, "non-numeric --timeout"))?;
                        ensure_code!((1..=300).contains(&timeout), ErrorCode::E5001, "--timeout must be between 1 and 300");
                        i += 2;
                    }
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    _ => {
                        id = Some(args[i].as_str());
                        i += 1;
                    }
                }
            }
            let allow = panpak_core::release::Allow { downgrade: allow, switch_channel, force_host };
            if stage && !all && (allow.downgrade || allow.switch_channel) {
                bail_code!(ErrorCode::E5001, "--stage waits for the next start, which has no --allow-downgrade and no --switch-channel: close the app and run the update without --stage");
            }
            if all {
                // The choices of trust are made one app at a time: new permissions, an older version, another channel, a glibc older than the package asks,
                // a new key that its domain does not confirm. The first one given is said.
                use panpak_core::messages as m;
                let despite = DOMAIN_DESPITE.load(std::sync::atomic::Ordering::Relaxed);
                for (given, msg) in [
                    (id.is_some(), m::UPDATE_ALL_NO_ID),
                    (accept_new, m::UPDATE_ALL_NO_ACCEPT),
                    (allow.downgrade, m::UPDATE_ALL_NO_DOWNGRADE),
                    (allow.switch_channel, m::UPDATE_ALL_NO_SWITCH),
                    (allow.force_host, m::UPDATE_ALL_NO_FORCE_HOST),
                    (despite, m::UPDATE_ALL_NO_DESPITE),
                ] {
                    ensure_code!(!given, ErrorCode::E5001, "{}", panpak_core::i18n::tr(msg));
                }
                if !update_all::cmd_update_all(yes, allow, insecure, timeout, stage)? {
                    std::process::exit(1);
                }
                return Ok(());
            }
            let id = id.ok_or_else(|| coded(ErrorCode::E5002, "update <app-id> | update --all"))?;
            let _job = background::wait_job(&store_dir()?, id)?;
            cmd_update(id, yes, accept_new, allow, insecure, timeout, stage, false)?;
            Ok(())
        }
        Some("background") => {
            let (mut force, mut after_start, mut at_exit, mut insecure, mut repair, mut id) = (false, false, false, false, false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--force" => force = true,
                    "--after-start" => after_start = true,
                    "--allow-insecure-http" => insecure = true,
                    "--repair" => repair = true,
                    "--exit" => at_exit = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => id = Some(x),
                }
            }
            let id = id.ok_or_else(|| coded(ErrorCode::E5002, "background <app-id>"))?;
            if repair {
                background::cmd_repair_if_damaged(id, insecure)
            } else {
                background::cmd_background(id, force, after_start, at_exit, insecure)
            }
        }
        Some("allow-unsafe-versions") => {
            let (mut yes, mut id) = (false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--yes" => yes = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => id = Some(x),
                }
            }
            cmd_allow_unsafe(id.ok_or_else(|| coded(ErrorCode::E5002, "allow-unsafe-versions <app-id>"))?, yes)
        }
        Some("allow-own-programs") => {
            let (mut undo, mut yes, mut id) = (false, false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--undo" => undo = true,
                    "--yes" => yes = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => id = Some(x),
                }
            }
            cmd_allow_own_programs(id.ok_or_else(|| coded(ErrorCode::E5002, "allow-own-programs <app-id>"))?, undo, yes)
        }
        // Started by the stub, detached, for an app that does not name its space yet or whose change of the key was stopped half way (never by a person).
        Some("sync-owner") => {
            let id = args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "sync-owner <app-id>"))?;
            panpak_core::validate_app_id(id)?;
            let store = store_dir()?;
            // While another command has the lock (a change of the key that is going on, for one) there is nothing to finish.
            let told = match panpak_core::applock::lock_for(&store, id, std::time::Duration::ZERO) {
                Ok(_lock) => finish_key_change(id, &store.join("apps").join(id), false)?,
                Err(_) => None,
            };
            // Beside a start there is no terminal. Said once the lock is free: the service of the notifications may be slow.
            if let Some((name, text)) = told {
                protected::tell(&name, &remove::markup_safe(&text));
            }
            panpak_core::owners::sync_quietly(&store, id);
            Ok(())
        }
        Some("allow-internet") => {
            let (mut undo, mut yes, mut ask, mut id) = (false, false, false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--undo" => undo = true,
                    "--yes" => yes = true,
                    "--ask" => ask = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => id = Some(x),
                }
            }
            protected::cmd_allow_internet(id.ok_or_else(|| coded(ErrorCode::E5002, "allow-internet <app-id>"))?, undo, yes, ask)
        }
        Some("protected") => {
            let (mut json, mut id) = (false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--json" => json = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => id = Some(x),
                }
            }
            protected::cmd_protected(json, id)
        }
        Some("protected-start") => protected::cmd_start(
            args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "protected-start <app-id> [--with-file]"))?,
            args.get(3).is_some_and(|a| a == "--with-file"),
        ),
        // Started by the stub, detached, when an app did not start (never by a person): the notification with the reason.
        Some(w @ ("hide" | "show")) => match args.len() {
            3 => cmd_menu(&args[2], w == "hide"),
            _ => bail_code!(ErrorCode::E5002, "{w} <app-id>"),
        },
        Some(w @ ("allow" | "deny")) => match args.len() {
            3 => cmd_outside(&args[2], w == "allow"),
            _ => bail_code!(ErrorCode::E5002, "{w} <app-id>"),
        },
        Some("identity-lost") => cmd_identity_lost(args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "identity-lost <app-id>"))?),
        // Run by `doctor` inside a view of its own (never by a person): the test child of the apps with their own sandbox; the status is the answer.
        Some("own-sandbox-probe") => {
            let ok = panpak_core::inner_sandbox::PROFILES.iter().all(|p| panpak_core::inner_sandbox::test_child(p.probe));
            std::process::exit(if ok { 0 } else { 1 })
        }
        // Run by the stub (never by a person), which waits: the question of PANPAK-FORMAT.md §3.1.14.
        Some("full-access-ask") => cmd_full_access_ask(args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "full-access-ask <app-id>"))?),
        // Run by the stub (never by a person) when the sandbox of an app with `inner_sandbox` did not come on: the window of PANPAK-FORMAT.md §9.10.
        Some("own-sandbox-ask") => {
            let answer = cmd_own_sandbox_ask(args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "own-sandbox-ask <app-id>"))?)?;
            std::process::exit(answer)
        }
        // Run by the stub (never by a person) before the start of an app with `inner_sandbox` where the sandbox helper is not usable: the variant of the
        // dialog of the system permission (PANPAK-FORMAT.md §9.10). The status is the answer for the stub (`OwnSandboxAnswer`).
        Some("own-sandbox-allow") => {
            let answer = cmd_own_sandbox_allow(args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "own-sandbox-allow <app-id>"))?)?;
            std::process::exit(answer)
        }
        Some("start-failed") => {
            let usage = || coded(ErrorCode::E5002, "start-failed <app-id> <reason> | start-failed <app-id> blocked <text>");
            let id = args.get(2).ok_or_else(usage)?;
            let cause = match args.get(3).map(String::as_str) {
                // Panpak stopped the start itself: the first line of its own error text.
                Some("blocked") => StartCause::Blocked(args.get(4).ok_or_else(usage)?.clone()),
                Some(r) => StartCause::Reason(panpak_core::starts::Reason::parse(r).ok_or_else(usage)?),
                None => return Err(usage()),
            };
            cmd_start_failed(id, cause)
        }
        Some("protected-notice") => {
            let pressed = args.get(2).is_some_and(|a| a == "--pressed");
            let at = if pressed { 3 } else { 2 };
            let not_kept = args.get(at + 1).is_some_and(|a| a == "--not-kept");
            protected::cmd_notice(args.get(at).ok_or_else(|| coded(ErrorCode::E5002, "protected-notice [--pressed] <app-id> [--not-kept]"))?, pressed, not_kept)
        }
        Some("protected-action") => {
            let (mut accept, mut rest) = (false, Vec::new());
            for a in &args[2..] {
                match a.as_str() {
                    "--accept-new-permissions" => accept = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => rest.push(x),
                }
            }
            match rest.as_slice() {
                [what, id] => protected::cmd_action(what, id, accept),
                _ => bail_code!(ErrorCode::E5002, "protected-action <update|internet-on|internet-off> [--accept-new-permissions] <app-id>"),
            }
        }
        Some("gc") => {
            let mut dry = false;
            for a in &args[2..] {
                match a.as_str() {
                    "--dry-run" => dry = true,
                    x => bail_code!(ErrorCode::E5001, "unknown argument {x}\n{usage}", usage = usage()),
                }
            }
            gc::cmd_gc(dry)
        }
        Some("config") => {
            let file = panpak_core::config::path().context("no config folder (set XDG_CONFIG_HOME or HOME)")?;
            match (args.get(2).map(|s| s.as_str()), args.get(3), args.get(4), args.len()) {
                (None, _, _, 2) | (Some("show"), _, _, 3) => {
                    let c = panpak_core::config::load();
                    println!("{}\n(file: {}{})", panpak_core::config::render(&c).trim_end(), file.display(), if file.exists() { "" } else { ", not written yet: these are the defaults" });
                    Ok(())
                }
                (Some("set"), Some(k), Some(v), 5) => {
                    let c = panpak_core::config::set(&file, k, v)?;
                    println!("{}", panpak_core::config::render(&c).trim_end());
                    Ok(())
                }
                _ => bail_code!(ErrorCode::E5001, "config [show] | config set <background.updates|background.verify_mb|network.ca_file|trust.confirm_domain|translations.languages> <value>"),
            }
        }
        Some("apply") => {
            let (mut yes, mut accept_new, mut at_start, mut id) = (false, false, false, None);
            for a in &args[2..] {
                match a.as_str() {
                    "--yes" => yes = true,
                    "--accept-new-permissions" => accept_new = true,
                    "--at-start" => at_start = true,
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x => id = Some(x),
                }
            }
            match cmd_apply(id.ok_or_else(|| coded(ErrorCode::E5002, "apply <app-id>"))?, yes, accept_new, at_start, panpak_core::release::Allow::default())? {
                Applied::Done { .. } => {
                    if !at_start {
                        gc::after(&store_dir()?, &[]);
                    }
                }
                Applied::Open(why) | Applied::Skipped(why) => {
                    if !at_start {
                        println!("nothing applied: {why}");
                    }
                }
            }
            Ok(())
        }
        Some("dbus-rules") => {
            // The arguments the stub gives xdg-dbus-proxy for this package, one per line. For tests and review.
            let pkg = args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "dbus-rules <package>"))?;
            let mut f = File::open(pkg)?;
            let ft = panpak_core::read_footer(&mut f)?;
            let (man, _) = panpak_core::verify(&mut f, &ft)?;
            for a in panpak_core::dbus::proxy_args(&panpak_core::dbus::BusNeeds { app_id: &man.app.id, space: &Space::first(&man.app.id)?, app_name: &man.app.name, entry: &man.app.entry, perms: man.permissions.as_ref() }) {
                println!("{a}");
            }
            Ok(())
        }
        Some("sbom") => {
            let (mut target, mut insecure, mut timeout, mut export) = (None, false, 30u64, false);
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--allow-insecure-http" => insecure = true,
                    "--export" => export = true,
                    "--timeout" => {
                        i += 1;
                        timeout = args.get(i).and_then(|v| v.parse().ok()).ok_or_else(|| coded(ErrorCode::E5002, "--timeout needs a number of seconds"))?;
                    }
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    x if target.is_none() => target = Some(x.to_string()),
                    x => bail_code!(ErrorCode::E5001, "unexpected argument: {x}\n{usage}", usage = usage()),
                }
                i += 1;
            }
            cmd_sbom(&target.ok_or_else(|| coded(ErrorCode::E5002, "sbom [--export] <package | app id | URL>"))?, export, insecure, timeout)
        }
        Some("resign") => {
            let (mut pkg, mut out, mut secret_file) = (None, None, None);
            let mut edits = Resign::default();
            let mut i = 2;
            while i < args.len() {
                let val = |i: usize| -> Result<String> { Ok(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, format!("{} needs a value", args[i])))?.clone()) };
                match args[i].as_str() {
                    "--secret-file" => secret_file = Some(val(i)?),
                    "--id" => edits.id = Some(val(i)?),
                    "--version" => edits.version = Some(val(i)?),
                    "--revision" => edits.revision = Some(val(i)?.parse().map_err(|_| coded(ErrorCode::E5001, "--revision must be a number"))?),
                    "--update-url" => edits.update_url = Some(val(i)?),
                    "--recovery" => edits.recovery = Some(val(i)?),
                    "-o" => out = Some(val(i)?),
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    _ if pkg.is_none() => {
                        pkg = Some(args[i].clone());
                        i += 1;
                        continue;
                    }
                    x => bail_code!(ErrorCode::E5001, "unexpected argument: {x}\n{usage}", usage = usage()),
                }
                i += 2;
            }
            let (pkg, out) = (pkg.ok_or_else(|| coded(ErrorCode::E5002, "resign <package> --secret-file <f> -o <out>"))?, out.ok_or_else(|| coded(ErrorCode::E5002, "resign needs -o <out>"))?);
            let (secret, _) = load_personal_secret(secret_file.as_deref())?;
            cmd_resign(Path::new(&pkg), &secret, &edits, Path::new(&out))
        }
        Some("dump-index") | Some("dump-manifest") => {
            let what = args[1].clone();
            let pkg = args.get(2).ok_or_else(|| coded(ErrorCode::E5002, "dump <package> <out>"))?;
            let out = args.get(3).ok_or_else(|| coded(ErrorCode::E5002, "dump <package> <out>"))?;
            let mut f = File::open(pkg)?;
            let ft = panpak_core::read_footer(&mut f)?;
            let (_man, raw_index) = panpak_core::verify(&mut f, &ft)?;
            if what == "dump-index" {
                fs::write(out, &raw_index)?;
            } else {
                let toml_b = panpak_core::read_at(&mut f, ft.man_off, ft.man_len)?;
                fs::write(out, &toml_b)?;
            }
            Ok(())
        }
        Some("install") => {
            let mut yes = false;
            let mut accept_new = false;
            let mut allow_down = false;
            let mut force_host = false;
            let mut switch_channel = false;
            let mut expect_key: Option<&str> = None;
            let mut trust_first = false;
            let mut use_data = false;
            let mut show_key = false;
            let mut runtime = None;
            let mut pkg = None;
            let mut insecure = false;
            let mut timeout = 30u64;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--yes" => {
                        yes = true;
                        i += 1;
                    }
                    "--expect-key" => {
                        expect_key = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--expect-key ed25519:<the key the author published>"))?.as_str());
                        i += 2;
                    }
                    "--trust-first-key" => {
                        trust_first = true;
                        i += 1;
                    }
                    "--use-existing-data" => {
                        use_data = true;
                        i += 1;
                    }
                    "--show-key" => {
                        show_key = true;
                        i += 1;
                    }
                    "--offline" => {
                        DOMAIN_OFFLINE.store(true, std::sync::atomic::Ordering::Relaxed);
                        i += 1;
                    }
                    "--despite-domain-mismatch" => {
                        DOMAIN_DESPITE.store(true, std::sync::atomic::Ordering::Relaxed);
                        i += 1;
                    }
                    "--accept-new-permissions" => {
                        accept_new = true;
                        i += 1;
                    }
                    "--runtime" => {
                        runtime = Some(args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--runtime <stub>"))?.as_str());
                        i += 2;
                    }
                    "--allow-downgrade" => {
                        allow_down = true;
                        i += 1;
                    }
                    "--force-host" => {
                        force_host = true;
                        i += 1;
                    }
                    "--switch-channel" => {
                        switch_channel = true;
                        i += 1;
                    }
                    "--allow-insecure-http" => {
                        insecure = true;
                        i += 1;
                    }
                    "--timeout" => {
                        timeout = args.get(i + 1).ok_or_else(|| coded(ErrorCode::E5002, "--timeout <seconds>"))?.parse().map_err(|_| coded(ErrorCode::E5001, "non-numeric --timeout"))?;
                        ensure_code!((1..=300).contains(&timeout), ErrorCode::E5001, "--timeout must be between 1 and 300");
                        i += 2;
                    }
                    x if x.starts_with('-') => bail_code!(ErrorCode::E5001, "unknown flag {x}\n{usage}", usage = usage()),
                    _ => {
                        pkg = Some(args[i].as_str());
                        i += 1;
                    }
                }
            }
            let pkg = pkg.ok_or_else(|| coded(ErrorCode::E5002, "install <package | https URL>"))?;
            // An address is read by ranges; anything else is a file (a file named `https:...` is given as `./https:...`).
            let origin = if pkg.starts_with("https://") || pkg.starts_with("http://") {
                Origin::Url { url: pkg, allow_insecure: insecure, timeout_secs: timeout }
            } else {
                Origin::File(Path::new(pkg))
            };
            cmd_install(
                origin,
                yes,
                accept_new,
                runtime.map(Path::new),
                panpak_core::release::Allow { downgrade: allow_down, switch_channel, force_host },
                FirstKey { expect: expect_key, trust_first, show_key, use_data },
            )?;
            Ok(())
        }
        _ => {
            eprintln!("{usage}", usage = usage());
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn doctor_names_the_accounts_that_may_run_the_sandbox_helper() {
        use panpak_core::HelperAccess;
        let user = |u: u32| match u {
            0 => Some("root".to_string()),
            1000 => Some("alice".to_string()),
            _ => None,
        };
        let group = |g: u32| (g == 4).then(|| "adm".to_string());
        let a = |users: Vec<u32>, groups: Vec<u32>, others: bool| HelperAccess {
            users,
            groups,
            others,
        };
        let en = |access: &HelperAccess| super::helper_accounts_text(None, access, user, group);
        assert_eq!(en(&a(vec![], vec![], false)), "root");
        assert_eq!(en(&a(vec![1000], vec![], false)), "root, alice");
        assert_eq!(
            en(&a(vec![0, 1000, 1003], vec![4], false)),
            "root, alice, account 1003 (no longer exists), group adm"
        );
        assert_eq!(en(&a(vec![1000], vec![], true)), "every account");
        let it = panpak_core::i18n::pick(&["it"], panpak_core::i18n::catalogs());
        assert!(it.is_some());
        assert_eq!(
            super::helper_accounts_text(it, &a(vec![1003], vec![4], false), user, group),
            "root, account 1003 (non esiste pi\u{f9}), gruppo adm"
        );
        assert_eq!(
            super::helper_accounts_text(it, &a(vec![], vec![], true), user, group),
            "ogni account"
        );
    }
    #[test]
    fn without_the_view_the_bus_line_says_only_that_panpak_does_not_filter_it() {
        // PANPAK-FORMAT.md §9.2: the line says what Panpak does, not what the kernel blocks; without the view the level of the app says the rest.
        assert_eq!(
            super::bus_filter_state(false, None),
            "not filtered (no isolated view)"
        );
        let p: panpak_core::Permissions =
            toml::from_str("sockets_allow = [\"$XDG_RUNTIME_DIR/bus\"]").unwrap();
        assert_eq!(
            super::bus_filter_state(false, Some(&p)),
            "the whole bus (the manifest lists its socket)"
        );
        assert!(!super::bus_filter_state(true, None).contains("no isolated view"));
    }

    #[test]
    fn the_lines_of_inspect_for_an_app_with_its_own_sandbox() {
        use panpak_core::inner_sandbox::Running;
        let lines = |s: &[Running]| own_sandbox_lines(s, false);
        // With full access no line speaks of the protection of Panpak.
        for s in [
            Running::On,
            Running::Partly,
            Running::NotOn,
            Running::OffByApp,
        ] {
            let said = own_sandbox_lines_outside(&[Some(s)]);
            assert!(
                !said.is_empty() && !said.concat().contains("Panpak"),
                "{said:?}"
            );
        }
        assert_eq!(own_sandbox_lines_outside(&[None]).len(), 1);
        assert!(own_sandbox_lines_outside(&[]).is_empty());
        let en = |m: &'static str| panpak_core::i18n::tr(m).into_owned();
        use panpak_core::messages as m;
        assert_eq!(lines(&[]), [en(m::OWN_SANDBOX_CLOSED)], "no copy open");
        // Without the permission of the system it cannot be on, open or closed; what a running copy says otherwise comes first.
        for s in [&[][..], &[Running::NotOn]] {
            assert_eq!(
                own_sandbox_lines(s, true),
                [
                    en(m::OWN_SANDBOX_NO_PERMISSION),
                    format!("  {}", en(m::OWN_SANDBOX_NO_PERMISSION_DETAIL))
                ]
            );
        }
        assert_eq!(
            own_sandbox_lines(&[Running::On], true),
            lines(&[Running::On])
        );
        assert_eq!(lines(&[Running::On]), [en(m::OWN_SANDBOX_ON)]);
        for (s, line, detail) in [
            (
                Running::Partly,
                m::OWN_SANDBOX_PARTLY,
                m::OWN_SANDBOX_PARTLY_DETAIL,
            ),
            (
                Running::NotOn,
                m::OWN_SANDBOX_NOT_ON,
                m::OWN_SANDBOX_NOT_ON_DETAIL,
            ),
        ] {
            assert_eq!(lines(&[s]), [en(line), format!("  {}", en(detail))]);
        }
        assert_eq!(
            lines(&[Running::On, Running::On]),
            [en(m::OWN_SANDBOX_ON)],
            "one line for each state, not for each copy"
        );
        assert_eq!(
            lines(&[Running::OffByApp]),
            [
                en(m::OWN_SANDBOX_OFF_BY_APP),
                format!("  {}", en(m::OWN_SANDBOX_OFF_BY_APP_DETAIL))
            ]
        );
        assert_eq!(
            lines(&[Running::OffByYou, Running::On]),
            [
                en(m::OWN_SANDBOX_ON),
                en(m::OWN_SANDBOX_OFF_BY_YOU),
                format!("  {}", en(m::OWN_SANDBOX_OFF_BY_YOU_DETAIL))
            ]
        );
        assert!(
            lines(&[Running::Unknown]).is_empty(),
            "a copy that is not on or off has no line"
        );
    }

    /// Only a conversion has secondary programs that "will not work here" (PANPAK-FORMAT.md §7.9): for a built package their libraries are
    /// required, and a missing one is an error of the resolution, not a note of `install`.
    #[test]
    fn only_a_conversion_lists_the_programs_that_will_not_work() {
        use panpak_core::modules::ElfFile;
        let lib = "libpanpak-test-not-on-any-system.so.9";
        let files = vec![
            ElfFile {
                path: "bin/a".into(),
                is_program: true,
                needs: vec!["libc.so.6".into()],
            },
            ElfFile {
                path: "bin/b".into(),
                is_program: true,
                needs: vec![lib.into()],
            },
        ];
        let report = panpak_core::modules::make(
            &files,
            &std::collections::HashMap::new(),
            &["bin/a".into()],
        );
        assert_eq!(
            super::programs_not_working(&report, true),
            vec![("bin/b".to_string(), vec![lib.to_string()])]
        );
        assert!(super::programs_not_working(&report, false).is_empty());
    }

    #[test]
    fn the_version_comes_from_the_first_source_in_a_fixed_order() {
        use super::{conversion_date_version, version_of_file_name, AppImageVersions};
        for (name, v) in [
            ("krita-6.0.5-x86_64.AppImage", Some("6.0.5")),
            ("audacity-linux-4.0.2-x86_64.AppImage", Some("4.0.2")),
            (
                "MuseScore-Studio-4.7.8.261202124-x86_64.AppImage",
                Some("4.7.8.261202124"),
            ),
            ("UltiMaker-Cura-5.14.1-linux-X64.AppImage", Some("5.14.1")),
            ("Inkscape-1.4.4.AppImage", Some("1.4.4")),
            ("LibreOffice-latest.standard.AppImage", None),
            ("app_x86_64.AppImage", None),
            ("Obsidian-v1.9.10.AppImage", Some("1.9.10")),
            ("Opal-x86_64-1.5.2.AppImage", Some("1.5.2")),
            ("bauh-0.10.7-x86_64.AppImage", Some("0.10.7")),
        ] {
            assert_eq!(version_of_file_name(name).as_deref(), v, "{name}");
        }
        let v = |file: Option<&str>, desktop: Option<&str>, appstream: Option<&str>| {
            AppImageVersions {
                file_name: file.map(Into::into),
                desktop: desktop.map(Into::into),
                appstream: appstream.map(Into::into),
            }
            .first()
        };
        // X-AppImage-Version first, also when the file has another name.
        assert_eq!(
            v(Some("99.0"), Some("6.0.5"), Some("5.3.5")),
            Some(("6.0.5".into(), "X-AppImage-Version in the desktop file"))
        );
        // Then the name of the file: bauh says 089 in X-AppImage-Version, a build counter with no dot; MuseScore's AppStream is behind (4.6.5).
        assert_eq!(
            v(Some("0.10.7"), Some("089"), None),
            Some(("0.10.7".into(), "the file name"))
        );
        assert_eq!(
            v(Some("4.7.8.261202124"), None, Some("4.6.5")),
            Some(("4.7.8.261202124".into(), "the file name"))
        );
        // Then X-AppImage-Version (Krita 6.0.5, whose AppStream says 5.3.5), then AppStream.
        assert_eq!(
            v(None, Some("6.0.5"), Some("5.3.5")),
            Some(("6.0.5".into(), "X-AppImage-Version in the desktop file"))
        );
        assert_eq!(
            v(None, None, Some("1.2.6")),
            Some(("1.2.6".into(), "the AppStream file"))
        );
        // A version without a dot is a build counter, not a version (bauh renamed, AppImageUpdate's 255): the next source, then the date.
        assert_eq!(v(None, Some("089"), None), None);
        assert_eq!(
            v(None, Some("255"), Some("2.0")),
            Some(("2.0".into(), "the AppStream file"))
        );
        // A version longer than the manifest takes (64 bytes) is not chosen.
        let long = format!("1.{}", "1".repeat(70));
        assert_eq!(
            v(Some(&long), Some("2.0"), None),
            Some(("2.0".into(), "X-AppImage-Version in the desktop file"))
        );
        assert_eq!(v(None, None, None), None);
        // The version made from the date of the conversion grows.
        let t = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        assert_eq!(conversion_date_version(t(0)), "0.19700101.000000");
        assert_eq!(
            conversion_date_version(t(1_797_635_045)),
            "0.20261218.230405"
        );
        assert_eq!(conversion_date_version(t(951_782_400)), "0.20000229.000000");
        assert!(super::cmp_versions(
            &conversion_date_version(t(1_797_635_046)),
            &conversion_date_version(t(1_797_635_045))
        )
        .is_gt());
    }

    #[test]
    fn the_wrappers_set_appdir_pass_the_fixed_arguments_and_drop_the_library_path_only_for_a_static_start(
    ) {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("wrappers");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(
            dir.join("AppRun"),
            "#!/bin/sh\nprintf '%s|' \"$APPDIR\" \"${LD_LIBRARY_PATH-unset}\" \"${APPIMAGE-unset}\" \"$@\"\n",
        )
        .unwrap();
        let root = std::fs::canonicalize(&dir).unwrap();
        for (file, body, args, path) in [
            (
                "bin/.panpak-run",
                super::appdir_wrapper("AppRun", false),
                "a b|",
                "/x",
            ),
            (
                "bin/.panpak-run",
                super::appdir_wrapper("AppRun", true),
                "a b|",
                "unset",
            ),
            (
                "bin/.panpak-exec",
                super::exec_wrapper("AppRun", &["'--no-sandbox'".to_string()], false),
                "--no-sandbox|a b|",
                "/x",
            ),
            (
                "bin/.panpak-exec",
                super::exec_wrapper("AppRun", &["'--no-sandbox'".to_string()], true),
                "--no-sandbox|a b|",
                "unset",
            ),
        ] {
            std::fs::write(dir.join(file), &body).unwrap();
            for f in ["AppRun", file] {
                std::fs::set_permissions(dir.join(f), std::fs::Permissions::from_mode(0o755))
                    .unwrap();
            }
            let out = std::process::Command::new(dir.join(file))
                .arg("a b")
                .env("APPDIR", "/elsewhere")
                .env("LD_LIBRARY_PATH", "/x")
                .env_remove("APPIMAGE")
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                format!("{}|{path}|unset|{args}", root.display()),
                "{body}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn convert_gives_the_dwarfs_reader_its_limit_of_bytes_unpacked() {
        let seed = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fuzz/corpus/fuzz_dwarfs/seed-app-default");
        let mut img = image::Image::open(&seed, &panpak_core::appimage::Image::Dwarfs(0)).unwrap();
        assert_eq!(img.unpack_limit(), Some(u64::MAX));
        let nodes = img.nodes().unwrap();
        let bytes: u64 = nodes
            .iter()
            .map(|n| match n.kind {
                image::Kind::File { len } => len,
                _ => 0,
            })
            .sum();
        let paths = check_image_index(&mut img, &nodes).unwrap();
        assert_eq!(paths.len(), nodes.len());
        assert_eq!(img.unpack_limit(), Some(image::dwarfs_unpack_limit(bytes)));
    }

    #[test]
    fn doctor_names_the_start_of_a_converted_app() {
        use super::{appdir_wrapper, converted_start, exec_wrapper};
        let dir = scratch("converted-start");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let tree = || panpak_core::treefs::Tree::open(&dir).unwrap();
        for static_start in [false, true] {
            std::fs::write(
                dir.join("bin/.panpak-run"),
                appdir_wrapper("AppRun", static_start),
            )
            .unwrap();
            assert_eq!(
                converted_start(&tree(), "bin/.panpak-run"),
                "start: the AppRun of the AppImage, as the AppImage starts"
            );
            std::fs::write(
                dir.join("bin/.panpak-exec"),
                exec_wrapper("AppRun", &["'--no-sandbox'".to_string()], static_start),
            )
            .unwrap();
            assert_eq!(
                converted_start(&tree(), "bin/.panpak-exec"),
                "start: the AppRun of the AppImage, as the AppImage starts"
            );
        }
        let other = "start: usr/bin/app, not the AppImage's AppRun (set with --entry, or picked from the desktop file by an older convert)";
        std::fs::write(
            dir.join("bin/.panpak-exec"),
            exec_wrapper("usr/bin/app", &["'-x'".to_string()], false),
        )
        .unwrap();
        assert_eq!(converted_start(&tree(), "bin/.panpak-exec"), other);
        assert_eq!(converted_start(&tree(), "usr/bin/app"), other);
        // A wrapper that is not one `convert` wrote: an escape byte or a path out of the tree is not printed, and a large file is read only in part.
        std::fs::write(
            dir.join("bin/.panpak-exec"),
            b"#!/bin/sh\nexec \"$TREE\"/\x1b[2Jx\n",
        )
        .unwrap();
        assert!(
            converted_start(&tree(), "bin/.panpak-exec").starts_with("start: bin/.panpak-exec,")
        );
        std::fs::write(
            dir.join("bin/.panpak-exec"),
            b"#!/bin/sh\nexec \"$TREE\"/../../etc/x\n",
        )
        .unwrap();
        assert!(
            converted_start(&tree(), "bin/.panpak-exec").starts_with("start: bin/.panpak-exec,")
        );
        let mut big = vec![b'#'; 8 << 20];
        big.extend_from_slice(b"\nexec \"$TREE\"/AppRun\n");
        std::fs::write(dir.join("bin/.panpak-exec"), big).unwrap();
        assert!(
            converted_start(&tree(), "bin/.panpak-exec").starts_with("start: bin/.panpak-exec,")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_that_leads_past_its_start_script_leads_to_the_script() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("panpak-pastscript-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("usr/bin")).unwrap();
        std::fs::create_dir_all(dir.join("opt/p")).unwrap();
        let put = |name: &str, data: &[u8], mode: u32| {
            let f = dir.join("opt/p").join(name);
            std::fs::write(&f, data).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        for (name, data, mode) in [
            ("office", &b"#!/bin/sh\n"[..], 0o755),
            ("elf", b"\x7fELF", 0o755),
            ("notexec", b"#!/bin/sh\n", 0o644),
        ] {
            put(name, data, mode);
        }
        symlink("office", dir.join("opt/p/linked")).unwrap();
        for name in ["office", "elf", "notexec", "linked", "alone"] {
            put(&format!("{name}.bin"), b"\x7fELF", 0o755);
            symlink(
                format!("../../opt/p/{name}.bin"),
                dir.join("usr/bin").join(name),
            )
            .unwrap();
        }
        std::fs::write(dir.join("usr/bin/file"), b"#!/bin/sh\n").unwrap();
        let tree = panpak_core::treefs::Tree::open(&dir).unwrap();
        let (link, script) = super::link_past_start_script(&tree, "office").unwrap();
        assert_eq!(link, Path::new("usr/bin/office"));
        assert_eq!(script, Path::new("../../opt/p/office"));
        for other in [
            "elf",
            "notexec",
            "linked",
            "alone",
            "file",
            "none",
            "",
            "../bin/office",
        ] {
            assert!(
                super::link_past_start_script(&tree, other).is_none(),
                "{other}"
            );
        }
        // The link beside the program would lead to itself, and a folder that is a link is left alone.
        std::fs::write(dir.join("usr/bin/self.bin"), b"\x7fELF").unwrap();
        symlink("self.bin", dir.join("usr/bin/self")).unwrap();
        assert!(super::link_past_start_script(&tree, "self").is_none());
        std::fs::rename(dir.join("usr/bin"), dir.join("usr/programs")).unwrap();
        symlink("programs", dir.join("usr/bin")).unwrap();
        assert!(tree.real_path(Path::new("usr/bin/office")).is_ok());
        assert!(super::link_past_start_script(&tree, "office").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_appimage_wrapper_sets_appdir_and_nothing_else_of_the_launcher() {
        let w = super::appdir_wrapper("opt/my app/run.sh", false);
        assert!(!w.contains("LD_LIBRARY_PATH"), "{w}");
        assert!(w.contains("export APPDIR=\"$TREE\"\n"), "{w}");
        assert!(
            w.ends_with("exec \"$TREE\"/'opt/my app/run.sh' \"$@\"\n"),
            "{w}"
        );
        for name in ["APPIMAGE", "ARGV0", "OWD"] {
            assert!(!w.contains(name), "{name} in {w}");
        }
        // The only cd is the one in a subshell that finds the folder of the script: the app starts in the folder of the person.
        assert_eq!(w.matches("cd ").count(), 1, "{w}");
        assert!(w.contains("HERE=$(CDPATH= cd -- "), "{w}");
    }

    #[test]
    fn the_version_of_a_converted_app_comes_from_x_appimage_version() {
        for (key, want) in [
            ("26.8.3.1.basic", Some("26.8.3.1")),
            ("9.4.0.glibc2.17", Some("9.4.0")),
            ("2.8.1+linux.x64.GTK3.glibc2.36", Some("2.8.1")),
            ("2.2.0-travis995~0f91801", Some("2.2.0")),
            ("v0.12.6", Some("0.12.6")),
            (" 5.13.0 ", Some("5.13.0")),
            ("2026.10.2", Some("2026.10.2")),
            ("7", Some("7")),
            ("autoUpdateMode.glibc2.17", None),
            ("v", None),
            ("vx1", None),
            ("V1.0", None),
            ("", None),
            (".1", None),
        ] {
            assert_eq!(version_of_appimage_key(key).as_deref(), want, "{key}");
        }
    }

    #[test]
    fn a_file_whose_blob_the_store_has_is_not_downloaded_and_each_chunk_comes_once() {
        use super::{chunks_left_out, chunks_to_fetch, Chunk, Entry, Kind};
        use std::collections::HashSet;
        let chunk = |b: u8, off: u64| Chunk {
            hash: [b; 32],
            off,
            comp: 10,
            raw: 20,
        };
        // Four chunks; the last one has the bytes of the first (another place in the table, the same hash).
        let chunks = vec![chunk(1, 0), chunk(2, 10), chunk(3, 20), chunk(1, 30)];
        let file = |p: &str, ids: Vec<u32>| Entry {
            path: p.into(),
            mode: 0o644,
            kind: Kind::File { chunks: ids },
            info: Default::default(),
        };
        let entries = vec![
            file("shared", vec![0, 1]),
            file("own", vec![1, 2]),
            file("again", vec![3]),
            Entry {
                path: "dir".into(),
                mode: 0o755,
                kind: Kind::Dir,
                info: Default::default(),
            },
        ];
        let blobs = std::env::temp_dir().join(format!("panpak-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&blobs);
        std::fs::create_dir_all(&blobs).unwrap();
        let none = HashSet::new();
        // An empty store: every chunk, once.
        let (all, n, _) = chunks_to_fetch(&blobs, &chunks, &entries, &none, &HashSet::new());
        assert_eq!((all.len(), n), (3, 0));
        // The store has the blob of `shared`: chunk 1 is still needed by `own`, and the bytes of chunk 0 by `again` (chunk 3, the same hash).
        std::fs::write(
            blobs.join(panpak_core::blob_name(&chunks, &[0, 1], 0o644)),
            b"x",
        )
        .unwrap();
        let (needed, n, bytes) = chunks_to_fetch(&blobs, &chunks, &entries, &none, &HashSet::new());
        let hashes: Vec<u8> = needed.iter().map(|c| c.hash[0]).collect();
        assert_eq!((hashes, n, bytes), (vec![2, 3, 1], 1, 40));
        // The chunks of the installed version and those of a patch are not downloaded either.
        let have: HashSet<([u8; 32], u32)> = [([2; 32], 20)].into_iter().collect();
        let skip: HashSet<u32> = [2].into_iter().collect();
        let (needed, _, _) = chunks_to_fetch(&blobs, &chunks, &entries, &have, &skip);
        assert_eq!(
            needed.iter().map(|c| c.hash[0]).collect::<Vec<u8>>(),
            vec![1]
        );
        // A second try (a damaged blob): what was left out for the store comes, not what was fetched, nor what the installed version has.
        let rest = chunks_left_out(&chunks, &entries, &needed, &have);
        assert_eq!(rest.iter().map(|c| c.hash[0]).collect::<Vec<u8>>(), vec![3]);
        std::fs::remove_dir_all(&blobs).unwrap();
    }

    #[test]
    fn the_sidecar_of_a_release_is_sha256() {
        // The value of `printf abc | sha256sum` (FIPS 180-2, example B.1), not BLAKE3.
        assert_eq!(
            super::release_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// A library of the glibc family is reached from the system's side (through the farm), so its source is `Host`; doctor names the family
    /// and the path in the tree, not `Host(...)`. Other libraries keep their source.
    #[test]
    fn doctor_names_the_glibc_family_of_the_package() {
        use panpak_core::abi::Source;
        let tree = Path::new("/home/u/.local/share/panpak/trees/abc");
        assert_eq!(
            lib_source_line(
                "libc.so.6",
                &Source::Host(tree.join(".panpak/glibc/libc.so.6")),
                tree
            ),
            "lib libc.so.6: the glibc family of the package (.panpak/glibc/libc.so.6)"
        );
        assert_eq!(
            lib_source_line(
                "libdrm.so.2",
                &Source::Host("/lib/x86_64-linux-gnu/libdrm.so.2".into()),
                tree
            ),
            r#"lib libdrm.so.2: Host("/lib/x86_64-linux-gnu/libdrm.so.2")"#
        );
        assert_eq!(
            lib_source_line("libz.so.1", &Source::Bundled("lib/libz.so.1".into()), tree),
            r#"lib libz.so.1: Bundled("lib/libz.so.1")"#
        );
        // A folder of the tree whose name only starts like the family's is not the family.
        assert_eq!(
            lib_source_line(
                "libx.so.1",
                &Source::Host(tree.join(".panpak/glibcx/libx.so.1")),
                tree
            ),
            format!(
                "lib libx.so.1: Host({:?})",
                tree.join(".panpak/glibcx/libx.so.1")
            )
        );
    }

    /// `doctor` names the library that only modules ask for and the modules that will not load (a member of libglvnd that a plug-in asks for and
    /// that neither the package nor the system has does not stop the start: this line is what the person sees).
    #[test]
    fn doctor_names_the_library_that_is_not_available_and_the_modules_that_will_not_load() {
        use panpak_core::modules::Unbundled;
        let u = vec![
            Unbundled {
                lib: "libGLESv1_CM.so.1".into(),
                count: 1,
                by: vec!["lib/qt6/plugins/egldeviceintegrations/libqeglfs-emu.so".into()],
            },
            Unbundled {
                lib: "libfoo.so.1".into(),
                count: 5,
                by: vec!["lib/a.so".into(), "lib/b.so".into()],
            },
        ];
        let l = not_available_line("libGLESv1_CM.so.1", &u);
        assert_eq!(l, "lib libGLESv1_CM.so.1: not available here; the modules that ask for it will not load: lib/qt6/plugins/egldeviceintegrations/libqeglfs-emu.so");
        assert_eq!(not_available_line("libfoo.so.1", &u), "lib libfoo.so.1: not available here; the modules that ask for it will not load: lib/a.so, lib/b.so and 3 more");
        // Without a report of the modules (an old package): the library alone.
        assert_eq!(
            not_available_line("libbar.so.2", &[]),
            "lib libbar.so.2: not available here (only modules ask for it; they will not load)"
        );
        // The family rule leaves such a member undecided, so the line of doctor is the one above (the decision itself is tested in the stub's table).
        let host: std::collections::HashMap<String, PathBuf> = ["libGLdispatch.so.0", "libGL.so.1"]
            .iter()
            .map(|n| (n.to_string(), PathBuf::from(format!("/usr/lib/{n}"))))
            .collect();
        let needs: Vec<String> = vec!["libGL.so.1".into(), "libGLESv1_CM.so.1".into()];
        let d = panpak_core::abi::decide(
            &needs,
            &[],
            &["libGLESv1_CM.so.1".into()],
            &host,
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert!(!d.iter().any(|(n, _)| n == "libGLESv1_CM.so.1"), "{d:?}");
    }
    #[test]
    fn the_base_files_of_patches_are_checked_on_several_threads_in_order() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("panpak-bases-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // 40 files: even ones with the hash asked for, odd ones with another; one missing; one larger than a piece of `io::copy`.
        let mut files: Vec<(PathBuf, u64, [u8; 32], bool)> = Vec::new();
        for i in 0..40u32 {
            let p = dir.join(format!("f{i}"));
            let body = format!("file {i}").repeat(if i == 4 { 100_000 } else { 1 });
            fs::write(&p, &body).unwrap();
            let right = *blake3::hash(body.as_bytes()).as_bytes();
            let want = if i % 2 == 0 {
                right
            } else {
                *blake3::hash(b"other").as_bytes()
            };
            files.push((p, body.len() as u64, want, i % 2 == 0));
        }
        files.push((dir.join("missing"), 0, [0; 32], false));
        // Changed after the check, all with the right hash of what was seen: a link put in the place of the file (to a file with the
        // same bytes), a FIFO with nobody writing (must not block), a file that grew, one that shrank.
        let same = b"same bytes".to_vec();
        let h = *blake3::hash(&same).as_bytes();
        fs::write(dir.join("target"), &same).unwrap();
        std::os::unix::fs::symlink(dir.join("target"), dir.join("link")).unwrap();
        files.push((dir.join("link"), same.len() as u64, h, false));
        let fifo = std::ffi::CString::new(dir.join("fifo").as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: mkfifo with a valid C string.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        files.push((dir.join("fifo"), 0, *blake3::hash(b"").as_bytes(), false));
        fs::write(dir.join("grew"), b"same bytes and more").unwrap();
        files.push((dir.join("grew"), same.len() as u64, h, false));
        fs::write(dir.join("shrank"), b"same").unwrap();
        files.push((dir.join("shrank"), same.len() as u64, h, false));
        files.push((dir.join("target"), same.len() as u64, h, true));
        // A folder of the tree that is a link to a folder outside it, with the same bytes there: not read (the tree is read through `treefs`).
        let outside = dir.with_file_name(format!(
            "{}-outside",
            dir.file_name().unwrap().to_string_lossy()
        ));
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("same"), &same).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("away")).unwrap();
        files.push((dir.join("away/same"), same.len() as u64, h, false));
        let tree = panpak_core::treefs::Tree::open(&dir).unwrap();
        let asked: Vec<(&Path, u64, [u8; 32])> = files
            .iter()
            .map(|(p, l, h, _)| (p.strip_prefix(&dir).unwrap(), *l, *h))
            .collect();
        let expected: Vec<bool> = files.iter().map(|(_, _, _, ok)| *ok).collect();
        for threads in [1, 3, 8, 64] {
            assert_eq!(
                bases_that_match(&tree, &asked, threads),
                expected,
                "{threads} threads"
            );
        }
        assert!(bases_that_match(&tree, &[], 8).is_empty());
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn the_compression_threads_follow_the_free_memory() {
        let gib = 1u64 << 30;
        assert_eq!(
            compression_threads(16, 19, None),
            16,
            "memory unknown: all the cores"
        );
        assert_eq!(compression_threads(16, 19, Some(64 * gib)), 16);
        assert_eq!(compression_threads(16, 19, Some(4 * gib)), 16);
        assert_eq!(compression_threads(16, 19, Some(gib)), 3);
        assert_eq!(
            compression_threads(16, 19, Some(2 * gib)),
            10,
            "2 GiB hold ten contexts of level 19"
        );
        assert_eq!(
            compression_threads(16, 19, Some(gib / 4)),
            1,
            "never less than one"
        );
        assert_eq!(
            compression_threads(16, 3, Some(2 * gib)),
            16,
            "level 3 is light"
        );
        assert_eq!(
            compression_threads(16, 22, Some(7 * gib)),
            8,
            "7 GiB hold eight contexts of level 22, not sixteen"
        );
        assert_eq!(compression_threads(16, 22, Some(gib)), 1);
        assert_eq!(compression_threads(4, 19, Some(64 * gib)), 4);
    }

    #[test]
    fn chunks_compressed_on_many_threads_are_written_as_one_thread_would_write_them() {
        let level = 3;
        let raw: Vec<Vec<u8>> = (0..40u32)
            .map(|k| {
                (0..(20_000 + k as usize * 997))
                    .map(|i| ((i as u32).wrapping_mul(k + 7) >> (k % 5)) as u8)
                    .collect()
            })
            .collect();
        let mut one = panpak_core::ChunkEncoder::new(level).unwrap();
        let mut want = Vec::new();
        let mut want_chunks = Vec::new();
        for r in &raw {
            let f = one.encode(r).unwrap().to_vec();
            want_chunks.push((want.len() as u64 + 5, f.len() as u32));
            want.extend_from_slice(&f);
        }
        let mut c = ChunkCompressor::new(level).unwrap();
        // two batches, to see that the offsets go on from one to the next
        let mut chunks: Vec<Chunk> = raw
            .iter()
            .map(|r| Chunk {
                hash: [0; 32],
                off: 0,
                comp: 0,
                raw: r.len() as u32,
            })
            .collect();
        let mut out = vec![0u8; 5];
        let mut off = 5u64;
        let mut first: Vec<Vec<u8>> = raw[..15].to_vec();
        c.flush(&mut first, &mut chunks[..15], &mut out, &mut off)
            .unwrap();
        let mut second: Vec<Vec<u8>> = raw[15..].to_vec();
        c.flush(&mut second, &mut chunks, &mut out, &mut off)
            .unwrap();
        assert_eq!(&out[5..], &want[..]);
        for (k, ch) in chunks.iter().enumerate() {
            assert_eq!((ch.off, ch.comp), want_chunks[k], "chunk {k}");
        }
    }

    #[test]
    fn a_file_is_linked_when_asked_and_possible_and_copied_in_every_other_case() {
        use std::os::unix::fs::MetadataExt;
        let d = std::env::temp_dir().join(format!("panpak-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let src = d.join("src");
        fs::write(&src, b"binary").unwrap();
        let ino = |p: &Path| fs::metadata(p).unwrap().ino();
        copy_into(&src, &d.join("linked"), true).unwrap();
        assert_eq!(
            ino(&d.join("linked")),
            ino(&src),
            "asked and possible: the same file"
        );
        copy_into(&src, &d.join("copied"), false).unwrap();
        assert_ne!(ino(&d.join("copied")), ino(&src), "not asked: a copy");
        assert_eq!(fs::read(d.join("copied")).unwrap(), b"binary");
        // A target that cannot be linked (it exists): the copy path is tried and reports its own error, never a half file.
        assert!(
            copy_into(&src, &d.join("copied"), true).is_ok(),
            "the copy replaces what is there"
        );
        // Another file system (tmpfs of /dev/shm against the disk, where they differ): the link is refused and a copy is made.
        let shm = Path::new("/dev/shm").join(format!("panpak-link-{}", std::process::id()));
        if fs::write(&shm, b"binary").is_ok() {
            if fs::metadata(&shm).unwrap().dev() != fs::metadata(&d).unwrap().dev() {
                copy_into(&shm, &d.join("across"), true).unwrap();
                assert_ne!(ino(&d.join("across")), ino(&shm));
                assert_eq!(fs::read(d.join("across")).unwrap(), b"binary");
            }
            let _ = fs::remove_file(&shm);
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_domain_is_written_in_one_form_whatever_the_author_typed() {
        // Composed, decomposed (u and a combining diaeresis), in capitals: one domain, one form.
        for typed in [
            "b\u{fc}cher.test",
            "bu\u{308}cher.test",
            "B\u{dc}CHER.TEST",
            "BU\u{308}CHER.Test",
            "  b\u{fc}cher.test ",
        ] {
            assert_eq!(normalized_domain(typed), "xn--bcher-kva.test", "{typed:?}");
        }
        assert_eq!(normalized_domain("Example.ORG"), "example.org");
        // A fullwidth letter is not folded to the plain one (NFC, not NFKC): it stays visibly different.
        assert!(normalized_domain("\u{ff45}xample.org").starts_with("xn--"));
        assert_ne!(normalized_domain("\u{ff45}xample.org"), "example.org");
    }

    #[test]
    fn glibc_versions_are_read_from_ldd_output_and_compared() {
        assert_eq!(glibc_numbers("2.39"), Some(vec![2, 39]));
        assert_eq!(glibc_numbers("2.39-0ubuntu8.4"), Some(vec![2, 39]));
        assert_eq!(glibc_numbers("2.41"), Some(vec![2, 41]));
        assert_eq!(glibc_numbers("2"), None);
        assert_eq!(glibc_numbers("musl"), None);
        assert!(
            glibc_numbers("2.9").unwrap() < glibc_numbers("2.10").unwrap(),
            "numbers, not text"
        );
    }

    #[test]
    fn a_package_that_needs_a_newer_glibc_is_refused_with_both_versions() {
        let man = |min: &str| -> panpak_core::Manifest {
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n[host]\nglibc = \"{min}\"\n")).unwrap()
        };
        if panpak_core::host::glibc_of_system().is_some() {
            assert!(check_host(&man("99.1"), false).is_err_and(
                |e| e.to_string().contains("99.1") && e.to_string().contains("--force-host")
            ));
            // `--force-host` goes on, and says that the system lacks something.
            assert!(check_host(&man("99.1"), true).unwrap());
        }
        assert!(!check_host(&man("2.1"), false).unwrap());
        let none: panpak_core::Manifest = toml::from_str(
            "[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n",
        )
        .unwrap();
        assert!(!check_host(&none, false).unwrap());
    }

    #[test]
    fn pack_makes_the_icon_cache_of_a_theme_that_has_none_and_leaves_one_that_is_there() {
        let file = |p: &str| PayloadEntry {
            entry: Entry {
                path: PathBuf::from(p),
                mode: 0o644,
                kind: Kind::File { chunks: Vec::new() },
                info: Default::default(),
            },
            in_tree: false,
            embedded: None,
            data: Some(vec![1]),
        };
        let mut payload = vec![
            file("share/icons/hicolor/48x48/apps/a.png"),
            file("share/icons/hicolor/scalable/apps/a.svg"),
            file("share/icons/mine/16x16/b.png"),
            file("share/icons/mine/icon-theme.cache"),
            file("bin/app"),
        ];
        add_icon_caches(&mut files::Folder(PathBuf::new()), &mut payload);
        let paths: Vec<String> = payload
            .iter()
            .map(|p| p.entry.path.display().to_string())
            .collect();
        assert!(
            paths.contains(&"share/icons/hicolor/icon-theme.cache".to_string()),
            "{paths:?}"
        );
        assert_eq!(
            paths
                .iter()
                .filter(|p| p.ends_with("mine/icon-theme.cache"))
                .count(),
            1,
            "a cache that is there stays alone"
        );
        let made = payload
            .iter()
            .find(|p| p.entry.path.ends_with("hicolor/icon-theme.cache"))
            .unwrap();
        let want = panpak_core::iconcache::build_from_files(&[
            "48x48/apps/a.png".to_string(),
            "scalable/apps/a.svg".to_string(),
        ])
        .unwrap();
        assert_eq!(made.data.as_deref(), Some(want.as_slice()));
        assert!(paths.windows(2).all(|w| w[0] <= w[1]), "still sorted");
    }

    #[test]
    fn a_patch_longer_than_one_response_is_asked_for_in_pieces_and_put_together() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        let get =
            |a: u64, b: u64| -> Result<Vec<u8>> { Ok(data[a as usize..=b as usize].to_vec()) };
        assert_eq!(
            in_pieces(&get, 100, 650, 64).unwrap(),
            data[100..750].to_vec()
        );
        assert_eq!(
            in_pieces(&get, 0, 64, 64).unwrap(),
            data[..64].to_vec(),
            "exactly one piece"
        );
        // A piece that comes short, or not at all, gives nothing: the chunks are used.
        let short =
            |a: u64, b: u64| -> Result<Vec<u8>> { Ok(data[a as usize..b as usize].to_vec()) };
        assert!(in_pieces(&short, 0, 200, 64).is_none());
        let err = |_: u64, _: u64| -> Result<Vec<u8>> { anyhow::bail!("down") };
        assert!(in_pieces(&err, 0, 200, 64).is_none());
    }

    #[test]
    fn an_icon_theme_without_its_cache_is_named() {
        let notes = |v: &[&str]| icon_theme_notes(v.iter().map(|s| Path::new(*s)));
        assert!(notes(&["bin/app", "share/applications/a.desktop"]).is_empty());
        let n = notes(&[
            "share/icons/hicolor/48x48/apps/a.png",
            "share/icons/Adwaita/16x16/x.png",
            "share/icons/Adwaita/icon-theme.cache",
        ]);
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(
            n[0].contains("share/icons/hicolor")
                && n[0].contains("gtk-update-icon-cache -f -t -i share/icons/hicolor"),
            "{n:?}"
        );
        assert!(notes(&[
            "share/icons/hicolor/48x48/apps/a.png",
            "share/icons/hicolor/icon-theme.cache"
        ])
        .is_empty());
        // A theme folder with only an index file, or a file straight in share/icons, has no icons to look up.
        assert!(notes(&["share/icons/hicolor/index.theme", "share/icons/a.png"]).is_empty());
        // An AppImage layout (usr/share/icons) counts as well.
        assert_eq!(
            notes(&["usr/share/icons/hicolor/32x32/apps/a.png"]).len(),
            1
        );
    }

    #[test]
    fn the_file_dialog_note_needs_a_toolkit_and_a_writable_user_folder() {
        let perms = |t: &str| -> panpak_core::Permissions { toml::from_str(t).unwrap() };
        let rw = perms("[[xdg_dirs]]\nname=\"documents\"\naccess=\"rw\"\n");
        let ro = perms("[[xdg_dirs]]\nname=\"documents\"\naccess=\"ro\"\n");
        let note = |files: &[&str], p: Option<&panpak_core::Permissions>| {
            file_dialog_note(files.iter().map(|s| Path::new(*s)), p)
        };
        let gtk = ["lib/libgtk-4.so.1", "bin/app"];
        assert!(note(&gtk, Some(&rw)).is_some_and(|n| n.contains("xdg_dirs = [documents]")));
        assert!(note(&["lib/libQt6Core.so.6"], Some(&rw)).is_some());
        assert!(
            note(&gtk, Some(&ro)).is_none(),
            "a read-only folder is not the case the note is about"
        );
        assert!(
            note(&["bin/terminal"], Some(&rw)).is_none(),
            "no toolkit, no note"
        );
        assert!(note(&gtk, None).is_none());
    }

    #[test]
    fn the_qt_plugin_notes_follow_the_files() {
        let notes = |v: &[&str]| qt_plugin_notes(v.iter().map(|s| Path::new(*s)));
        assert!(notes(&["bin/app"]).is_empty());
        assert!(notes(&["lib/libQt6Core.so.6"])
            .iter()
            .any(|n| n.contains("xdgdesktopportal")));
        assert!(notes(&["lib/libQt5Core.so.5"])
            .iter()
            .any(|n| n.contains("xdgdesktopportal")));
        assert!(notes(&[
            "lib/libQt6Core.so.6",
            "plugins/platformthemes/libqxdgdesktopportal.so"
        ])
        .is_empty());
        assert_eq!(
            notes(&[
                "lib/libQt6Core.so.6",
                "lib/libQt6Svg.so.6",
                "plugins/platformthemes/libqxdgdesktopportal.so"
            ])
            .len(),
            1
        );
        assert!(notes(&[
            "lib/libQt6Core.so.6",
            "lib/libQt6Svg.so.6",
            "plugins/platformthemes/libqxdgdesktopportal.so",
            "plugins/imageformats/libqsvg.so",
            "plugins/iconengines/libqsvgicon.so"
        ])
        .is_empty());
        // A plugin in the wrong folder does not count.
        assert!(!notes(&["lib/libQt6Core.so.6", "x/libqxdgdesktopportal.so"]).is_empty());
    }
    use super::*;

    #[test]
    fn doctor_names_a_converted_app_with_its_own_sandbox() {
        let m = |extra: &str| -> panpak_core::Manifest {
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"AppRun\"\n[permissions]\ninner_sandbox = \"chromium\"\n{extra}")).unwrap()
        };
        assert_eq!(
            converted_own_sandbox_line(&m("")),
            None,
            "a package built from source has a line of its own"
        );
        let c = m("[origin]\nconverted_from = \"t.AppImage\"\nversion = \"1\"\nsha256 = \"00\"\nsigned_by_upstream = false\n");
        assert!(converted_own_sandbox_line(&c).unwrap().starts_with(
            "NOTE own sandbox: web browser converted from an AppImage: it can run its own page sandbox"
        ));
    }

    #[test]
    fn an_update_opens_the_sockets_of_the_session_only_when_they_were_closed() {
        use panpak_core::xcbpath::Sign;
        let store =
            std::env::temp_dir().join(format!("panpak-more-sockets-{}", std::process::id()));
        let man = |p: &str| {
            let t = format!("[app]\nid = \"org.example.x\"\nname = \"X\"\nversion = \"1\"\nentry = \"app\"\n[permissions]\nx11 = true\n{p}\n");
            toml::from_str::<panpak_core::Manifest>(&t).unwrap()
        };
        let index = encode_index(
            &[],
            &[panpak_core::Entry {
                path: PathBuf::from("libxcb.so.1"),
                mode: 0o644,
                kind: panpak_core::Kind::File { chunks: vec![] },
                info: panpak_core::FileInfo::default(),
            }],
        );
        // A tree for each: a new copy, an old one, and one that is not there.
        let (new, old, gone) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        for (root, bytes) in [(new, &b"\0unix:\0"[..]), (old, b"old")] {
            let d = store.join("trees").join(panpak_core::hex(&root));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("libxcb.so.1"), bytes).unwrap();
            fs::write(d.join(".complete"), b"").unwrap();
        }
        let (net, ports, none) = (
            man("network = true"),
            man("network_allow_tcp = [443]"),
            man(""),
        );
        let asks = |system,
                    a: (&panpak_core::Manifest, &[u8; 32]),
                    b: (&panpak_core::Manifest, &[u8; 32])| {
            more_sockets_open(system, &store, (a.0, a.1, &index), (b.0, b.1, &index))
        };
        let s = Sign::ReadsPath;
        assert!(asks(s, (&net, &new), (&net, &old)));
        assert!(
            asks(s, (&net, &new), (&ports, &old)),
            "ports share the network too"
        );
        assert!(
            asks(s, (&none, &old), (&net, &old)),
            "its own network closed them"
        );
        assert!(
            asks(s, (&net, &gone), (&net, &old)),
            "the old one is not known"
        );
        assert!(
            asks(s, (&net, &new), (&net, &gone)),
            "the new one is not known"
        );
        assert!(!asks(s, (&net, &old), (&net, &old)) && !asks(s, (&net, &old), (&net, &new)));
        assert!(!asks(s, (&net, &new), (&none, &old)));
        // The libxcb of the system leaves them open for every app.
        assert!(!asks(Sign::NoSign, (&net, &new), (&net, &old)));
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn the_x11_sign_reads_every_copy_and_never_says_more_than_it_read() {
        use panpak_core::xcbpath::{Sign, MAX_SIZE};
        let copy = |p: &str| panpak_core::Entry {
            path: PathBuf::from(p),
            mode: 0o644,
            kind: panpak_core::Kind::File { chunks: vec![] },
            info: panpak_core::FileInfo {
                soname: Some("libxcb.so.1".into()),
                ..Default::default()
            },
        };
        let entries = vec![copy("a/libxcb.so.1.1.0"), copy("b/libxcb.so.1.1.0")];
        let new = b"\0unix:\0".to_vec();
        let mut both_new = |_: &str| Some(new.clone());
        assert_eq!(
            x11_sign_of(Sign::ReadsPath, Some(&entries), &mut both_new),
            Sign::ReadsPath
        );
        // One copy without the sign, one that cannot be read, one larger than the bound: off.
        let mut one_old = |p: &str| {
            Some(if p.starts_with('b') {
                b"\0unix\0".to_vec()
            } else {
                new.clone()
            })
        };
        assert_eq!(
            x11_sign_of(Sign::ReadsPath, Some(&entries), &mut one_old),
            Sign::AppCopy
        );
        let mut none = |_: &str| None;
        assert_eq!(
            x11_sign_of(Sign::ReadsPath, Some(&entries), &mut none),
            Sign::AppCopy
        );
        let mut big = |_: &str| {
            let mut b = new.clone();
            b.resize(MAX_SIZE as usize + 1, 0);
            Some(b)
        };
        assert_eq!(
            x11_sign_of(Sign::ReadsPath, Some(&entries), &mut big),
            Sign::AppCopy
        );
        // An index that could not be read: off. No copy: on.
        assert_eq!(
            x11_sign_of(Sign::ReadsPath, None, &mut both_new),
            Sign::AppCopy
        );
        assert_eq!(
            x11_sign_of(Sign::ReadsPath, Some(&[]), &mut none),
            Sign::ReadsPath
        );
        // Without the system's sign nothing is read.
        let mut never = |_: &str| -> Option<Vec<u8>> { panic!("read without the system's sign") };
        assert_eq!(
            x11_sign_of(Sign::NoSign, Some(&entries), &mut never),
            Sign::NoSign
        );
    }

    #[test]
    fn a_tree_of_the_store_is_read_only_when_complete_and_inside_it() {
        use panpak_core::xcbpath::MAX_SIZE;
        let dir =
            std::env::temp_dir().join(format!("panpak-x11-store-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let tree = dir.join("tree");
        fs::create_dir_all(&tree).unwrap();
        fs::write(dir.join("outside"), b"\0unix:\0").unwrap();
        fs::write(tree.join("lib.so"), b"\0unix:\0").unwrap();
        std::os::unix::fs::symlink("../outside", tree.join("out.so")).unwrap();
        fs::File::create(tree.join("big.so"))
            .unwrap()
            .set_len(MAX_SIZE + 10)
            .unwrap();
        // Not complete: nothing is read.
        assert_eq!(read_from_store_tree(tree.clone())("lib.so"), None);
        fs::write(tree.join(".complete"), b"").unwrap();
        let mut read = read_from_store_tree(tree.clone());
        assert_eq!(read("lib.so").as_deref(), Some(&b"\0unix:\0"[..]));
        // A link out of the tree is not followed; a large file is read only one byte past the bound.
        assert_eq!(read("out.so"), None);
        assert_eq!(read("big.so").map(|b| b.len() as u64), Some(MAX_SIZE + 1));
        let _ = fs::remove_dir_all(&dir);
    }

    /// What the window that converts an AppImage will show comes from here: a conversion with nothing declared is protected, and says what X11 lets it do.
    #[test]
    fn a_normal_conversion_is_protected_and_has_the_warning_of_x11() {
        use panpak_core::permissions as perms;
        let man: panpak_core::Manifest = toml::from_str(&format!(
            "[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"a\"\n{CONVERTED_DEFAULT_PERMISSIONS}[update]\nkey = \"ed25519:{}\"\n",
            "0".repeat(64)
        ))
        .unwrap();
        let enf = perms::Enforced {
            view: true,
            abi: Some(landlock::ABI::V9),
            seccomp: true,
            sound: panpak_core::soundserver::Sound::Contained,
        };
        assert_eq!(
            panpak_core::protection::of(None, &man, enf, true, None, None).key,
            "on"
        );
        for sound in [
            panpak_core::soundserver::Sound::Contained,
            panpak_core::soundserver::Sound::Session,
        ] {
            let enf = perms::Enforced { sound, ..enf };
            let mut items = perms::items_in(None, &man);
            perms::set_audio_detail(None, &mut items, enf, &man);
            let rows = perms::short_rows(None, &items, true, perms::sound_of(&man, enf), true);
            let x11 = rows.iter().find(|r| r.id == "x11").unwrap();
            assert!(x11.level > perms::Level::Normal);
            assert_eq!(x11.text, "It can see and control other apps of this kind, and read what you copy at any time.");
        }
    }

    #[test]
    fn doctor_names_the_x11_permission() {
        let mut man: panpak_core::Manifest = toml::from_str(
            "[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"a\"\n[permissions]\nx11 = true\n",
        )
        .unwrap();
        use panpak_core::xcbpath::Sign;
        let base = "NOTE X11: this app can see and control other X11 apps (not Wayland windows), read what you type in them, and read what you copy in any app, at any time";
        assert_eq!(
            x11_doctor_line(&man, Sign::ReadsPath),
            Some(format!(
                "{base}; abstract sockets stay isolated (it uses the display socket path)"
            ))
        );
        assert_eq!(
            x11_doctor_line(&man, Sign::NoSign),
            Some(format!("{base}; abstract sockets are not isolated: system libxcb is older than 1.16 and cannot use the display socket path"))
        );
        assert_eq!(
            x11_doctor_line(&man, Sign::Unreadable),
            Some(format!(
                "{base}; abstract sockets are not isolated: system libxcb could not be read"
            ))
        );
        assert_eq!(
            x11_doctor_line(&man, Sign::AppCopy),
            Some(format!("{base}; abstract sockets are not isolated: the app ships its own libxcb, and not every copy can use the display socket path (older than 1.16, unreadable, or more than 16 copies)"))
        );
        man.permissions = None;
        assert_eq!(x11_doctor_line(&man, Sign::ReadsPath), None);
    }

    #[test]
    fn the_appstream_file_of_the_app_is_the_one_that_names_its_desktop_file() {
        let dir = std::env::temp_dir().join(format!("panpak-appstream-{}", std::process::id()));
        let meta = dir.join("usr/share/metainfo");
        fs::create_dir_all(&meta).unwrap();
        // Another component of the tree, with a higher release: not taken.
        fs::write(meta.join("org.kde.other.metainfo.xml"), r#"<component><id>org.kde.other</id><releases><release version="99.0" date="x"/></releases></component>"#).unwrap();
        assert_eq!(appstream_version(&dir, Some("org.kde.krita.desktop")), None);
        // By the name of the file; the releases newest first or not, the highest kept; `<releases>` itself is no release.
        fs::write(
            meta.join("org.kde.krita.appdata.xml"),
            "<component>\n<releases>\n<release version='5.3.4' date='x'/>\n<release\n  version=\"5.3.5\" date=\"x\"></release>\n</releases></component>",
        )
        .unwrap();
        assert_eq!(
            appstream_version(&dir, Some("org.kde.krita.desktop")).as_deref(),
            Some("5.3.5")
        );
        // By the launchable (Audacity: the desktop file has another name than the AppStream id).
        fs::write(
            meta.join("audacity.metainfo.xml"),
            r#"<component><id>org.audacityteam.Audacity</id><launchable type="desktop-id">org.audacityteam.Audacity4portable.desktop</launchable><releases><release version="4.0.2"/></releases></component>"#,
        )
        .unwrap();
        assert_eq!(
            appstream_version(&dir, Some("org.audacityteam.Audacity4portable.desktop")).as_deref(),
            Some("4.0.2")
        );
        // Outside share/metainfo or share/appdata: not read.
        fs::write(
            dir.join("org.x.metainfo.xml"),
            r#"<component><id>org.x</id><release version="1.0"/></component>"#,
        )
        .unwrap();
        assert_eq!(appstream_version(&dir, Some("org.x.desktop")), None);
        // The bounds: past the most files the walk stops, and a file larger than the most bytes is not read.
        assert_eq!(
            appstream_version_within(&dir, Some("org.kde.krita.desktop"), 0, 1 << 20),
            None
        );
        assert_eq!(
            appstream_version_within(&dir, Some("org.kde.krita.desktop"), 64, 16),
            None
        );
        let big = format!(
            "<component><id>org.big</id><releases><release version=\"9.9\"/></releases>{}</component>",
            " ".repeat(1 << 20)
        );
        fs::write(meta.join("org.big.metainfo.xml"), big).unwrap();
        assert_eq!(appstream_version(&dir, Some("org.big.desktop")), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_note_of_a_passed_glibc_bound_names_it_and_the_glibc_kept() {
        let n = glibc_bound_note("more than 8192 executable files");
        assert!(n.starts_with("NOTE glibc: "), "{n}");
        assert!(
            n.contains("(more than 8192 executable files)")
                && n.contains("starts with the glibc it carries"),
            "{n}"
        );
    }

    /// Minimal hand-built ELF64 with DT_NEEDED libc.so.6.
    fn tiny_elf() -> Vec<u8> {
        let mut b = vec![0u8; 251];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2; // 64 bit
        b[5] = 1; // LE
        b[6] = 1; // version
        b[0x10] = 2; // ET_EXEC
        b[0x12] = 62; // x86-64
        b[0x20..0x28].copy_from_slice(&64u64.to_le_bytes()); // phoff
        b[0x34..0x36].copy_from_slice(&56u16.to_le_bytes()); // phentsize
        b[0x38..0x3A].copy_from_slice(&2u16.to_le_bytes()); // phnum
                                                            // PHDR0 PT_LOAD: whole file at vaddr 0x400000.
        b[64..68].copy_from_slice(&1u32.to_le_bytes());
        b[72..80].copy_from_slice(&0u64.to_le_bytes()); // offset
        b[80..88].copy_from_slice(&0x400000u64.to_le_bytes()); // vaddr
        b[104..112].copy_from_slice(&251u64.to_le_bytes()); // filesz/memsz
                                                            // PHDR1 PT_DYNAMIC at offset 176.
        b[120..124].copy_from_slice(&2u32.to_le_bytes());
        b[128..136].copy_from_slice(&176u64.to_le_bytes()); // offset
        b[136..144].copy_from_slice(&(0x400000u64 + 176).to_le_bytes()); // vaddr
                                                                         // Dynamic: NEEDED(1) STRTAB(vaddr) STRSZ NULL.
        b[176..184].copy_from_slice(&1i64.to_le_bytes());
        b[184..192].copy_from_slice(&1u64.to_le_bytes());
        b[192..200].copy_from_slice(&5i64.to_le_bytes());
        b[200..208].copy_from_slice(&(0x400000u64 + 240).to_le_bytes());
        b[208..216].copy_from_slice(&10i64.to_le_bytes());
        b[216..224].copy_from_slice(&11u64.to_le_bytes());
        // strtab at 240: "\0libc.so.6\0".
        b[241..250].copy_from_slice(b"libc.so.6");
        b
    }

    #[test]
    fn printers_found_on_the_network_are_the_ones_that_are_not_queues() {
        let found = "Office\nDisco\nproto\nHP_OfficeJet_4650_series_DA85C5\n";
        let devices = "device for Office: ipp://office.local/ipp/print\ndevice for Proto: implicitclass://Proto/\n\
                       device for OfficeJet-4650: dnssd://HP%20OfficeJet%204650%20series%20%5BDA85C5%5D._ipp._tcp.local/?uuid=1c852a4d\n";
        assert_eq!(discovered_only(found, devices), ["Disco"]);
        assert!(discovered_only("", "").is_empty());
        assert_eq!(discovered_only("A\n", ""), ["A"]);
    }

    #[test]
    fn libcups_is_found_by_name_or_in_dt_needed() {
        let dir = std::env::temp_dir().join(format!("panpak-cups-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("usr/lib")).unwrap();
        fs::write(dir.join("usr/lib/app"), tiny_elf()).unwrap();
        assert!(!detects_libcups(&dir).unwrap());
        // A cut ELF file does not stop convert: the guess is only about libcups.
        fs::write(dir.join("usr/lib/cut"), &tiny_elf()[..100]).unwrap();
        assert!(elf_needs(&dir.join("usr/lib/cut")).is_err());
        assert!(!detects_libcups(&dir).unwrap());
        fs::remove_file(dir.join("usr/lib/cut")).unwrap();
        // The same ELF, with `libcups.so.2` in place of `libc.so.6`: the string table, its size and the size of the segment grow.
        let mut b = tiny_elf();
        b.truncate(241);
        b.extend_from_slice(b"libcups.so.2\0");
        b[216..224].copy_from_slice(&14u64.to_le_bytes());
        let len = (b.len() as u64).to_le_bytes();
        b[104..112].copy_from_slice(&len);
        b[112..120].copy_from_slice(&len);
        fs::write(dir.join("usr/lib/app"), &b).unwrap();
        assert_eq!(
            elf_needs(&dir.join("usr/lib/app")).unwrap(),
            ["libcups.so.2"]
        );
        assert!(detects_libcups(&dir).unwrap());
        fs::write(dir.join("usr/lib/app"), tiny_elf()).unwrap();
        fs::write(dir.join("usr/lib/libcups.so.2"), b"not an ELF").unwrap();
        assert!(detects_libcups(&dir).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_lpstat_prints_is_shown_without_control_characters() {
        assert_eq!(
            printable(b"Office\x1b[2J\r\nB\xc3\xbcro\xe2\x80\xae_x\nHP\t\x00"),
            "Office[2J\nB\u{fc}ro_x\nHP"
        );
    }

    #[test]
    fn elf_needs_reads_dt_needed() {
        let dir = std::env::temp_dir().join(format!("panpak-elf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.out");
        fs::write(&p, tiny_elf()).unwrap();
        assert_eq!(elf_needs(&p).unwrap(), ["libc.so.6"]);
        // Non-ELF -> empty, not an error.
        fs::write(&p, b"#!/bin/sh\n").unwrap();
        assert!(elf_needs(&p).unwrap().is_empty());
        // Truncated ELF -> error, not panic.
        fs::write(&p, &tiny_elf()[..100]).unwrap();
        assert!(elf_needs(&p).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_policy() {
        // https always ok (no I/O here, agent policy only).
        assert!(agent_for("https://example.org/x.panpak", false, 5).is_ok());
        // http: refused without flag even on localhost.
        assert!(agent_for("http://127.0.0.1:8471/x.panpak", false, 5).is_err());
        // http: refused toward non-local hosts even with the flag.
        assert!(agent_for("http://example.org/x.panpak", true, 5).is_err());
        // http+flag on localhost: allowed (test).
        assert!(agent_for("http://127.0.0.1:8471/x.panpak", true, 5).is_ok());
        assert!(agent_for("http://localhost:8471/x.panpak", true, 5).is_ok());
        assert!(is_localhost("localhost") && is_localhost("127.0.0.1") && is_localhost("[::1]"));
        assert!(!is_localhost("example.org") && !is_localhost(""));
        // weird schemes: never.
        assert!(agent_for("ftp://example.org/x", true, 5).is_err());
        assert!(agent_for("file:///tmp/x", true, 5).is_err());
    }

    #[test]
    fn user_errors_have_stable_codes() {
        let code =
            |r: Result<_, anyhow::Error>, generic| panpak_core::code_of(&r.unwrap_err(), generic);
        // Plain http without the flag: insecure transport refused.
        let c = code(
            agent_for("http://127.0.0.1:1/x.panpak", false, 5).map(|_| ()),
            ErrorCode::E4000,
        );
        assert_eq!(c, ErrorCode::E4002);
        // Unsupported scheme: untyped, falls back to the generic code.
        let c = code(
            agent_for("ftp://example.org/x", true, 5).map(|_| ()),
            ErrorCode::E4000,
        );
        assert_eq!(c, ErrorCode::E4000);
        // open: an invalid id has its own code, a missing app is an untyped store error.
        let c = code(
            cmd_open("non-un-id", Some("/tmp/x"), false, false).map(|_| ()),
            ErrorCode::E2000,
        );
        assert_eq!(c, ErrorCode::E0006);
        let e = cmd_open("org.example.never-installed", Some("/tmp/x"), false, false).unwrap_err();
        assert_eq!(panpak_core::code_of(&e, ErrorCode::E2000), ErrorCode::E2000);
        // Printed form: code first, no internal dumps.
        let m = panpak_core::render(&e, ErrorCode::E2000);
        assert!(m.starts_with("PANPAK-E2000: "), "{m}");
        assert!(
            !m.contains("Os {") && !m.contains("panicked"),
            "internal trace: {m}"
        );
    }

    #[test]
    fn pack_embeds_licenses_and_reserves_dot_panpak() {
        let dir = std::env::temp_dir().join(format!("panpak-lic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let tree = dir.join("tree");
        fs::create_dir_all(&tree).unwrap();
        fs::write(tree.join("go"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(tree.join("go"), fs::Permissions::from_mode(0o755)).unwrap();
        let secret = "29".repeat(32);
        let sk = panpak_core::parse_secret(&secret).unwrap();
        let key = format!(
            "ed25519:{}",
            panpak_core::hex(sk.verifying_key().as_bytes())
        );
        fs::write(
            tree.join("panpak.toml"),
            format!("[app]\nid=\"org.example.lic\"\nname=\"L\"\nversion=\"1\"\nentry=\"go\"\n[update]\nkey=\"{key}\"\n"),
        )
        .unwrap();
        let stub = dir.join("stub");
        fs::write(&stub, b"FAKE-STUB").unwrap();
        let out = dir.join("a.panpak");
        cmd_pack(
            &tree,
            &stub,
            &secret,
            &TrustArgs {
                recovery: format!("blake3:{}", "0".repeat(64)),
                rotation: None,
                command: None,
                ..Default::default()
            },
            Some(&out),
            Vec::new(),
            Previous::None,
            3,
            false,
        )
        .unwrap();
        let mut f = File::open(&out).unwrap();
        let ft = panpak_core::read_footer(&mut f).unwrap();
        let (_man, raw) = panpak_core::verify(&mut f, &ft).unwrap();
        let files = panpak_core::read_package_licenses(&mut f, &raw).unwrap();
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "LICENSE-APACHE",
                "LICENSE-MIT",
                "NOTICE",
                "THIRD-PARTY-LICENSES",
                "TOOLCHAIN-LICENSES"
            ]
        );
        for (name, data) in &files {
            let want = LICENSE_FILES.iter().find(|(n, _)| n == name).unwrap().1;
            assert_eq!(data, want.as_bytes(), "{name}");
        }
        // Same input -> same package (licenses do not break determinism).
        let out2 = dir.join("b.panpak");
        cmd_pack(
            &tree,
            &stub,
            &secret,
            &TrustArgs {
                recovery: format!("blake3:{}", "0".repeat(64)),
                rotation: None,
                command: None,
                ..Default::default()
            },
            Some(&out2),
            Vec::new(),
            Previous::None,
            3,
            false,
        )
        .unwrap();
        assert_eq!(fs::read(&out).unwrap(), fs::read(&out2).unwrap());
        // The reserved top level cannot come from the user's tree.
        fs::create_dir_all(tree.join(".panpak")).unwrap();
        fs::write(tree.join(".panpak/x"), "x").unwrap();
        let e = cmd_pack(
            &tree,
            &stub,
            &secret,
            &TrustArgs {
                recovery: format!("blake3:{}", "0".repeat(64)),
                rotation: None,
                command: None,
                ..Default::default()
            },
            Some(&dir.join("c.panpak")),
            Vec::new(),
            Previous::None,
            3,
            false,
        )
        .unwrap_err();
        assert!(panpak_core::err_text(&e).contains("reserved"), "{e:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pack_refuses_a_manifest_that_install_would_refuse() {
        // The FreeCAD case: a library name found in a file of the tree is not a valid name. It is added to
        // `abi.needs` after the first check of the manifest, so only the check before signing sees it.
        let dir = std::env::temp_dir().join(format!("panpak-badneed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let tree = dir.join("tree");
        fs::create_dir_all(tree.join("bin")).unwrap();
        let mut elf = tiny_elf();
        elf[241..250].copy_from_slice(b"lib c.so6"); // a space is not allowed in a library name
        fs::write(tree.join("bin/app"), &elf).unwrap();
        fs::set_permissions(tree.join("bin/app"), fs::Permissions::from_mode(0o755)).unwrap();
        let secret = "29".repeat(32);
        let sk = panpak_core::parse_secret(&secret).unwrap();
        let key = format!(
            "ed25519:{}",
            panpak_core::hex(sk.verifying_key().as_bytes())
        );
        fs::write(
            tree.join("panpak.toml"),
            format!("[app]\nid=\"org.example.bad\"\nname=\"B\"\nversion=\"1\"\nentry=\"bin/app\"\n[update]\nkey=\"{key}\"\n"),
        )
        .unwrap();
        let stub = dir.join("stub");
        fs::write(&stub, b"FAKE-STUB").unwrap();
        let out = dir.join("a.panpak");
        let e = cmd_pack(
            &tree,
            &stub,
            &secret,
            &TrustArgs {
                recovery: format!("blake3:{}", "0".repeat(64)),
                rotation: None,
                command: None,
                ..Default::default()
            },
            Some(&out),
            Vec::new(),
            Previous::None,
            3,
            false,
        )
        .unwrap_err();
        let text = panpak_core::render(&e, ErrorCode::E0000);
        assert!(
            text.contains("invalid")
                && text.contains("abi.needs")
                && text.contains("nothing was written"),
            "{text}"
        );
        assert!(!out.exists(), "a file was written for an invalid manifest");
        // The same tree with a valid name is packed.
        elf[241..250].copy_from_slice(b"libc.so.6");
        fs::write(tree.join("bin/app"), &elf).unwrap();
        cmd_pack(
            &tree,
            &stub,
            &secret,
            &TrustArgs {
                recovery: format!("blake3:{}", "0".repeat(64)),
                rotation: None,
                command: None,
                ..Default::default()
            },
            Some(&out),
            Vec::new(),
            Previous::None,
            3,
            false,
        )
        .unwrap();
        assert!(out.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generic_code_per_subcommand() {
        assert_eq!(generic_code(Some("pack")), ErrorCode::E0000);
        assert_eq!(generic_code(Some("release")), ErrorCode::E1000);
        assert_eq!(generic_code(Some("install")), ErrorCode::E2000);
        assert_eq!(generic_code(Some("desktop-integration")), ErrorCode::E2000);
        assert_eq!(generic_code(Some("update")), ErrorCode::E4000);
        assert_eq!(generic_code(None), ErrorCode::E5000);
        assert_eq!(generic_code(Some("nonsense")), ErrorCode::E5000);
    }

    #[test]
    fn humansize_formats() {
        assert_eq!(humansize(0), "0.0 B");
        assert_eq!(humansize(1536), "1.5 KiB");
        assert_eq!(humansize(5 * 1024 * 1024), "5.0 MiB");
    }

    #[test]
    fn versions_order() {
        use std::cmp::Ordering::*;
        assert_eq!(cmp_versions("1.0", "1.0"), Equal);
        assert_eq!(cmp_versions("1.10", "1.9"), Greater);
        assert_eq!(cmp_versions("2.0", "10.0"), Less);
        assert_eq!(cmp_versions("1.0", "1.0.1"), Less);
        assert_eq!(cmp_versions("1.0-rc1", "1.0"), Less);
        assert_eq!(cmp_versions("0.1.0", "0.1.0"), Equal);
    }

    #[test]
    fn a_start_that_panpak_stopped_shows_the_first_line_of_its_error_without_paths() {
        let hide = vec!["/home/Ann Lee".to_string()];
        let t = "PANPAK-E2007: the files of the app are missing from the store (/home/Ann Lee/.local/share/panpak/trees/ab12); run `panpak repair org.x` to fetch them again\nsecond line";
        assert_eq!(blocked_text(t, &hide), "PANPAK-E2007: the files of the app are missing from the store (...); run `panpak repair org.x` to fetch them again");
        let long = format!("PANPAK-E3000: {}", "x".repeat(500));
        assert_eq!(blocked_text(&long, &[]).chars().count(), 200);
        assert_eq!(blocked_text("a\u{1b}[31mb\u{7}", &[]), "a[31mb");
        assert_eq!(blocked_text("", &[]), "");
    }

    #[test]
    fn the_notification_after_go_back_says_that_it_is_back_or_why_it_is_not() {
        // success: the title is the name of the app, the body is the approved sentence
        let (t, b) = rollback_notice_in(None, &[], "Ask App", "1.0", Ok(()));
        assert_eq!(
            (t.as_str(), b.as_str()),
            (
                "Ask App",
                "Ask App is back to version 1.0. Your documents stay as they are."
            )
        );
        // failure: the reason is the first line of the error, with no control character, at most 200 characters
        let e = anyhow::anyhow!("open /store/x.rec: No such file\u{7} or directory")
            .context("the files of the previous version are missing\nsecond line");
        let (t, b) = rollback_notice_in(None, &[], "Ask App", "1.0", Err(&e));
        assert_eq!(t, "Ask App");
        assert_eq!(b, "Ask App could not go back to version 1.0: the files of the previous version are missing");
        let long = anyhow::anyhow!("{}", "x".repeat(500));
        let (_, b) = rollback_notice_in(None, &[], "A", "1", Err(&long));
        assert_eq!(
            b.chars().count(),
            "A could not go back to version 1: ".len() + 200
        );
        assert!(b.ends_with(&"x".repeat(200)));
        let ctl = anyhow::anyhow!("a\u{1b}[31mb");
        assert_eq!(
            rollback_notice_in(None, &[], "A", "1", Err(&ctl)).1,
            "A could not go back to version 1: a[31mb"
        );
        // open: a sentence of its own; when Panpak cannot tell, the real reason, and never that the app is open
        assert_eq!(
            rollback_later(None, "<b>X</b>", "1.0"),
            "&lt;b&gt;X&lt;/b&gt; is open, so it cannot go back to version 1.0 now. Close it: Panpak asks again the next time you open it."
        );
        // A version that nobody knows is not a number, nor an empty place.
        assert_eq!(
            rollback_later(None, "X", ""),
            "X is open, so it cannot go back to the previous version now. Close it: Panpak asks again the next time you open it."
        );
        let unknown = coded(ErrorCode::E2002, "XDG_RUNTIME_DIR is not set: cannot tell");
        let (_, b) = rollback_notice_in(None, &[], "A", "1", Err(&unknown));
        assert!(
            b.starts_with("A could not go back to version 1: ")
                && b.contains("XDG_RUNTIME_DIR is not set"),
            "{b}"
        );
        // the name is chosen by the author: markup is written as entities in the body, not in the title; a path of the store is not shown
        let (t, b) = rollback_notice_in(None, &[], "<b>X</b> & Y", "1.0", Ok(()));
        assert_eq!(t, "<b>X</b> & Y");
        assert_eq!(
            b,
            "&lt;b&gt;X&lt;/b&gt; &amp; Y is back to version 1.0. Your documents stay as they are."
        );
        let p = anyhow::anyhow!("No such file or directory (os error 2)")
            .context("open /home/someone/.local/share/panpak/packages/x.rec");
        let (_, b) = rollback_notice_in(None, &[], "A", "1", Err(&p));
        assert_eq!(
            b,
            "A could not go back to version 1: open ...: No such file or directory (os error 2)"
        );
        assert!(!b.contains('/') && !b.contains("someone"));
        // known folders are taken out as a whole, also with a space in them; any other word with a `/` goes too (a `file://` address, a relative path, after a backtick)
        let hide = vec![
            "/home/Ann Lee".to_string(),
            "/home/Ann Lee/.local/share/panpak".to_string(),
        ];
        let sp = anyhow::anyhow!("No such file")
            .context("open /home/Ann Lee/.local/share/panpak/packages/x.rec");
        let (_, b) = rollback_notice_in(None, &hide, "A", "1", Err(&sp));
        assert_eq!(
            b,
            "A could not go back to version 1: open ...: No such file"
        );
        assert!(!b.contains("Ann") && !b.contains("Lee") && !b.contains('/'));
        assert_eq!(
            without_paths(
                "a /x/y: b, /z. (/q) c `/h/u/x` file:///h/u/y rel/ative ok",
                &[]
            ),
            "a ...: b, .... (...) c `...` ... ... ok"
        );
        // the Italian catalog has both texts (the sentences are in `po/it.po`): they are not the English ones, and they keep the placeholders that the program fills
        let it = panpak_core::i18n::pick(&["it"], panpak_core::i18n::catalogs());
        assert!(it.is_some());
        let (_, done_it) = rollback_notice_in(it, &[], "Ask App", "1.0", Ok(()));
        let (_, failed_it) = rollback_notice_in(it, &[], "Ask App", "1.0", Err(&ctl));
        assert!(
            done_it.contains("Ask App")
                && done_it.contains("1.0")
                && done_it != rollback_notice_in(None, &[], "Ask App", "1.0", Ok(())).1
        );
        assert!(
            failed_it.contains("Ask App")
                && failed_it.contains("1.0")
                && failed_it.ends_with("a[31mb")
                && failed_it != rollback_notice_in(None, &[], "Ask App", "1.0", Err(&ctl)).1
        );
    }

    /// The lines of `doctor` for an app whose programs find their loader at the tree's fixed path: the plain line names the app, the detail the number and
    /// the path; both in English and in Italian.
    #[test]
    fn the_loader_lines_of_doctor_are_translated() {
        let (en, en_detail) = loader_lines(Some(None), "Kdenlive", 3);
        assert_eq!(en, "Kdenlive cannot start: it needs Panpak's protection (the isolated view), which does not work here. See the isolated view line above.");
        assert_eq!(en_detail, "3 of its programs look for their loader in /t/..., which exists only in the isolated view.");
        let it = panpak_core::i18n::pick(&["it"], panpak_core::i18n::catalogs());
        assert!(it.is_some());
        let (it_line, it_detail) = loader_lines(Some(it), "Kdenlive", 3);
        assert_eq!(it_line, "Kdenlive non pu\u{f2} partire: le serve la protezione di Panpak (la vista isolata), che qui non funziona. Vedi la riga della vista isolata qui sopra.");
        assert_eq!(it_detail, "3 dei suoi programmi cercano il caricatore in /t/..., che esiste solo nella vista isolata.");
    }

    #[test]
    fn a_note_of_a_split_is_printed_without_control_or_direction_characters() {
        assert_eq!(
            clean_note("a.scope b.scope refused\n"),
            "a.scope b.scope refused"
        );
        assert_eq!(
            clean_note("x\u{1b}[31mred\u{202e}gnp.exe\u{7}"),
            "x[31mredgnp.exe"
        );
        assert_eq!(clean_note(&"z".repeat(3000)).len(), 512);
    }

    #[test]
    fn a_note_of_a_split_is_read_only_from_a_regular_file() {
        use super::*;
        let d = std::env::temp_dir().join(format!("panpak-readnote-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("note"), b"a.scope b.scope \xff refused\n").unwrap();
        assert_eq!(
            read_note(&d.join("note")).as_deref(),
            Some("a.scope b.scope \u{fffd} refused\n")
        );
        fs::write(d.join("big"), "y".repeat(10_000)).unwrap();
        assert_eq!(read_note(&d.join("big")).map(|n| n.len()), Some(2048));
        // A link and a FIFO with no writer: nothing read, and it does not block.
        std::os::unix::fs::symlink(d.join("note"), d.join("link")).unwrap();
        assert_eq!(read_note(&d.join("link")), None);
        let fifo = std::ffi::CString::new(d.join("fifo").as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: mkfifo with a valid C string.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert_eq!(read_note(&d.join("fifo")), None);
        assert_eq!(read_note(&d.join("missing")), None);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_scope_split_lines_of_doctor_are_translated_and_the_advice_follows_the_error() {
        let split = |kind: &str, unit: &str, reason: &str| ScopeSplit {
            name: "qBittorrent".into(),
            kind: kind.into(),
            unit: unit.into(),
            reason: reason.into(),
        };
        let id = "org.qbittorrent.qBittorrent";
        let it = panpak_core::i18n::pick(&["it"], panpak_core::i18n::catalogs());
        let gnome = "app-gnome-org.qbittorrent.qBittorrent-4242.scope";
        // No error is verified yet as a hitch of one start: every error, and a foreign unit, get the advice of a limit.
        for kind in ["org.freedesktop.DBus.Error.InvalidArgs", "foreign", "other"] {
            let (plain, _) = scope_split_lines(Some(None), &split(kind, gnome, ""), id);
            assert_eq!(plain, "qBittorrent works, but at its last start the system registered it as two apps: it may appear twice in the system monitor, and if memory runs low it could be closed abruptly. There's nothing you need to do: this is a Panpak limit on this system. If it happens often, please report it.");
        }
        let (plain, _) = scope_split_lines(Some(it), &split("other", gnome, ""), id);
        assert_eq!(plain, "qBittorrent funziona, ma all'ultimo avvio il sistema l'ha registrata come due app: nel monitor di sistema pu\u{f2} comparire due volte, e se manca memoria potrebbe chiuderla di colpo. Non devi fare niente: \u{e8} un limite di Panpak su questo sistema. Se succede spesso, segnalacelo.");
        // The one line of --details, for each kind of reason: a unit that is not the app's (the reason as the stub writes it is not shown).
        let foreign = split(
            "foreign",
            gnome,
            "moved into a unit that does not give the app its identity",
        );
        assert_eq!(scope_split_lines(Some(None), &foreign, id).1, "After the start, part of qBittorrent was moved into another systemd unit (app-gnome-org.qbittorrent.qBittorrent-4242.scope) and Panpak did not move it back: that unit does not belong to the app (its name does not carry panpak.org.qbittorrent.qBittorrent, or it is not a scope), and Panpak does not move parts out of units that are not the app's. So the memory of that part is counted separately.");
        assert_eq!(scope_split_lines(Some(it), &foreign, id).1, "Dopo l'avvio una parte di qBittorrent \u{e8} stata spostata in un'altra unit di systemd (app-gnome-org.qbittorrent.qBittorrent-4242.scope) e Panpak non l'ha riportata indietro: quella unit non appartiene all'app (il suo nome non contiene panpak.org.qbittorrent.qBittorrent, oppure non \u{e8} uno scope), e Panpak non sposta parti da unit che non sono dell'app. Per questo la memoria di quella parte viene contata a parte.");
        // An answer of systemd, as the stub writes it (`err_text` of the chain: Panpak's context, then the D-Bus error as `<name>: <text>`): only
        // systemd's text, after its name, is shown.
        let mine = "app-gnome-panpak.org.qbittorrent.qBittorrent-4242.scope";
        let refused = split("org.freedesktop.DBus.Error.NotSupported", mine, "systemd did not move the processes into app-panpak.x-1.scope: org.freedesktop.DBus.Error.NotSupported: Process migration not available on non-delegated units.");
        assert_eq!(scope_split_lines(Some(None), &refused, id).1, "After the start, part of qBittorrent was moved into another systemd unit (app-gnome-panpak.org.qbittorrent.qBittorrent-4242.scope) and Panpak did not move it back: systemd did not allow it (Process migration not available on non-delegated units). So the memory of that part is counted separately.");
        assert_eq!(scope_split_lines(Some(it), &refused, id).1, "Dopo l'avvio una parte di qBittorrent \u{e8} stata spostata in un'altra unit di systemd (app-gnome-panpak.org.qbittorrent.qBittorrent-4242.scope) e Panpak non l'ha riportata indietro: systemd non l'ha permesso (Process migration not available on non-delegated units). Per questo la memoria di quella parte viene contata a parte.");
        // systemd's own error names (no "Error" in them) are answers of systemd too.
        let gone = "systemd did not move the processes into app-panpak.x-1.scope: org.freedesktop.systemd1.NoSuchProcess: Process 42 does not exist.";
        assert_eq!(
            scope_split_why(
                Some(None),
                "org.freedesktop.systemd1.NoSuchProcess",
                gone,
                id
            ),
            "systemd did not allow it (Process 42 does not exist)"
        );
        // Only the last full stop of systemd's text is left out: a text without one, and the stops inside it, stay as they are.
        assert_eq!(
            scope_split_why(
                Some(None),
                "org.freedesktop.systemd1.NoSuchUnit",
                "org.freedesktop.systemd1.NoSuchUnit: Unit x.scope not loaded",
                id
            ),
            "systemd did not allow it (Unit x.scope not loaded)"
        );
        assert_eq!(
            scope_split_why(
                Some(None),
                "org.freedesktop.DBus.Error.Failed",
                "org.freedesktop.DBus.Error.Failed: Unit a.b.scope failed...",
                id
            ),
            "systemd did not allow it (Unit a.b.scope failed..)"
        );
        // Anything else: Panpak's own words are not shown.
        let other = split("other", mine, "processes still in x.scope after 10 rounds");
        assert_eq!(scope_split_lines(Some(None), &other, id).1, "After the start, part of qBittorrent was moved into another systemd unit (app-gnome-panpak.org.qbittorrent.qBittorrent-4242.scope) and Panpak did not move it back: the reason is not known. So the memory of that part is counted separately.");
        assert_eq!(scope_split_lines(Some(it), &other, id).1, "Dopo l'avvio una parte di qBittorrent \u{e8} stata spostata in un'altra unit di systemd (app-gnome-panpak.org.qbittorrent.qBittorrent-4242.scope) e Panpak non l'ha riportata indietro: il motivo non \u{e8} noto. Per questo la memoria di quella parte viene contata a parte.");
        // Values are put in once: a unit or a message of systemd with a placeholder in it stays as it is.
        let odd = split(
            "org.freedesktop.DBus.Error.Failed",
            "x-{reason}.scope",
            "org.freedesktop.DBus.Error.Failed: {name} {unit}",
        );
        assert_eq!(scope_split_lines(Some(None), &odd, id).1, "After the start, part of qBittorrent was moved into another systemd unit (x-{reason}.scope) and Panpak did not move it back: systemd did not allow it ({name} {unit}). So the memory of that part is counted separately.");
        // The advice of one start, as it will read once an error is verified.
        assert_eq!(
            panpak_core::i18n::fill(
                &panpak_core::i18n::tr_in(it, panpak_core::messages::DOCTOR_SCOPE_SPLIT_REOPEN),
                &[("name", "qBittorrent".to_string())]
            ),
            "Per sistemare, chiudi e riapri qBittorrent."
        );
    }

    #[test]
    fn a_build_replaces_another_only_when_it_is_strictly_newer() {
        // A higher version wins whatever the dates are; a lower one never replaces.
        assert!(replaces("0.2.0", None, "0.1.0", Some(9)));
        assert!(!replaces("0.1.0", Some(9), "0.2.0", None));
        // The same version: the later date wins; the same date, or an earlier one, does not.
        assert!(replaces("0.1.0", Some(10), "0.1.0", Some(9)));
        assert!(!replaces("0.1.0", Some(9), "0.1.0", Some(9)));
        assert!(!replaces("0.1.0", Some(8), "0.1.0", Some(9)));
        // A stored build without a date counts as 0; a running one without a date never replaces.
        assert!(replaces("0.1.0", Some(1), "0.1.0", None));
        assert!(!replaces("0.1.0", None, "0.1.0", None));
        assert!(!replaces("0.1.0", None, "0.1.0", Some(5)));
        // A prerelease is older than its release, whatever the dates.
        assert!(replaces("0.1.0", Some(1), "0.1.0-rc1", Some(99)));
        assert!(!replaces("0.1.0-rc1", Some(99), "0.1.0", Some(1)));
    }

    #[test]
    fn find_in_finds_nested() {
        let dir = std::env::temp_dir().join(format!("panpak-find-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/b/panpak-stub"), b"x").unwrap();
        assert_eq!(
            find_in(&dir, "panpak-stub").unwrap(),
            dir.join("a/b/panpak-stub")
        );
        assert!(find_in(&dir, "nonexistent").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-unit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_desktop_file_of_an_appimage_is_read_with_a_cap() {
        let d = scratch("desktop-cap");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("small.desktop"), b"[Desktop Entry]\nName=A\n").unwrap();
        std::fs::write(
            d.join("big.desktop"),
            vec![b'#'; (super::DESKTOP_FILE_MAX + 1) as usize],
        )
        .unwrap();
        // A file next to the folder (its name has the process id, as the folder has), reached by a link that leads out.
        let outside = d.with_file_name(format!(
            "{}-outside",
            d.file_name().unwrap().to_string_lossy()
        ));
        std::fs::write(&outside, b"[Desktop Entry]\n").unwrap();
        std::os::unix::fs::symlink(
            Path::new("..").join(outside.file_name().unwrap()),
            d.join("out.desktop"),
        )
        .unwrap();
        let t = panpak_core::treefs::Tree::open(&d).unwrap();
        assert!(super::read_desktop_file(&t, Path::new("small.desktop"))
            .unwrap()
            .contains("Name=A"));
        let e = super::read_desktop_file(&t, Path::new("big.desktop")).unwrap_err();
        assert!(
            format!("{e:#}").contains("big.desktop: the desktop file is larger than 1 MiB"),
            "{e:#}"
        );
        // A link that leads out is not read.
        assert_eq!(
            super::read_desktop_file(&t, Path::new("out.desktop")).unwrap(),
            ""
        );
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn convert_reads_the_icons_of_an_appimage_and_writes_nothing() {
        let data = |n: &str| {
            fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../panpak-icon/tests/data")
                    .join(n),
            )
            .unwrap()
        };
        let t = scratch("appimage-icons");
        // The layout of a real AppImage: the files are in `share/`, `usr` is a link to `.`, `.DirIcon` and the root file are links.
        let hi = |s: &str| t.join(format!("share/icons/hicolor/{s}/apps"));
        for d in ["48x48", "16x16", "32x32", "64x64", "24x24", "256x256"] {
            fs::create_dir_all(hi(d)).unwrap();
        }
        std::os::unix::fs::symlink(".", t.join("usr")).unwrap();
        std::os::unix::fs::symlink(
            "share/icons/hicolor/256x256/apps/app.png",
            t.join("app.png"),
        )
        .unwrap();
        std::os::unix::fs::symlink("app.png", t.join(".DirIcon")).unwrap();
        fs::write(hi("256x256").join("app.png"), data("ok-256-rgba.png")).unwrap();
        fs::write(hi("48x48").join("app.png"), data("ok-48-rgba.png")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", hi("16x16").join("app.png")).unwrap();
        fs::write(hi("32x32").join("app.png"), data("bad-text.png")).unwrap();
        fs::write(hi("24x24").join("app.png"), data("bad-nonsquare.png")).unwrap();
        fs::write(hi("64x64").join("app.png"), data("ok-48-rgba.png")).unwrap();
        let listing = |dir: &Path| -> Vec<String> {
            let mut v = Vec::new();
            let mut stack = vec![dir.to_path_buf()];
            while let Some(d) = stack.pop() {
                for e in fs::read_dir(&d).unwrap().flatten() {
                    v.push(e.path().strip_prefix(dir).unwrap().display().to_string());
                    if e.file_type().unwrap().is_dir() {
                        stack.push(e.path());
                    }
                }
            }
            v.sort();
            v
        };
        let before = listing(&t);
        let (found, notes) =
            find_appimage_icons(&panpak_core::treefs::Tree::open(&t).unwrap(), Some("app"));
        // Every picture, in the fixed order: what can be used is decided by `app_icon::choose`.
        let labels: Vec<&str> = found.iter().map(|i| i.label.as_str()).collect();
        let of = |s: &str| format!("usr/share/icons/hicolor/{s}/apps/app.png");
        let want = [
            ".DirIcon".to_string(),
            "app.png".into(),
            of("24x24"),
            of("256x256"),
            of("32x32"),
            of("48x48"),
            of("64x64"),
        ];
        assert_eq!(labels, want);
        assert_eq!(found[0].data, data("ok-256-rgba.png"), "the file as it is");
        assert_eq!(listing(&t), before, "nothing is written to the tree");
        // The entry of some apps names the file (Cura: `Icon=cura-icon.png`).
        let tree = panpak_core::treefs::Tree::open(&t).unwrap();
        for name in ["app.png", "app.svg", "app.xpm"] {
            let labels = |f: Vec<IconInput>| f.into_iter().map(|i| i.label).collect::<Vec<_>>();
            let as_file = labels(find_appimage_icons(&tree, Some(name)).0);
            assert_eq!(
                as_file,
                labels(find_appimage_icons(&tree, Some("app")).0),
                "{name}"
            );
        }
        // An icon whose name really has that end.
        fs::write(hi("48x48").join("other.svg.png"), data("ok-48-rgba.png")).unwrap();
        let whole = find_appimage_icons(&tree, Some("other.svg")).0;
        assert!(whole
            .iter()
            .any(|i| i.label.ends_with("/48x48/apps/other.svg.png")));
        assert!(
            notes
                .iter()
                .any(|n| n.contains("16x16") && n.contains("outside the tree")),
            "{notes:?}"
        );
        // No icon name and no .DirIcon: nothing, without an error.
        let empty = scratch("appimage-no-icons");
        let empty_fs = panpak_core::treefs::Tree::open(&empty).unwrap();
        assert_eq!(find_appimage_icons(&empty_fs, None).0.len(), 0);
        assert_eq!(find_appimage_icons(&empty_fs, Some("../x")).0.len(), 0);
        let _ = fs::remove_dir_all(&t);
        let _ = fs::remove_dir_all(&empty);
    }

    #[test]
    fn ownership_markers() {
        let l = Path::new("/home/u/.local/bin/org.x");
        let sh = dsk::launcher_sh("org.x", Path::new("/rt"), Path::new("/cur")).unwrap();
        assert!(launcher_is_ours(&sh, "org.x"));
        assert!(!launcher_is_ours(&sh, "org.y"));
        assert!(!launcher_is_ours("#!/bin/sh\necho mine\n", "org.x"));
        // Written before the marker existed.
        assert!(launcher_is_ours("#!/bin/sh\n# Generated by `panpak install`: do not edit.\n# Points to apps/<id>/current; x\n", "org.x"));
        let d = dsk::desktop_file(&dsk::Entry {
            app_id: "org.x",
            name: "X",
            launcher: l,
            schemes: &[],
            mime_types: &[],
            wm_class: None,
            panpak: None,
            icon: None,
            twin: false,
            protected: None,
            hidden: false,
            no_files: false,
        })
        .unwrap();
        assert!(desktop_is_ours(&d, "org.x", l));
        assert!(!desktop_is_ours(&d, "org.y", l));
        assert!(!desktop_is_ours(
            "[Desktop Entry]\nType=Application\nName=Mine\nExec=/bin/mine\n",
            "org.x",
            l
        ));
        let old = "[Desktop Entry]\nType=Application\nName=X\nExec=/home/u/.local/bin/org.x %U\nTerminal=false\nCategories=Utility;\nMimeType=application/x-panpak;\n";
        assert!(desktop_is_ours(old, "org.x", l));
    }

    #[test]
    fn a_runtime_in_use_is_replaced_by_a_rename() {
        let d = scratch("atomic");
        // The file in use is a copy of /bin/sh that waits for a line on a pipe that the test holds open: it runs until the test writes, whatever
        // the time. Not a copy of /bin/sleep: the Rust coreutils of Ubuntu check their command against the name in /proc/self/exe, which becomes
        // "sleep (deleted)" once the file is replaced, and a copy that reads it late exits at once. Named `sh` for BusyBox, which reads argv[0].
        let dest = d.join("sh");
        fs::copy("/bin/sh", &dest).unwrap();
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).unwrap();
        // Another test that forks while the file was open for writing makes the first exec fail with ETXTBSY: try again.
        let mut running = (0..50)
            .find_map(|_| {
                match std::process::Command::new(&dest)
                    .args(["-c", "read line && test \"$line\" = go"])
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                {
                    Ok(c) => Some(c),
                    Err(e) if e.raw_os_error() == Some(26) => {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        None
                    }
                    Err(e) => panic!("{e}"),
                }
            })
            .expect("the program starts");
        // Writing into the file in use fails; the rename does not.
        assert!(
            fs::OpenOptions::new().write(true).open(&dest).is_err(),
            "the test needs a busy file"
        );
        let new = d.join("new");
        fs::write(&new, "#!/bin/sh\necho 2\n").unwrap();
        install_file_atomically(&new, &dest, 0o755).unwrap();
        assert_eq!(fs::read_to_string(&dest).unwrap(), "#!/bin/sh\necho 2\n");
        assert_eq!(
            fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert!(
            running.try_wait().unwrap().is_none(),
            "the running copy goes on"
        );
        assert_eq!(
            fs::read_dir(&d)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains("panpak-tmp"))
                .count(),
            0
        );
        // The running copy still works after the replacement: it reads the line and ends well.
        use std::io::Write;
        let mut input = running.stdin.take().unwrap();
        input.write_all(b"go\n").unwrap();
        drop(input);
        assert!(
            running.wait().unwrap().success(),
            "the running copy ends well"
        );
    }

    #[test]
    fn write_replacing_refuses_links_and_foreign_files() {
        let d = scratch("write");
        let ours = |s: &str| s.contains("ours");
        let f = d.join("f");
        // New file, then an update of a file we wrote.
        write_replacing(&f, "ours 1\n", 0o755, "launcher", &ours).unwrap();
        write_replacing(&f, "ours 2\n", 0o755, "launcher", &ours).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "ours 2\n");
        assert_eq!(
            fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o755
        );
        // A file we did not write.
        fs::write(&f, "mine\n").unwrap();
        let e = write_replacing(&f, "ours 3\n", 0o755, "launcher", &ours).unwrap_err();
        assert_eq!(panpak_core::code_of(&e, ErrorCode::E0000), ErrorCode::E2001);
        assert_eq!(fs::read_to_string(&f).unwrap(), "mine\n");
        // A link, to a file or to nothing: refused, the target is untouched.
        let target = d.join("target");
        fs::write(&target, "ours target\n").unwrap();
        let l = d.join("l");
        std::os::unix::fs::symlink(&target, &l).unwrap();
        let e = write_replacing(&l, "new\n", 0o755, "launcher", &ours).unwrap_err();
        assert_eq!(panpak_core::code_of(&e, ErrorCode::E0000), ErrorCode::E2001);
        assert_eq!(fs::read_to_string(&target).unwrap(), "ours target\n");
        assert!(fs::symlink_metadata(&l).unwrap().file_type().is_symlink());
        let dangling = d.join("dangling");
        std::os::unix::fs::symlink(d.join("nowhere"), &dangling).unwrap();
        assert!(write_replacing(&dangling, "new\n", 0o755, "launcher", &ours).is_err());
        assert!(!d.join("nowhere").exists());
        // A directory.
        fs::create_dir(d.join("dir")).unwrap();
        assert!(write_replacing(&d.join("dir"), "new\n", 0o755, "launcher", &ours).is_err());
        // No temporary file is left behind.
        assert!(fs::read_dir(&d)
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().contains("panpak-tmp")));
        let _ = fs::remove_dir_all(&d);
    }
    #[test]
    fn convert_strings_cannot_add_keys_or_sections() {
        let evil = "x\"\n[permissions]\nnetwork = true\n#";
        let doc = format!(
            "[app]\nname = {}\nversion = {}\n",
            toml_str(evil),
            toml_str("1\\\"2")
        );
        let v: toml::Value = toml::from_str(&doc).unwrap();
        assert_eq!(v["app"]["name"].as_str(), Some(evil));
        assert_eq!(v["app"]["version"].as_str(), Some("1\\\"2"));
        assert!(v.get("permissions").is_none());
    }
    #[test]
    fn a_new_key_is_not_the_one_that_the_domain_confirmed() {
        let man: panpak_core::Manifest =
            toml::from_str("[app]\nid=\"org.x\"\nname=\"X\"\nversion=\"1\"\nentry=\"bin/x\"\n")
                .unwrap();
        let mut st = panpak_core::trust::State::default();
        st.roots = vec!["ed25519:aa".into()];
        st.confirmed = Some("example.org".into());
        take_key(&mut st, "ed25519:bb", "blake3:0", false, &man);
        assert_eq!((st.roots, st.confirmed), (vec!["ed25519:bb".into()], None));
    }
    #[test]
    fn append_to_tree_file_adds_the_text_keeps_the_mode_and_follows_no_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("panpak-append-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let tree = dir.join("tree");
        fs::create_dir_all(tree.join("etc")).unwrap();
        fs::write(tree.join("etc/rc"), "# (check yes)").unwrap();
        fs::set_permissions(tree.join("etc/rc"), fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", tree.join("etc/passwd-link")).unwrap();
        let add = dir.join("add.txt");
        fs::write(&add, "# Why.\n(check no)\n").unwrap();
        let mut tw = treewriter::TreeWriter::new(&tree).unwrap();
        append_to_tree_file(&mut tw, &tree, "etc/rc", &add).unwrap();
        assert_eq!(
            fs::read_to_string(tree.join("etc/rc")).unwrap(),
            "# (check yes)\n# Why.\n(check no)\n",
            "a newline is put between, the text is last"
        );
        assert_eq!(
            fs::metadata(tree.join("etc/rc"))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o640
        );
        assert!(
            append_to_tree_file(&mut tw, &tree, "etc/passwd-link", &add).is_err(),
            "a link is not followed"
        );
        assert!(append_to_tree_file(&mut tw, &tree, "etc/missing", &add).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
