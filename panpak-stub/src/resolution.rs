// SPDX-License-Identifier: MIT OR Apache-2.0
//! ABI-resolution-only cache in the trusted store (never trust/signature/sandbox).
//!
//! The key of an entry is made of: the package (its verified root and its `[abi]` fields), the
//! stub that runs (path, inode, size, change time), the kernel release and the system library
//! cache `/etc/ld.so.cache` (inode, size, change time). The entry also stores the identity (device,
//! inode, size, modification and change time) of every file the decision depends on: the files read,
//! the system copies of the libraries the package needs, also those not chosen, and the loader.
//! A hit costs the key and one `stat` per file, and no other process: the hit path never runs
//! `ldconfig` and never reads a library.
use anyhow::Result;
use panpak_core::{abi, Manifest};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const MAX_CACHE: u64 = 4 << 20;

/// What identifies a file: where it is and what it was when the decision was made.
#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    path: PathBuf,
    dev: u64,
    inode: u64,
    len: u64,
    mtime: i64,
    mtime_ns: i64,
    ctime: i64,
    ctime_ns: i64,
}

impl Stamp {
    /// Follows symbolic links: a link moved to another file changes the identity.
    fn read(path: &Path) -> Result<Self> {
        let m = fs::metadata(path)?;
        Ok(Self {
            path: path.into(),
            dev: m.dev(),
            inode: m.ino(),
            len: m.len(),
            mtime: m.mtime(),
            mtime_ns: m.mtime_nsec(),
            ctime: m.ctime(),
            ctime_ns: m.ctime_nsec(),
        })
    }
}

struct Cached {
    key: String,
    loader: Option<PathBuf>,
    ld_path: Vec<PathBuf>,
    own_folder_first: bool,
    stamps: Vec<Stamp>,
}

/// The entry as text, one line per item (a text format that is read in microseconds, where TOML
/// took tens of milliseconds for the thousand files of a large app). None if a path cannot be written
/// on one line.
fn encode(c: &Cached) -> Option<String> {
    let one_line = |p: &Path| p.to_str().filter(|t| !t.contains('\n')).map(str::to_string);
    let mut out = format!("panpak-abi-cache 1\nkey {}\n", c.key);
    match &c.loader {
        Some(l) => out += &format!("loader {}\n", one_line(l)?),
        None => out += "loader -\n",
    }
    if c.own_folder_first {
        out += "own-folder-first\n";
    }
    for d in &c.ld_path {
        out += &format!("ld {}\n", one_line(d)?);
    }
    for s in &c.stamps {
        out += &format!(
            "s {} {} {} {} {} {} {} {}\n",
            s.dev,
            s.inode,
            s.len,
            s.mtime,
            s.mtime_ns,
            s.ctime,
            s.ctime_ns,
            one_line(&s.path)?
        );
    }
    Some(out)
}

fn decode(text: &str) -> Option<Cached> {
    let mut lines = text.lines();
    if lines.next()? != "panpak-abi-cache 1" {
        return None;
    }
    let key = lines.next()?.strip_prefix("key ")?.to_string();
    let loader = match lines.next()?.strip_prefix("loader ")? {
        "-" => None,
        l => Some(PathBuf::from(l)),
    };
    let (mut ld_path, mut stamps, mut own_folder_first) = (Vec::new(), Vec::new(), false);
    for line in lines {
        if line == "own-folder-first" {
            own_folder_first = true;
            continue;
        }
        if let Some(d) = line.strip_prefix("ld ") {
            ld_path.push(PathBuf::from(d));
            continue;
        }
        let mut f = line.strip_prefix("s ")?.splitn(8, ' ');
        let mut n = || f.next()?.parse::<i64>().ok();
        let (dev, inode, len, mtime, mtime_ns, ctime, ctime_ns) =
            (n()?, n()?, n()?, n()?, n()?, n()?, n()?);
        stamps.push(Stamp {
            path: PathBuf::from(f.next()?),
            dev: dev as u64,
            inode: inode as u64,
            len: len as u64,
            mtime,
            mtime_ns,
            ctime,
            ctime_ns,
        });
    }
    Some(Cached {
        key,
        loader,
        ld_path,
        own_folder_first,
        stamps,
    })
}

