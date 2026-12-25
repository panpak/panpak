// SPDX-License-Identifier: MIT OR Apache-2.0
//! `panpak floor-check`: would a package start on the floor systems? Not listed in the help; a check of the CI for developers (decision 0011, D3).
//!
//! It opens a package file and resolves it against the copy of a system's libraries (a folder with that system's `/usr`, `/lib*` and
//! `/etc/ld.so.cache`), with the code of the start (`abi::resolve_tree`): the same rules and the same symbol check. Then it says what is missing.
//!
//! The package is not trusted: its signature is not checked against any key. The command only reads it. The index is checked against its root
//! hash and every chunk against its hash; the files are written without any execute bit in a private folder that is removed at the end, and are
//! read only by the ELF reader of `panpak_core`. Nothing of the package is started, and no other program is run on its files (the only program
//! run is `ldconfig`, on the library cache of the floor system).
//!
//! Exit codes: 0 every floor system passes, 1 some does not, 2 a wrong use or a file that cannot be read.

use crate::{outfile, treewriter};
use anyhow::{bail, ensure, Context, Result};
use panpak_core::abi::{self, Source};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};

const USAGE: &str = "usage: panpak floor-check <package> --root <folder>... [--family-libc <libc.so.6>]\n       panpak floor-check --system-glibc [--root <folder>]";

/// The paths listed after "Asked by:", at most.
const MAX_ASKERS: usize = 4;

/// The folders where the gconv modules of a system are (Debian and Ubuntu, then Fedora and AlmaLinux).
const GCONV_DIRS: [&str; 2] = ["/usr/lib/x86_64-linux-gnu/gconv", "/usr/lib64/gconv"];

/// Run the command with the arguments after `floor-check`; returns the exit code.
pub fn main(args: &[String]) -> i32 {
    match run(args) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => {
            outfile::interrupt::wait_if_asked();
            eprintln!("panpak floor-check: {e:#}");
            2
        }
    }
}

fn run(args: &[String]) -> Result<bool> {
    let (mut package, mut roots, mut family_libc, mut system_glibc) =
        (None, Vec::new(), None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => roots.push(PathBuf::from(it.next().context(USAGE)?)),
            "--family-libc" => family_libc = Some(PathBuf::from(it.next().context(USAGE)?)),
            "--system-glibc" => system_glibc = true,
            x if x.starts_with('-') || package.is_some() => bail!("{USAGE}"),
            x => package = Some(PathBuf::from(x)),
        }
    }
    if system_glibc {
        // The glibc of a system, as install reads it: the CI compares it with `ldd --version`.
        ensure!(package.is_none() && roots.len() <= 1, "{USAGE}");
        let root = roots.pop().unwrap_or_else(|| PathBuf::from("/"));
        // The copy of another system is read through it: opened here once, so that a filter that refuses openat2 is PANPAK-E2010, not "none".
        if root != Path::new("/") {
            panpak_core::treefs::Tree::open_in_root(&root)?;
        }
        println!(
            "{}",
            panpak_core::host::glibc_of(&root).unwrap_or_else(|| "none".into())
        );
        return Ok(true);
    }
    let package = package.context(USAGE)?;
    ensure!(!roots.is_empty(), "{USAGE}");
    for r in &roots {
        ensure!(r.is_dir(), "{}: not a folder", r.display());
        // Each floor system is read through it (`host_libs_in`, `glibc_of`): opened here once, so that a filter that refuses openat2 is
        // PANPAK-E2010, not "no libraries found".
        panpak_core::treefs::Tree::open_in_root(r)?;
    }
    let work = treewriter::work_dir(dirs::cache_dir().as_deref(), "floor-check")?;
    outfile::HeldDir::abandoned(&work, false);
    let tmp = outfile::HeldDir::new_in(&work)?;
    let tree = tmp.path().join("tree");
    let man = unpack(&package, &tree)?;
    let bundled = abi::bundled_libs(&panpak_core::treefs::Tree::open(&tree)?);
    let mut passed = 0;
    for root in &roots {
        if check_root(root, &tree, &man, &bundled, family_libc.as_deref())? {
            passed += 1;
        }
    }
    println!(
        "floor check: {passed} of {} floor systems pass",
        roots.len()
    );
    Ok(passed == roots.len())
}