/// The identity of a file as text, or "none" if it is not there.
fn identity(p: &Path) -> String {
    match fs::metadata(p) {
        Ok(m) => format!(
            "{}:{}:{}:{}.{}",
            m.dev(),
            m.ino(),
            m.len(),
            m.ctime(),
            m.ctime_nsec()
        ),
        Err(_) => "none".to_string(),
    }
}

/// Everything the key is made of; the pieces are passed in so that a test can change one.
struct KeyParts<'a> {
    root: &'a str,
    abi_toml: &'a str,
    entry: &'a str,
    stub: &'a str,
    kernel: &'a [u8],
    ld_cache: &'a str,
}

fn cache_key(p: &KeyParts) -> String {
    let mut h = blake3::Hasher::new();
    for part in [
        p.root.as_bytes(),
        p.abi_toml.as_bytes(),
        p.entry.as_bytes(),
        p.stub.as_bytes(),
        p.kernel,
        p.ld_cache.as_bytes(),
    ] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    h.finalize().to_hex().to_string()
}

/// The plan of a cached decision, when the key matches and no file it depends on changed. No file of the tree is looked at: a record that
/// names one below `tree` (other than the tree itself) is not used. The files of the tree are read only through `treefs`; the tree is read-only
/// and named by its root, and a change made to it by hand after install is outside the threat model (THREAT-MODEL.md, KL-18).
fn load(path: &Path, key: &str, tree: &Path) -> Option<abi::Plan> {
    if fs::metadata(path).ok()?.len() > MAX_CACHE {
        return None;
    }
    let cached = decode(&fs::read_to_string(path).ok()?)?;
    if cached.key != key || cached.stamps.is_empty() {
        return None;
    }
    if cached
        .stamps
        .iter()
        .any(|s| s.path != tree && s.path.starts_with(tree))
    {
        return None;
    }
    for stamp in &cached.stamps {
        if Stamp::read(&stamp.path).ok().as_ref() != Some(stamp) {
            return None;
        }
    }
    Some(abi::Plan {
        loader: cached.loader,
        ld_path: cached.ld_path,
        own_folder_first: cached.own_folder_first,
    })
}

/// The system library inventory: `ldconfig -p`, or None if it is missing or empty (musl, minimal
/// systems): then nothing is cached, and the scan of the library folders stays fresh.
fn host_inventory() -> Option<std::collections::HashMap<String, PathBuf>> {
    let map = abi::parse_ldconfig(&abi::ldconfig_output()?);
    (!map.is_empty()).then_some(map)
}

pub fn resolve(
    store: &Path,
    _package: &Path,
    root: &str,
    tree: &Path,
    man: &Manifest,
) -> Result<abi::Plan> {
    let kernel = fs::read("/proc/sys/kernel/osrelease")?;
    let stub = std::env::current_exe()
        .map(|p| identity(&p))
        .unwrap_or_default();
    resolve_in(
        store,
        root,
        tree,
        man,
        &kernel,
        &stub,
        &identity(Path::new("/etc/ld.so.cache")),
        host_inventory,
    )
}

/// `resolve` with the identity of the stub, the kernel, the library cache and the inventory of the
/// system libraries given by the caller.
#[allow(clippy::too_many_arguments)]
fn resolve_in(
    store: &Path,
    root: &str,
    tree: &Path,
    man: &Manifest,
    kernel: &[u8],
    stub: &str,
    ld_cache: &str,
    inventory: impl Fn() -> Option<std::collections::HashMap<String, PathBuf>>,
) -> Result<abi::Plan> {
    // `[host].glibc` decides the side of a carried glibc family (PANPAK-FORMAT.md §7.7): it is part of the key with `[abi]`.
    let mut abi_toml = man
        .abi
        .as_ref()
        .map(|a| toml::to_string(a).unwrap_or_default())
        .unwrap_or_default();
    if let Some(g) = man.host.as_ref().and_then(|h| h.glibc.as_deref()) {
        abi_toml.push_str(&format!("\n[host] glibc={g}"));
    }
    let key = std::env::var_os("PANPAK_NO_ABI_CACHE").is_none().then(|| {
        cache_key(&KeyParts {
            root,
            abi_toml: &abi_toml,
            entry: &man.app.entry,
            stub,
            kernel,
            ld_cache,
        })
    });
    let cache_dir = store.join("abi-cache");
    let cache_path = key
        .as_ref()
        .map(|key| cache_dir.join(format!("{key}.toml")));
    let checked = std::time::Instant::now();
    if let (Some(key), Some(path)) = (&key, &cache_path) {
        if let Some(plan) = load(path, key, tree) {
            trace(&format!(
                "hit (key and files checked in {} us)",
                checked.elapsed().as_micros()
            ));
            return Ok(plan);
        }
    }
    trace("miss");
    let t_i = std::time::Instant::now();
    let inv = inventory();
    trace(&format!("host inventory: {} us", t_i.elapsed().as_micros()));
    // Without a reliable host inventory nothing is cached.
    let cacheable = inv.is_some();
    let host = inv.unwrap_or_else(abi::host_libs);
    let t_b = std::time::Instant::now();
    let tree_fs = panpak_core::treefs::Tree::open(tree)?;
    // A converted tree's own glibc is left out when the system's is enough (PANPAK-FORMAT.md §7.9).
    let bundled = abi::bundled_for_start(&tree_fs, man, &host);
    trace(&format!(
        "bundled inventory of the tree: {} us",
        t_b.elapsed().as_micros()
    ));
    let key = key.filter(|_| cacheable);
    let cache_path = cache_path.filter(|_| cacheable);
    let started = std::time::Instant::now();
    let mut files = abi::InfoCache::for_tree(tree_fs.clone());
    // The libraries the manifest names and those the chosen ones need, the rules with the C++ runtime choice, then the symbol check: a
    // library whose other copy defines a symbol that nothing defines changes source, with its family, until a fixed point. The result is
    // cached below, so this runs once per package, kernel and library inventory.
    let resolution =
        abi::resolve_tree(&mut files, Path::new("/"), tree, man, &host, &bundled, &[])?;
    trace(&format!(
        "resolved in {} ms, {} steps, {} libraries changed",
        started.elapsed().as_millis(),
        resolution.steps,
        resolution.changed.len()
    ));
    let decisions = &resolution.decisions;
    if panpak_core::debug_enabled() && !resolution.changed.is_empty() {
        eprintln!(
            "panpak: libraries taken from their other copy so that every symbol is defined: {}",
            resolution.changed.join(", ")
        );
    }
    // PANPAK-FORMAT.md §7, rule 4: printed whenever the resolution is computed (at `prepare`, so during `install`, `update` and `repair`, and
    // at a start whose cached decision no longer holds), not only with PANPAK_DEBUG. The files and symbols are in `panpak doctor`.
    if let Some(line) = missing_symbols_warning(man, resolution.diagnosis.missing.len()) {
        eprintln!("{line}");
    }
    let t_a = std::time::Instant::now();
    // The folders of the programs (the report of the modules lists the programs): `/$ORIGIN` goes in front only when their libraries are the chosen ones.
    let program_dirs: Vec<PathBuf> = panpak_core::modules::load_from_tree(tree, man)
        .ok()
        .flatten()
        .map(|r| {
            let mut d: Vec<PathBuf> = r
                .programs
                .iter()
                .map(|p| {
                    Path::new(p)
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_default()
                })
                .collect();
            d.sort();
            d.dedup();
            d
        })
        .unwrap_or_default();
    let plan = abi::apply(
        store,
        root,
        &tree_fs,
        decisions,
        &resolution.farm,
        &bundled,
        &program_dirs,
    )?;
    trace(&format!("farm made: {} us", t_a.elapsed().as_micros()));
    if let (Some(key), Some(path)) = (key, cache_path) {
        // Every file the decision depends on, plus the farm links and the folders of the plan:
        // a replaced or deleted link, or a system library updated in place, is a miss.
        // The tree is read-only and named by its root (a change made to it by hand is outside the threat model, KL-18), so only the
        // system files count, with the tree and the farm folder (a replaced or deleted link changes the folder).
        let mut paths: HashSet<PathBuf> = resolution
            .inputs
            .iter()
            .filter(|p| !p.starts_with(tree))
            .cloned()
            .collect();
        paths.insert(tree.to_path_buf());
        paths.insert(store.join("farms").join(root));
        for (_, source) in decisions {
            let p = abi::source_path(tree, source);
            if !p.starts_with(tree) {
                paths.insert(p);
            }
        }
        if let Some(loader) = plan.loader.as_ref().filter(|l| !l.starts_with(tree)) {
            paths.insert(loader.clone());
        }
        let mut list: Vec<&PathBuf> = paths.iter().collect();
        list.sort();
        // A file that cannot be read now (a system library that is listed but gone) is left out:
        // it is not a reason to skip the cache.
        let stamps: Vec<Stamp> = list
            .into_iter()
            .filter_map(|p| Stamp::read(p).ok())
            .collect();
        let record = Cached {
            key,
            loader: plan.loader.clone(),
            ld_path: plan.ld_path.clone(),
            own_folder_first: plan.own_folder_first,
            stamps,
        };
        // Optional cache: full/RO disk must not block a valid resolution.
        if let Some(text) = encode(&record) {
            let _ = (|| -> Result<()> {
                fs::create_dir_all(&cache_dir)?;
                let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
                fs::write(&tmp, text)?;
                fs::rename(tmp, path)?;
                Ok(())
            })();
        }
    }
    Ok(plan)
}