/// Write the files of the package at `path` into `tree` (a folder that does not exist yet): folders, then files without any execute bit, then
/// links; a link that leads out of the tree is taken out. Returns the manifest.
fn unpack(path: &Path, tree: &Path) -> Result<panpak_core::Manifest> {
    let mut opened = panpak_core::record::open_verified(path)?;
    ensure!(
        !opened.is_record,
        "{}: a record, not a package file",
        path.display()
    );
    let (chunks, entries) = panpak_core::parse_index(&opened.raw_index)?;
    fs::create_dir(tree)?;
    let plain = |p: &Path| -> Result<PathBuf> {
        ensure!(
            p.components().all(|c| matches!(c, Component::Normal(_))),
            "unsafe path in the package: {}",
            p.display()
        );
        Ok(tree.join(p))
    };
    for e in &entries {
        match &e.kind {
            panpak_core::Kind::Dir => fs::create_dir_all(plain(&e.path)?)?,
            panpak_core::Kind::File { .. } | panpak_core::Kind::Link(_) => {
                if let Some(parent) = e.path.parent() {
                    fs::create_dir_all(plain(parent)?)?;
                }
            }
        }
    }
    // Every folder exists and no link does yet, so no write below goes through a link.
    for e in &entries {
        let panpak_core::Kind::File { chunks: ids } = &e.kind else {
            continue;
        };
        ensure!(
            e.info.patch.is_none(),
            "{}: a patch of a previous version; give a full package",
            e.path.display()
        );
        let data = panpak_core::read_chunks(&mut opened.file, &chunks, ids)?;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o644)
            .open(plain(&e.path)?)
            .with_context(|| format!("write {}", e.path.display()))?;
        f.write_all(&data)?;
    }
    let mut links = Vec::new();
    for e in &entries {
        if let panpak_core::Kind::Link(target) = &e.kind {
            std::os::unix::fs::symlink(target, plain(&e.path)?)?;
            links.push(e.path.clone());
        }
    }
    // Every link is followed by the kernel below the root of the tree (`treefs`); one that leads out, or a loop, is taken out.
    let tree_fs = panpak_core::treefs::Tree::open(tree)?;
    for rel in links {
        if !matches!(tree_fs.link_leaves(&rel), Ok(false)) {
            fs::remove_file(tree.join(&rel))?;
        }
    }
    Ok(opened.manifest)
}

/// One problem: the line that says it (without "Asked by"), the library it is about, and who asks.
struct Problem {
    line: String,
    library: String,
    askers: BTreeSet<String>,
}