fn trace(state: &str) {
    if std::env::var_os("PANPAK_ABI_TRACE").is_some() {
        eprintln!("panpak: ABI cache {state}");
    }
}

/// The warning of a resolution that leaves `missing` symbols that the app or its libraries need defined by no chosen library
/// (PANPAK-FORMAT.md §7, rule 4): one line with the name of the app and the count; `panpak doctor <app id>` shows the files and symbols.
/// Nothing when every symbol is defined.
fn missing_symbols_warning(man: &Manifest, missing: usize) -> Option<String> {
    (missing > 0).then(|| {
        format!(
            "panpak: WARNING: {} may stop on this system: {missing} functions it needs were not found in its libraries. Details: panpak doctor {}",
            man.app.name, man.app.id
        )
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_symbols_are_said_without_the_debug_variable() {
        // Rule 4 of §7: the warning has no condition but the missing symbols (no PANPAK_DEBUG): nothing when every symbol is defined, else
        // one line with the name, the count and the command that shows the details.
        let man: panpak_core::Manifest = toml::from_str(
            "[app]\nid = \"org.example.Edit\"\nname = \"Edit\"\nversion = \"1\"\nentry = \"bin/edit\"\n",
        )
        .unwrap();
        assert_eq!(super::missing_symbols_warning(&man, 0), None);
        assert_eq!(
            super::missing_symbols_warning(&man, 7).as_deref(),
            Some("panpak: WARNING: Edit may stop on this system: 7 functions it needs were not found in its libraries. Details: panpak doctor org.example.Edit")
        );
    }

    use super::*;
    use std::{collections::HashMap, process::Command};

    fn parts<'a>(
        root: &'a str,
        kernel: &'a [u8],
        stub: &'a str,
        ld_cache: &'a str,
    ) -> KeyParts<'a> {
        KeyParts {
            root,
            abi_toml: "needs=[\"a\"]",
            entry: "bin/app",
            stub,
            kernel,
            ld_cache,
        }
    }

    #[test]
    fn the_key_follows_every_part_of_it() {
        let base = cache_key(&parts("r1", b"k1", "s1", "c1"));
        assert_eq!(base, cache_key(&parts("r1", b"k1", "s1", "c1")));
        for other in [
            parts("r2", b"k1", "s1", "c1"),
            parts("r1", b"k2", "s1", "c1"),
            parts("r1", b"k1", "s2", "c1"),
            parts("r1", b"k1", "s1", "c2"),
        ] {
            assert_ne!(base, cache_key(&other));
        }
        let mut p = parts("r1", b"k1", "s1", "c1");
        p.abi_toml = "needs=[\"b\"]";
        assert_ne!(base, cache_key(&p));
        p = parts("r1", b"k1", "s1", "c1");
        p.entry = "bin/other";
        assert_ne!(base, cache_key(&p));
        // The parts are length-prefixed: moving a byte from one to the next changes the key.
        assert_ne!(
            cache_key(&parts("ab", b"c", "s", "x")),
            cache_key(&parts("a", b"bc", "s", "x"))
        );
    }

    #[test]
    fn a_stamp_changes_when_the_file_is_replaced_or_touched() {
        let dir = std::env::temp_dir().join(format!("panpak-stamp-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let lib = dir.join("lib");
        fs::write(&lib, b"library").unwrap();
        let first = Stamp::read(&lib).unwrap();
        assert_eq!(first, Stamp::read(&lib).unwrap());
        // In place, same size: the change time moves.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&lib, b"LIBRARY").unwrap();
        assert_ne!(first, Stamp::read(&lib).unwrap());
        // Replaced by rename: another inode.
        let second = Stamp::read(&lib).unwrap();
        let tmp = dir.join("new");
        fs::write(&tmp, b"LIBRARY").unwrap();
        fs::rename(&tmp, &lib).unwrap();
        assert_ne!(second, Stamp::read(&lib).unwrap());
        // A link follows its target: moving the link changes the identity.
        let link = dir.join("link");
        std::os::unix::fs::symlink(&lib, &link).unwrap();
        let before = Stamp::read(&link).unwrap();
        let other = dir.join("other");
        fs::write(&other, b"other").unwrap();
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&other, &link).unwrap();
        assert_ne!(before.inode, Stamp::read(&link).unwrap().inode);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_entry_is_a_miss_when_a_file_changes_and_garbage_is_a_miss() {
        let dir = std::env::temp_dir().join(format!("panpak-cache-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let lib = dir.join("lib with space");
        fs::write(&lib, b"library").unwrap();
        let farm = dir.join("farm");
        fs::create_dir_all(&farm).unwrap();
        let path = dir.join("cache");
        let rec = Cached {
            key: "k".into(),
            loader: Some(lib.clone()),
            ld_path: vec![dir.clone()],
            own_folder_first: true,
            stamps: vec![Stamp::read(&lib).unwrap(), Stamp::read(&farm).unwrap()],
        };
        let text = encode(&rec).unwrap();
        // The text format round-trips, including a path with a space.
        let back = decode(&text).unwrap();
        assert_eq!(
            (
                back.key.as_str(),
                back.loader.as_deref(),
                back.ld_path.len(),
                back.own_folder_first,
                back.stamps.len()
            ),
            ("k", Some(lib.as_path()), 1, true, 2)
        );
        assert_eq!(back.stamps[0], rec.stamps[0]);
        fs::write(&path, &text).unwrap();
        assert!(load(&path, "k", Path::new("/nonexistent-tree")).is_some());
        assert!(load(&path, "other", Path::new("/nonexistent-tree")).is_none());
        // A change to the farm folder (a link replaced or deleted) is a miss.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(farm.join("libx.so"), b"x").unwrap();
        assert!(load(&path, "k", Path::new("/nonexistent-tree")).is_none());
        let rec = Cached {
            key: "k".into(),
            loader: None,
            ld_path: vec![],
            own_folder_first: false,
            stamps: vec![Stamp::read(&lib).unwrap()],
        };
        fs::write(&path, encode(&rec).unwrap()).unwrap();
        assert!(load(&path, "k", Path::new("/nonexistent-tree")).is_some());
        // A record that names a file of the tree is not used: no file of the tree is looked at outside `treefs`.
        assert!(load(&path, "k", &dir).is_none());
        fs::write(&lib, b"changed").unwrap();
        assert!(load(&path, "k", Path::new("/nonexistent-tree")).is_none());
        // Garbage and a path with a newline are not entries.
        for bad in [
            "",
            "garbage",
            "panpak-abi-cache 2\nkey k\n",
            "panpak-abi-cache 1\nkey k\nloader -\nx nonsense\n",
            "panpak-abi-cache 1\nkey k\nloader -\ns 1 2 3\n",
        ] {
            assert!(
                decode(bad).is_none() || decode(bad).unwrap().stamps.is_empty(),
                "{bad:?}"
            );
        }
        let nl = Cached {
            key: "k".into(),
            loader: Some(PathBuf::from("a\nb")),
            ld_path: vec![],
            own_folder_first: false,
            stamps: vec![],
        };
        assert!(encode(&nl).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Stops the test at once when the pinned Zig is not found, with what `scripts/zig-env.sh` says: where it looked and the command that
    /// makes it. The search is the one of every script (through `scripts/zig-cc`), asked once.
    fn zig_found(root: &Path) {
        static FOUND: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
        let found = FOUND.get_or_init(|| {
            match Command::new(root.join("scripts/zig-cc"))
                .arg("--version")
                .output()
            {
                Ok(o) if o.status.success() => Ok(()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).into_owned()),
                Err(e) => Err(format!("scripts/zig-cc: {e}")),
            }
        });
        if let Err(why) = found {
            panic!("Zig is missing, so this test cannot run (this is not a defect of the code):\n{why}");
        }
    }

    fn zig_cc(dir: &Path, args: &[&str]) -> bool {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        zig_found(&root);
        Command::new(root.join("scripts/zig-cc"))
            .env("PANPAK_ZIG_TARGET", "x86_64-linux-gnu.2.28")
            .current_dir(dir)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// A system library that is replaced after the first resolution changes the decision, and the
    /// next resolution sees it instead of answering from the cache. The libraries are small ones made
    /// with Zig; the system inventory is a folder of the test, so nothing real is touched.
    #[test]
    fn replacing_a_system_library_forces_a_new_resolution() {
        let dir = std::env::temp_dir().join(format!("panpak-resolve-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["host", "tree/lib", "tree/bin", "store"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let w = |f: &str, t: &str| fs::write(dir.join(f), t).unwrap();
        w("bglib.c", "int g_old(void) { return 1; }\n");
        w("hglib1.c", "int g_old(void) { return 1; }\n");
        w(
            "hglib2.c",
            "int g_old(void) { return 1; }\nint g_new(void) { return 2; }\n",
        );
        w(
            "gobj.c",
            "int g_new(void);\nint gobj_fn(void) { return g_new() + 10; }\n",
        );
        w(
            "px.c",
            "int gobj_fn(void);\nint px_fn(void) { return gobj_fn() + 100; }\n",
        );
        w("main.c", "int px_fn(void);\nint g_old(void);\nint main(void) { return px_fn() + g_old() == 0; }\n");
        let so = ["-shared", "-fPIC", "-Wl,-z,now"];
        let cc = |extra: &[&str]| zig_cc(&dir, &[so.as_slice(), extra].concat());
        let built = cc(&[
            "-Wl,-soname,libfoo.so.1",
            "-o",
            "tree/lib/libfoo.so.1",
            "bglib.c",
        ]) && cc(&[
            "-Wl,-soname,libfoo.so.1",
            "-o",
            "host/libfoo.so.1",
            "hglib1.c",
        ]) && cc(&[
            "-Wl,-soname,libbar.so.1",
            "-o",
            "host/libbar.so.1",
            "gobj.c",
            "host/libfoo.so.1",
        ]) && cc(&[
            "-Wl,-soname,libpx.so.1",
            "-o",
            "host/libpx.so.1",
            "px.c",
            "host/libbar.so.1",
        ]) && zig_cc(
            &dir,
            &[
                "-o",
                "tree/bin/app",
                "main.c",
                "host/libpx.so.1",
                "tree/lib/libfoo.so.1",
                "-Wl,-z,now",
            ],
        );
        if !built || !Path::new("/lib64/ld-linux-x86-64.so.2").exists() {
            crate::testutil::skip(
                "Zig cannot be run (set PANPAK_ZIG) or no glibc at the usual place",
            );
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        let man: Manifest = toml::from_str(&format!(
            "[app]\nid=\"org.example.t\"\nname=\"T\"\nversion=\"1\"\nentry=\"bin/app\"\n[abi]\nneeds=[\"libfoo.so.1\",\"libpx.so.1\"]\n[update]\nkey=\"ed25519:{}\"\n",
            "0".repeat(64)
        ))
        .unwrap();
        let inventory = || -> Option<HashMap<String, PathBuf>> {
            // The glibc libraries are the real ones (read only); the others are the test's.
            let mut map: HashMap<String, PathBuf> = abi::host_libs()
                .into_iter()
                .filter(|(n, _)| {
                    n.starts_with("lib")
                        && (n.starts_with("libc.so")
                            || n.starts_with("libm.so")
                            || n.starts_with("libpthread")
                            || n.starts_with("libdl.so")
                            || n.starts_with("librt.so")
                            || n.starts_with("libutil.so")
                            || n.starts_with("libresolv.so"))
                        || n.starts_with("ld-linux")
                })
                .collect();
            map.extend([
                ("libfoo.so.1".to_string(), dir.join("host/libfoo.so.1")),
                ("libbar.so.1".to_string(), dir.join("host/libbar.so.1")),
                ("libpx.so.1".to_string(), dir.join("host/libpx.so.1")),
            ]);
            Some(map)
        };
        let store = dir.join("store");
        let tree = dir.join("tree");
        let go = || {
            resolve_in(
                &store, "root", &tree, &man, b"6.0", "stub1", "ldcache1", inventory,
            )
            .unwrap()
        };
        let glib_link = store.join("farms/root/libfoo.so.1");
        let entries = || {
            fs::read_dir(store.join("abi-cache"))
                .map(|r| r.count())
                .unwrap_or(0)
        };
        // First: the system libglib lacks g_new, so no copy fixes it: the included libglib stays.
        go();
        assert_eq!(
            fs::read_link(&glib_link).unwrap(),
            Path::new("../../../tree/lib/libfoo.so.1"),
            "a bundled library is named relative to the farm"
        );
        assert_eq!(
            fs::canonicalize(&glib_link).unwrap(),
            fs::canonicalize(tree.join("lib/libfoo.so.1")).unwrap()
        );
        assert_eq!(entries(), 1);
        // Again: answered from the cache, nothing new is written.
        go();
        assert_eq!(entries(), 1);
        // The system libglib is updated (a new file, as a package manager does): the cache no longer
        // answers, the decision is made again and the system copy is taken.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(zig_cc(
            &dir,
            &[
                so.as_slice(),
                &[
                    "-Wl,-soname,libfoo.so.1",
                    "-o",
                    "host/libfoo.so.1.new",
                    "hglib2.c"
                ]
            ]
            .concat()
        ));
        fs::rename(
            dir.join("host/libfoo.so.1.new"),
            dir.join("host/libfoo.so.1"),
        )
        .unwrap();
        go();
        assert_eq!(
            fs::read_link(&glib_link).unwrap(),
            dir.join("host/libfoo.so.1")
        );
        // A change of the stub or of the library cache is a new key.
        resolve_in(
            &store, "root", &tree, &man, b"6.0", "stub2", "ldcache1", inventory,
        )
        .unwrap();
        resolve_in(
            &store, "root", &tree, &man, b"6.0", "stub2", "ldcache2", inventory,
        )
        .unwrap();
        assert_eq!(entries(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A program that the entry does not run (a secondary program, PANPAK-FORMAT.md §7.2) may lack a library: the app starts. When the library arrives on the
    /// system (a package manager runs `ldconfig`, which changes `/etc/ld.so.cache`), the next start resolves again and the farm links it, without installing the app
    /// again. A library copied by hand, with the same `ld.so.cache`, is seen only at the next change of the cache. A main program that lacks a library stops the
    /// start, as before.
    #[test]
    fn a_library_of_a_secondary_program_of_a_conversion_may_be_missing_and_is_linked_when_it_arrives(
    ) {
        let dir = std::env::temp_dir().join(format!("panpak-secondary-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in [
            "later",
            "tree/bin",
            "tree/.panpak",
            "main/bin",
            "main/.panpak",
            "store",
        ] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::write(dir.join("extra.c"), "int extra(void) { return 1; }\n").unwrap();
        fs::write(dir.join("app.c"), "int main(void) { return 0; }\n").unwrap();
        fs::write(
            dir.join("helper.c"),
            "int extra(void);\nint main(void) { return extra() == 0; }\n",
        )
        .unwrap();
        let built = zig_cc(
            &dir,
            &[
                "-shared",
                "-fPIC",
                "-Wl,-soname,libextra.so.1",
                "-o",
                "later/libextra.so.1",
                "extra.c",
            ],
        ) && zig_cc(&dir, &["-o", "tree/bin/app", "app.c"])
            && zig_cc(
                &dir,
                &["-o", "tree/bin/helper", "helper.c", "later/libextra.so.1"],
            );
        if !built || !Path::new("/lib64/ld-linux-x86-64.so.2").exists() {
            crate::testutil::skip(
                "Zig cannot be run (set PANPAK_ZIG) or no glibc at the usual place",
            );
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        for f in ["bin/app", "bin/helper"] {
            fs::copy(dir.join("tree").join(f), dir.join("main").join(f)).unwrap();
        }
        let elfs = |helper_main: bool| {
            let files = vec![
                panpak_core::modules::ElfFile {
                    path: "bin/app".into(),
                    is_program: true,
                    needs: vec!["libc.so.6".into()],
                },
                panpak_core::modules::ElfFile {
                    path: "bin/helper".into(),
                    is_program: true,
                    needs: vec!["libc.so.6".into(), "libextra.so.1".into()],
                },
            ];
            let main: Vec<String> = if helper_main {
                vec![]
            } else {
                vec!["bin/app".into()]
            };
            panpak_core::modules::make(&files, &HashMap::new(), &main).render()
        };
        // The tree whose entry runs `bin/app` only (form 2), and one where every program is main (form 1). A conversion has `[origin]`
        // (PANPAK-FORMAT.md §7.9); a package built from source has not.
        let manifest = |tree: &str, report: String, converted: bool| -> Manifest {
            fs::write(dir.join(tree).join(".panpak/modules"), &report).unwrap();
            let origin = if converted {
                format!("[origin]\nconverted_from=\"S.AppImage\"\nversion=\"1\"\nsha256=\"{}\"\nsigned_by_upstream=false\n", "ab".repeat(32))
            } else {
                String::new()
            };
            toml::from_str(&format!(
                "[app]\nid=\"org.example.s\"\nname=\"S\"\nversion=\"1\"\nentry=\"bin/app\"\n[abi]\nneeds=[\"libc.so.6\",\"libextra.so.1\"]\nmodules=\"{}\"\n[update]\nkey=\"ed25519:{}\"\n{origin}",
                panpak_core::modules::hash(report.as_bytes()),
                "0".repeat(64)
            ))
            .unwrap()
        };
        let report = elfs(false);
        assert!(report.starts_with("panpak modules 2\n"), "{report}");
        let man = manifest("tree", report.clone(), true);
        let man_built = manifest("tree", report, false);
        let man_all = manifest("main", elfs(true), true);
        let inventory = |with_extra: bool| {
            let dir = dir.clone();
            move || -> Option<HashMap<String, PathBuf>> {
                let mut map: HashMap<String, PathBuf> = abi::host_libs()
                    .into_iter()
                    .filter(|(n, _)| n.starts_with("libc.so") || n.starts_with("ld-linux"))
                    .collect();
                if with_extra {
                    map.insert("libextra.so.1".into(), dir.join("later/libextra.so.1"));
                }
                Some(map)
            }
        };
        let store = dir.join("store");
        let tree = dir.join("tree");
        let link = store.join("farms/root/libextra.so.1");
        // A package built from source: the library of the secondary program is required, and the start stops with it named.
        let Err(e) = resolve_in(
            &store,
            "root-built",
            &tree,
            &man_built,
            b"6.0",
            "stub",
            "cache1",
            inventory(false),
        ) else {
            panic!("a built package without the library of its secondary program was resolved");
        };
        let e = format!("{e:#}");
        assert!(
            e.contains("libextra.so.1 missing on the host and not included in the tree"),
            "{e}"
        );
        // The library is nowhere: the app starts, and the farm has no link for it.
        resolve_in(
            &store,
            "root",
            &tree,
            &man,
            b"6.0",
            "stub",
            "cache1",
            inventory(false),
        )
        .unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        // The library is copied to the system by hand, without `ldconfig`: the same cache, the same decision (the limit that PANPAK-FORMAT.md §7.2 writes).
        resolve_in(
            &store,
            "root",
            &tree,
            &man,
            b"6.0",
            "stub",
            "cache1",
            inventory(true),
        )
        .unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        // A package manager installs it and runs `ldconfig`: the cache changes, and the next start links it.
        resolve_in(
            &store,
            "root",
            &tree,
            &man,
            b"6.0",
            "stub",
            "cache2",
            inventory(true),
        )
        .unwrap();
        assert_eq!(
            fs::read_link(&link).unwrap(),
            dir.join("later/libextra.so.1")
        );
        // A main program that lacks the library: the start stops, with the library named.
        let Err(e) = resolve_in(
            &store,
            "root2",
            &dir.join("main"),
            &man_all,
            b"6.0",
            "stub",
            "cache1",
            inventory(false),
        ) else {
            panic!("a main program without its library was resolved");
        };
        let e = format!("{e:#}");
        assert!(
            e.contains("libextra.so.1 missing on the host and not included in the tree"),
            "{e}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