/// Check the package against the system at `root`; prints its lines and returns whether it passes.
fn check_root(
    root: &Path,
    tree: &Path,
    man: &panpak_core::Manifest,
    bundled: &HashMap<String, PathBuf>,
    family_libc: Option<&Path>,
) -> Result<bool> {
    let floor = root.file_name().map_or_else(
        || root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let host = abi::host_libs_in(root);
    ensure!(!host.is_empty(), "{}: no libraries found", root.display());
    // A path as the floor system or the package sees it.
    let shown = |p: &Path| -> String {
        if let Ok(r) = p.strip_prefix(tree) {
            r.display().to_string()
        } else if let Ok(r) = p.strip_prefix(root) {
            format!("/{}", r.display())
        } else {
            p.display().to_string()
        }
    };
    let mut problems: Vec<Problem> = Vec::new();
    // A library that nothing provides stops the resolution: it is reported, then left out so that the rest can be checked.
    let mut left_out: Vec<String> = Vec::new();
    let mut files = abi::InfoCache::default();
    let resolution = loop {
        match abi::resolve_tree(&mut files, root, tree, man, &host, bundled, &left_out) {
            Ok(r) => break r,
            Err(e) => {
                let Some(u) = e.downcast_ref::<abi::Unresolved>() else {
                    return Err(e);
                };
                let new: Vec<&String> = u.names.iter().filter(|n| !left_out.contains(n)).collect();
                ensure!(!new.is_empty(), "{e}");
                for name in new {
                    let mut askers: BTreeSet<String> = u
                        .asked_by
                        .iter()
                        .filter(|(n, _)| n == name)
                        .map(|(_, p)| shown(p))
                        .collect();
                    if askers.is_empty() {
                        askers = tree_files_needing(tree, name);
                    }
                    problems.push(Problem {
                        line: format!("the package needs {name}, and the floor system ({floor}) does not have it: it will not start there."),
                        library: name.clone(),
                        askers,
                    });
                    left_out.push(name.clone());
                }
            }
        }
    };
    let chosen: HashMap<&str, PathBuf> = resolution
        .decisions
        .iter()
        .map(|(n, s)| (n.as_str(), abi::source_path(tree, s)))
        .collect();
    // Versioned symbols: grouped by the version when the library lacks the whole version, else by the symbol.
    let mut grouped: BTreeMap<(String, String), Problem> = BTreeMap::new();
    for (module, sym, library) in &resolution.diagnosis.missing {
        let asker = shown(Path::new(module));
        let (line, lib) = match library {
            Some(lib) => {
                let path = chosen.get(lib.as_str()).cloned().or_else(|| host.get(lib).cloned());
                let have = path
                    .as_deref()
                    .map_or_else(|| "-".to_string(), |p| have(&files, p, lib));
                let (name, version) = sym.split_once('@').unwrap_or((sym, ""));
                let defines = path
                    .as_deref()
                    .and_then(|p| files.get(p))
                    .is_some_and(|i| i.syms.verdef.iter().any(|v| v == version));
                if defines {
                    (format!("the package needs the symbol {name}@{version} of {lib}, and the floor system ({floor}) has {lib} {have} without it: it will not start there."), lib.clone())
                } else {
                    (format!("the package needs the version {version} of {lib}, and the floor system ({floor}) has {lib} {have}: it will not start there."), lib.clone())
                }
            }
            None => (
                format!("the package needs the symbol {sym}, and no library of the floor system ({floor}) defines it: it will not start there."),
                "?".to_string(),
            ),
        };
        grouped
            .entry((lib.clone(), line.clone()))
            .or_insert_with(|| Problem {
                line,
                library: lib,
                askers: BTreeSet::new(),
            })
            .askers
            .insert(asker);
    }
    problems.extend(grouped.into_values());
    if let Some(libc) = family_libc {
        problems.extend(gconv_problems(root, &floor, libc)?);
    }
    if let (Some(have), Some(needed)) = (
        panpak_core::host::glibc_of(root),
        man.host.as_ref().and_then(|h| h.glibc.clone()),
    ) {
        // The side of the glibc family is the resolution's (PANPAK-FORMAT.md §7.7); the floor of the runtime is the one of `install` (`host::unmet`).
        let carried = man.host.as_ref().and_then(|h| h.glibc_carried.clone());
        match (resolution.glibc_family, &carried) {
            (Some(true), Some(c)) => println!(
                "glibc: the package's family ({c}); the system's ({have}) is lower than the package asks ({needed})"
            ),
            _ => println!("glibc: the system's ({have}); the package asks {needed}"),
        }
        let h = panpak_core::host::Host {
            glibc: Some(needed),
            glibc_carried: carried,
            ..Default::default()
        };
        let facts = panpak_core::host::Facts {
            glibc: Some(have),
            ..Default::default()
        };
        if panpak_core::host::unmet(&h, &facts, panpak_core::host::Scope::Machine)
            .iter()
            .any(|u| u.floor)
        {
            problems.push(Problem {
                line: panpak_core::i18n::fill(
                    panpak_core::messages::HOST_GLIBC_FLOOR,
                    &[("app", man.app.name.clone())],
                ),
                library: "libc.so.6".into(),
                askers: tree_files_needing(tree, "libc.so.6"),
            });
        }
    }
    if let Some((_, s)) = resolution
        .decisions
        .iter()
        .find(|(n, _)| abi::GLVND_FAMILY.contains(&n.as_str()))
    {
        println!(
            "libglvnd: {}",
            if matches!(s, Source::Host(_)) {
                "the system's"
            } else {
                "the package's"
            }
        );
    }
    if let Some(side) = resolution.wayland {
        println!(
            "{}",
            family_line("Wayland", &abi::WAYLAND, side, &host, &files)
        );
    }
    if let Some(side) = resolution.glib {
        println!("{}", family_line("GLib", &abi::GLIB, side, &host, &files));
    }
    if let Some(side) = resolution.enchant {
        println!(
            "{}",
            family_line("Enchant", &abi::ENCHANT, side, &host, &files)
        );
    }
    for p in &problems {
        let list: Vec<&String> = p.askers.iter().take(MAX_ASKERS).collect();
        let more = p.askers.len().saturating_sub(MAX_ASKERS);
        let list = list
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        println!("{} Asked by: {list}{more}", p.line);
    }
    let (n, m) = (
        resolution.diagnosis.modules,
        resolution.diagnosis.system_modules,
    );
    if problems.is_empty() {
        println!("{floor}: nothing missing ({n} files checked, {m} of the system)");
        return Ok(true);
    }
    let libraries: BTreeSet<&str> = problems.iter().map(|p| p.library.as_str()).collect();
    println!(
        "{floor}: {} problems in {} libraries ({n} files checked, {m} of the system): the package will not start there",
        problems.len(),
        libraries.len()
    );
    Ok(false)
}

/// The line of a family (Wayland, GLib, Enchant): the side and the rule that chose it (PANPAK-FORMAT.md §7.7).
fn family_line(
    name: &str,
    fam: &abi::LibFamily,
    side: abi::FamilySide,
    host: &HashMap<String, PathBuf>,
    files: &abi::InfoCache,
) -> String {
    use abi::FamilyWhy as W;
    let client = fam.deciders[0];
    let who = if side.package {
        "the package's"
    } else {
        "the system's"
    };
    let reason = match side.why {
        W::PackageHasMore => {
            "the package's copy exports every symbol of the system's and more".to_string()
        }
        W::SystemHasAll => "the system's copy exports every symbol of the package's".to_string(),
        W::OnlyThisSideHasAsked => {
            format!("neither contains the other; only {who} defines what the files ask")
        }
        W::BothOrNeitherHaveAsked => {
            "neither contains the other; both or neither define what the files ask".to_string()
        }
        W::PreferHost => "prefer_host names a member".to_string(),
        W::NoSystemCopy if fam.deciders.len() > 1 => "the system has no member".to_string(),
        W::NoSystemCopy => format!("the system has no {client}"),
        W::SystemLacksMember => "the system lacks a member that the package carries".to_string(),
        W::SystemDefinesAsked => "the system's copy defines what the files ask".to_string(),
        W::SystemLacksAsked => {
            "the system's copy lacks what the files ask; its providers are hidden in the isolated view"
                .to_string()
        }
    };
    if side.package {
        format!("{name}: the package's copy; {reason}")
    } else {
        let have = host
            .get(client)
            .map_or_else(|| "-".to_string(), |p| have(files, p, client));
        format!("{name}: the system's ({have}); {reason}")
    }
}

/// What the floor system has of `library` at `path`: the version in the name of the real file (`0.22.0` of `libwayland-client.so.0.22.0`), else
/// the glibc version it defines, else the name of the file.
/// A file of the package or of the floor system is resolved and read through it (`files`: `treefs`, `RESOLVE_IN_ROOT` for the floor system).
fn have(files: &abi::InfoCache, path: &Path, library: &str) -> String {
    let real = files.real_path(path);
    if let Some(v) = real
        .file_name()
        .and_then(|n| crate::families::version_in_file_name(&n.to_string_lossy(), library))
    {
        return v;
    }
    files
        .elf_info(&real)
        .and_then(|i| panpak_core::host::glibc_of_info(&i))
        .unwrap_or_else(|| {
            real.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
}

/// The files of the tree whose `DT_NEEDED` names `library`.
fn tree_files_needing(tree: &Path, library: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![tree.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let p = e.path();
            if t.is_dir() {
                stack.push(p);
            } else if t.is_file()
                && !panpak_core::abi::in_reserved(p.strip_prefix(tree).unwrap_or(&p))
                && panpak_core::elf_needs(&p).is_ok_and(|n| n.iter().any(|x| x == library))
            {
                out.insert(p.strip_prefix(tree).unwrap_or(&p).display().to_string());
            }
        }
    }
    out
}

/// The `GLIBC_PRIVATE` symbols that the gconv modules of the system at `root` ask of `libc.so.6` and that the family's `libc.so.6` at `libc`
/// does not define: one problem per symbol.
fn gconv_problems(root: &Path, floor: &str, libc: &Path) -> Result<Vec<Problem>> {
    let family =
        panpak_core::read_elf_info(libc).with_context(|| format!("read {}", libc.display()))?;
    let carried = panpak_core::host::glibc_of_file(libc)
        .with_context(|| format!("{}: not a glibc libc.so.6", libc.display()))?;
    let defined: std::collections::HashSet<u64> = family.syms.defined.iter().copied().collect();
    let mut wanted: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // The floor system is read through it (`RESOLVE_IN_ROOT`): its links lead where they lead on that system, never out of its folder.
    let sys = panpak_core::treefs::Tree::open_in_root(root)?;
    for dir in GCONV_DIRS {
        let Ok(names) = sys.read_dir(Path::new(dir)) else {
            continue;
        };
        for n in names {
            let name = n.to_string_lossy().into_owned();
            if !name.ends_with(".so") {
                continue;
            }
            let Some(info) = abi::in_root_of(&sys, &Path::new(dir).join(&name))
                .and_then(|p| abi::read_elf_info_below(&sys, &p))
            else {
                continue;
            };
            for u in &info.syms.undefined {
                if let Some((v, file)) = &u.version {
                    if v == "GLIBC_PRIVATE"
                        && file == "libc.so.6"
                        && !defined.contains(&panpak_core::sym_hash(
                            u.name.as_bytes(),
                            Some(v.as_bytes()),
                        ))
                    {
                        wanted
                            .entry(u.name.clone())
                            .or_default()
                            .insert(format!("{dir}/{name}"));
                    }
                }
            }
        }
    }
    Ok(wanted
        .into_iter()
        .map(|(sym, askers)| Problem {
            line: format!("the gconv modules of the floor system ({floor}) need {sym}@GLIBC_PRIVATE, and the family's libc.so.6 ({carried}) does not define it: those conversions will fail there."),
            library: "libc.so.6 of the family".into(),
            askers,
        })
        .collect())
}
