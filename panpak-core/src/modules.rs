// SPDX-License-Identifier: MIT OR Apache-2.0
//! The report of the modules (PANPAK-FORMAT.md §7.2): which libraries the programs of a package need, and which only the modules (plugins, extension modules,
//! workbenches: files that are loaded on demand) need. `pack` makes it from the ELF files of the tree, signs its hash in `[abi].modules`, and puts it in the tree as
//! `.panpak/modules`. A library that a program needs and that nothing provides is an error where the app starts; one that only modules need is "not available": the
//! app starts and the modules that ask for it do not load. Nothing is declared optional by anyone. The *main* programs are the ones that the entry runs (the entry
//! itself, or the programs that a start script names): what they need is required. A library that only another program of the tree needs (a *secondary* program)
//! and that the system does not have stops that program only, as with the original file; the report says which ones (form 2).

use anyhow::{ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

/// Where the report is in the tree.
pub const PATH: &str = ".panpak/modules";
/// The largest report a reader takes.
pub const MAX_REPORT: usize = 4 << 20;
const HEADER_PREFIX: &str = "panpak modules ";
/// How many modules are named for a library.
const NAMED: usize = 3;
/// How many levels of start scripts are followed from the entry script to find the programs it runs.
pub const SCRIPT_DEPTH: usize = 3;
/// How much of a start script is read.
pub const MAX_SCRIPT: usize = 1 << 20;

/// Whether a field of the report can hold `s`: not empty, and no control, bidirectional or line separator character.
pub fn holds(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(crate::validate::is_unsafe_char)
}

/// `s` with every character that the report cannot hold written as `\u{hex}`: an invisible character becomes visible, and a bidirectional one
/// no longer turns the line around, so a person sees what to rename.
pub fn escaped(s: &str) -> String {
    s.chars()
        .map(|c| {
            if crate::validate::is_unsafe_char(c) {
                format!("\\u{{{:x}}}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// One ELF file of the tree, as `pack` reads it.
pub struct ElfFile {
    pub path: String,
    pub is_program: bool,
    /// The names in its `DT_NEEDED`.
    pub needs: Vec<String>,
}

/// A library that only modules need and that the tree does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unbundled {
    pub lib: String,
    /// How many modules ask for it.
    pub count: usize,
    /// The first of them, in order.
    pub by: Vec<String>,
}

/// A program of the tree that the entry does not run, and the libraries it needs that the tree does not have and that no main program needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Secondary {
    pub program: String,
    /// In ascending order, without a repeat; empty when the tree has all it needs.
    pub libs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The programs of the tree, main and secondary, in ascending order.
    pub programs: Vec<String>,
    /// The main programs, in ascending order: all the programs in the form 1.
    pub main: Vec<String>,
    /// Every library name that the main programs need, directly or through the libraries of the tree.
    pub required: BTreeSet<String>,
    /// The secondary programs (form 2 only), in ascending order.
    pub secondary: Vec<Secondary>,
    /// Libraries that only modules need and the tree does not provide.
    pub unbundled: Vec<Unbundled>,
}

/// A name that the loader is, not a library to find.
fn is_loader(n: &str) -> bool {
    n.starts_with("ld-linux") || n == "ld.so"
}

/// How many `DT_NEEDED` names the closures of the secondary programs may visit in all; past it every program is main (`make`).
pub const MAX_CLOSURE_STEPS: usize = 4_000_000;
/// How many files the names of the start scripts may lead to in all; past it every program is main (`main_programs`).
pub const MAX_SCRIPT_LOOKUPS: usize = 1_000_000;

/// The report of `files`. `bundled` maps a library name (a file name or a SONAME) to the path of the file of the tree that provides it. `main` names the main
/// programs (`main_programs`); a program that it does not name is secondary, and an empty `main` makes every program main. The closures of the secondary
/// programs visit at most `MAX_CLOSURE_STEPS` names in all (a tree made to cost more gets every program main, the side that refuses a missing library).
pub fn make(files: &[ElfFile], bundled: &HashMap<String, PathBuf>, main: &[String]) -> Report {
    make_within(files, bundled, main, MAX_CLOSURE_STEPS)
}

fn make_within(
    files: &[ElfFile],
    bundled: &HashMap<String, PathBuf>,
    main: &[String],
    max_steps: usize,
) -> Report {
    let by_path: HashMap<&str, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.path.as_str(), i))
        .collect();
    let main_set: HashSet<&str> = main.iter().map(String::as_str).collect();
    let mut report = Report::default();
    let all_main = main.is_empty();
    let mut main_idx = Vec::new();
    let mut secondary_idx = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if f.is_program {
            report.programs.push(f.path.clone());
            if all_main || main_set.contains(f.path.as_str()) {
                main_idx.push(i);
            } else {
                secondary_idx.push(i);
            }
        }
    }
    // The names that `seeds` need, directly or through the libraries of the tree; the files reached are marked in `reached`. `steps` counts the names visited;
    // `None` when they pass `limit`.
    let closure = |seeds: &[usize],
                   reached: &mut Vec<bool>,
                   steps: &mut usize,
                   limit: usize|
     -> Option<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        let mut seen: HashSet<usize> = seeds.iter().copied().collect();
        let mut queue: Vec<usize> = seeds.to_vec();
        while let Some(i) = queue.pop() {
            reached[i] = true;
            for n in &files[i].needs {
                *steps += 1;
                if *steps > limit {
                    return None;
                }
                names.insert(n.clone());
                let next = bundled
                    .get(n)
                    .and_then(|p| p.to_str())
                    .and_then(|p| by_path.get(p));
                if let Some(&j) = next {
                    if seen.insert(j) {
                        queue.push(j);
                    }
                }
            }
        }
        Some(names)
    };
    let mut reached = vec![false; files.len()];
    let mut steps = 0;
    report.required = closure(&main_idx, &mut reached, &mut steps, usize::MAX).unwrap_or_default();
    steps = 0;
    for &i in &secondary_idx {
        let Some(names) = closure(&[i], &mut reached, &mut steps, max_steps) else {
            return make_within(files, bundled, &[], max_steps);
        };
        report.secondary.push(Secondary {
            program: files[i].path.clone(),
            libs: names
                .into_iter()
                .filter(|n| {
                    !bundled.contains_key(n) && !report.required.contains(n) && !is_loader(n)
                })
                .collect(),
        });
    }
    report.programs.sort();
    report.main = main_idx.iter().map(|&i| files[i].path.clone()).collect();
    report.main.sort();
    report.secondary.sort_by(|a, b| a.program.cmp(&b.program));
    let mut asked: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (i, f) in files.iter().enumerate() {
        if reached[i] {
            continue;
        }
        for n in &f.needs {
            if !bundled.contains_key(n) && !report.required.contains(n) && !is_loader(n) {
                asked.entry(n).or_default().push(&f.path);
            }
        }
    }
    for (lib, mut by) in asked {
        by.sort_unstable();
        by.dedup();
        report.unbundled.push(Unbundled {
            lib: lib.to_string(),
            count: by.len(),
            by: by.iter().take(NAMED).map(|s| s.to_string()).collect(),
        });
    }
    report
}

impl Report {
    /// The text that goes in the tree: one line for each fact, fields separated by a tab, in a fixed order, so that the same tree gives the same bytes. The form 1
    /// when every program is main (a reader of the form 1 reads it the same way), the form 2 otherwise.
    pub fn render(&self) -> String {
        let form2 = !self.secondary.is_empty();
        let mut out = format!("{HEADER_PREFIX}{}\n", if form2 { "2" } else { "1" });
        if form2 {
            for p in &self.main {
                out.push_str(&format!("main\t{p}\n"));
            }
            for s in &self.secondary {
                out.push_str(&format!("program\t{}", s.program));
                for l in &s.libs {
                    out.push_str(&format!("\t{l}"));
                }
                out.push('\n');
            }
        } else {
            for p in &self.programs {
                out.push_str(&format!("program\t{p}\n"));
            }
        }
        for n in &self.required {
            out.push_str(&format!("needs\t{n}\n"));
        }
        for u in &self.unbundled {
            out.push_str(&format!(
                "module\t{}\t{}\t{}\n",
                u.lib,
                u.count,
                u.by.join("\t")
            ));
        }
        out
    }

    /// The report from its text, by the grammar of PANPAK-FORMAT.md §7.2: the first line names the version of the form, then the groups of lines of that form, each
    /// group in ascending byte order with no repeat (form 1: `program`, `needs`, `module`; form 2: `main`, `program`, `needs`, `module`). Anything else is refused:
    /// the file is signed content and a reader does not guess. A version above the ones this reader knows is "update panpak".
    pub fn parse(text: &str) -> Result<Report> {
        ensure!(text.len() <= MAX_REPORT, "the modules report is too large");
        let mut lines = text.split('\n');
        let first = lines.next().unwrap_or("");
        let version = first.strip_prefix(HEADER_PREFIX).filter(|v| {
            !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) && !v.starts_with('0')
        });
        let Some(version) = version else {
            anyhow::bail!("the first line of the modules report is not `{HEADER_PREFIX}<version>`")
        };
        let form2 = match version {
            "1" => false,
            "2" => true,
            _ => return Err(crate::coded(crate::ErrorCode::E0002, format!("the modules report has the form {version}, which this panpak does not know: update panpak"))),
        };
        let mut r = Report::default();
        let clean = |s: &str| -> Result<String> {
            ensure!(
                !s.is_empty() && !s.chars().any(crate::validate::is_unsafe_char),
                "a field of the modules report is empty or has a control, bidirectional or line separator character"
            );
            Ok(s.to_string())
        };
        let mut rest: Vec<&str> = lines.collect();
        ensure!(
            rest.pop() == Some(""),
            "the modules report does not end with a newline"
        );
        // The groups come in this order; `phase` is the lowest group that may still come.
        let mut phase = 0;
        let mut last: Option<String> = None;
        for line in rest {
            let f: Vec<&str> = line.split('\t').collect();
            let (group, key) = match (form2, f.as_slice()) {
                (true, ["main", p]) => (0, clean(p)?),
                (false, ["program", p]) | (true, ["program", p, ..]) => (1, clean(p)?),
                (_, ["needs", n]) => (2, clean(n)?),
                (_, ["module", lib, ..]) => (3, clean(lib)?),
                _ => anyhow::bail!("a line of the modules report is not understood: {line:?}"),
            };
            ensure!(
                group >= phase,
                "the modules report has its groups out of order: {line:?}"
            );
            if group > phase {
                phase = group;
                last = None;
            }
            ensure!(
                last.as_ref().is_none_or(|l| *l < key),
                "the modules report is not in ascending order without repeats: {line:?}"
            );
            last = Some(key.clone());
            match f.as_slice() {
                ["main", _] => r.main.push(key),
                ["program", libs @ ..] if form2 => {
                    let libs: Vec<String> =
                        libs[1..].iter().map(|s| clean(s)).collect::<Result<_>>()?;
                    ensure!(libs.windows(2).all(|w| w[0] < w[1]), "the libraries of a line of the report are not in ascending order without repeats");
                    r.secondary.push(Secondary { program: key, libs });
                }
                ["program", _] => r.main.push(key),
                ["needs", _] => {
                    r.required.insert(key);
                }
                ["module", _, count, by @ ..] if !by.is_empty() && by.len() <= NAMED => {
                    ensure!(
                        !count.starts_with('0') && count.bytes().all(|b| b.is_ascii_digit()),
                        "a count of the modules report is not a number"
                    );
                    let count: usize = count.parse().context("count in the modules report")?;
                    ensure!(
                        count >= by.len(),
                        "a count of the modules report is smaller than the modules it names"
                    );
                    let by: Vec<String> = by.iter().map(|s| clean(s)).collect::<Result<_>>()?;
                    ensure!(by.windows(2).all(|w| w[0] < w[1]), "the modules of a line of the report are not in ascending order without repeats");
                    r.unbundled.push(Unbundled {
                        lib: key,
                        count,
                        by,
                    });
                }
                _ => anyhow::bail!("a line of the modules report is not understood: {line:?}"),
            }
        }
        if form2 {
            ensure!(
                !r.secondary.is_empty(),
                "the modules report has the form 2 and no secondary program"
            );
            let main: BTreeSet<&str> = r.main.iter().map(String::as_str).collect();
            ensure!(
                r.secondary
                    .iter()
                    .all(|s| !main.contains(s.program.as_str())),
                "a program of the modules report is both main and secondary"
            );
        }
        r.programs = r
            .main
            .iter()
            .cloned()
            .chain(r.secondary.iter().map(|s| s.program.clone()))
            .collect();
        r.programs.sort();
        Ok(r)
    }

    /// The secondary programs that will not work with the libraries that `have` says this system has, each with the libraries it lacks: the libraries of a
    /// program that `have` does not know. In the order of the report.
    pub fn programs_missing(&self, have: impl Fn(&str) -> bool) -> Vec<(String, Vec<String>)> {
        self.secondary
            .iter()
            .filter_map(|s| {
                let missing: Vec<String> = s.libs.iter().filter(|l| !have(l)).cloned().collect();
                (!missing.is_empty()).then(|| (s.program.clone(), missing))
            })
            .collect()
    }

    /// Of these library names, the ones that no main program needs: an unresolved one is not an error. For a converted package (`converted`) a library
    /// that only a secondary program needs is one of them (that program will not work, as with the original file); for a built package it is not (a
    /// missing one is an error, PANPAK-FORMAT.md §7.2).
    pub fn optional_of(&self, needs: &[String], converted: bool) -> Vec<String> {
        needs
            .iter()
            .filter(|n| !self.required.contains(n.as_str()))
            .filter(|n| converted || !self.secondary.iter().any(|s| s.libs.contains(n)))
            .cloned()
            .collect()
    }
}

/// How many bytes of start scripts are read in all; past it every program is main (`main_programs`).
pub const MAX_SCRIPT_BYTES: usize = 64 << 20;

/// The main programs of a tree: the ones that the entry runs. A program entry is the only one. An entry that is not an ELF file (a start script) is read as text and
/// never run: the programs whose file name is a whole word of it are main, and the other files of the tree that it names and that are not ELF files (scripts, and
/// fragments that a script sources) are read the same way, `SCRIPT_DEPTH` levels down. A word is a run of ASCII letters, digits and `_.+-`; a name that is a link
/// of the tree counts for the file it leads to. When nothing is found (a script that makes the name when it runs, an entry that is neither), every program is main,
/// as in the form 1. So is it when the scripts name more than `MAX_SCRIPT_LOOKUPS` files in all or are longer than `MAX_SCRIPT_BYTES` in all: a tree made to cost
/// more gets the side that refuses a missing library.
///
/// `files` are the paths of the regular files and links of the tree, `links` maps a link to its target, and `read_text` gives the bytes of a regular file of the
/// tree that is not an ELF file, at most `MAX_SCRIPT` of them, and `None` for any other path.
pub fn main_programs(
    entry: &str,
    programs: &[String],
    files: &[&str],
    links: &HashMap<String, String>,
    read_text: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Vec<String> {
    main_programs_within(
        entry,
        programs,
        files,
        links,
        read_text,
        MAX_SCRIPT_LOOKUPS,
        MAX_SCRIPT_BYTES,
    )
}

fn main_programs_within(
    entry: &str,
    programs: &[String],
    files: &[&str],
    links: &HashMap<String, String>,
    read_text: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    max_lookups: usize,
    max_bytes: usize,
) -> Vec<String> {
    if programs.iter().any(|p| p == entry) {
        return vec![entry.to_string()];
    }
    let is_program: HashSet<&str> = programs.iter().map(String::as_str).collect();
    let mut by_name: HashMap<&[u8], Vec<&str>> = HashMap::new();
    for f in files {
        let name = f.rsplit('/').next().unwrap_or(f);
        by_name.entry(name.as_bytes()).or_default().push(f);
    }
    let mut found: BTreeSet<String> = BTreeSet::new();
    let mut visited: HashSet<String> = HashSet::from([entry.to_string()]);
    let mut level = vec![entry.to_string()];
    let (mut lookups, mut bytes) = (0usize, 0usize);
    // Each file of the tree is followed once: `follow` walks the path a component at a time, and a name may be met many times.
    let mut followed: HashMap<&str, Option<String>> = HashMap::new();
    for depth in 0..=SCRIPT_DEPTH {
        let mut next = Vec::new();
        for script in &level {
            let Some(text) = read_text(script) else {
                continue;
            };
            bytes += text.len();
            if bytes > max_bytes {
                return programs.to_vec();
            }
            let words: HashSet<&[u8]> = text
                .split(|b| !(b.is_ascii_alphanumeric() || b"_.+-".contains(b)))
                .filter(|w| !w.is_empty())
                .collect();
            for w in words {
                for f in by_name.get(w).into_iter().flatten() {
                    lookups += 1;
                    if lookups > max_lookups {
                        return programs.to_vec();
                    }
                    let Some(target) = followed
                        .entry(f)
                        .or_insert_with(|| follow(f, links))
                        .clone()
                    else {
                        continue;
                    };
                    if is_program.contains(target.as_str()) {
                        found.insert(target);
                    } else if depth < SCRIPT_DEPTH && visited.insert(target.clone()) {
                        next.push(target);
                    }
                }
            }
        }
        // The same order at every run, whatever the order of the words.
        next.sort();
        level = next;
    }
    if found.is_empty() {
        programs.to_vec()
    } else {
        found.into_iter().collect()
    }
}

/// The path of the tree that `path` leads to through the links of the tree (`links`: a link and its target, relative to the link's folder); `None` when it leaves
/// the tree, is absolute, or goes through more than 8 links. Each folder on the way is followed too, as the kernel does: with `usr/lib/app -> ../../opt/app`,
/// `usr/lib/app/helper` leads to `opt/app/helper`, and a `..` after a link goes up from where the link leads.
fn follow(path: &str, links: &HashMap<String, String>) -> Option<String> {
    let mut todo: std::collections::VecDeque<String> =
        path.split('/').map(str::to_string).collect();
    // The path so far, kept as it grows (`ends`: where each component ends in it), so that each step costs one lookup and no new string.
    let mut done = String::new();
    let mut ends: Vec<usize> = Vec::new();
    let mut hops = 0;
    while let Some(c) = todo.pop_front() {
        match c.as_str() {
            "" | "." => {}
            ".." => {
                ends.pop()?;
                done.truncate(ends.last().copied().unwrap_or(0));
            }
            _ => {
                let before = done.len();
                if before > 0 {
                    done.push('/');
                }
                done.push_str(&c);
                let Some(target) = links.get(&done) else {
                    ends.push(done.len());
                    continue;
                };
                hops += 1;
                if hops > 8 || target.starts_with('/') {
                    return None;
                }
                // The link is replaced by its target, read from the link's folder; the rest of the path comes after it.
                done.truncate(before);
                for t in target.split('/').rev() {
                    todo.push_front(t.to_string());
                }
            }
        }
    }
    Some(done)
}

/// The hash that `[abi].modules` holds: BLAKE3 of the text, in hex.
pub fn hash(text: &[u8]) -> String {
    crate::hex(blake3::hash(text).as_bytes())
}

/// The report of a tree on disk, checked against the hash in the manifest. `None`: the manifest has no `abi.modules` (the package has no ELF file). A report that
/// is missing or does not match its hash is an error: the tree is not the one that was signed.
pub fn load_from_tree(
    tree: &std::path::Path,
    manifest: &crate::Manifest,
) -> Result<Option<Report>> {
    let Some(want) = manifest.abi.as_ref().and_then(|a| a.modules.as_deref()) else {
        return Ok(None);
    };
    let bytes = crate::treefs::Tree::open(tree)?
        .read(std::path::Path::new(PATH))
        .with_context(|| format!("read {}", tree.join(PATH).display()))?;
    check(&bytes, want).map(Some)
}

/// The report of a package file (its chunks), checked against the hash in the manifest.
pub fn load_from_package(
    f: &mut std::fs::File,
    raw_index: &[u8],
    manifest: &crate::Manifest,
) -> Result<Option<Report>> {
    let Some(want) = manifest.abi.as_ref().and_then(|a| a.modules.as_deref()) else {
        return Ok(None);
    };
    let bytes = crate::read_package_file(f, raw_index, PATH, MAX_REPORT)?;
    check(&bytes, want).map(Some)
}

fn check(bytes: &[u8], want: &str) -> Result<Report> {
    ensure!(
        hash(bytes) == want,
        "the modules report does not match the hash that the manifest signs"
    );
    Report::parse(std::str::from_utf8(bytes).context("the modules report is not UTF-8")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, program: bool, needs: &[&str]) -> ElfFile {
        ElfFile {
            path: path.into(),
            is_program: program,
            needs: needs.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn tree() -> (Vec<ElfFile>, HashMap<String, PathBuf>) {
        let files = vec![
            file(
                "bin/app",
                true,
                &["libcore.so.1", "libc.so.6", "libgl.so.1"],
            ),
            file("lib/libcore.so.1", false, &["libutil.so.2", "libc.so.6"]),
            file("lib/libutil.so.2", false, &["libc.so.6"]),
            file(
                "plugins/a.so",
                false,
                &["libcore.so.1", "libplug.so.5", "libgl.so.1"],
            ),
            file("plugins/b.so", false, &["libplug.so.5", "libother.so.1"]),
        ];
        let bundled = [
            ("libcore.so.1", "lib/libcore.so.1"),
            ("libutil.so.2", "lib/libutil.so.2"),
            ("a.so", "plugins/a.so"),
            ("b.so", "plugins/b.so"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
        .collect();
        (files, bundled)
    }

    #[test]
    fn what_programs_need_is_required_and_what_only_modules_need_is_not() {
        let (files, bundled) = tree();
        let r = make(&files, &bundled, &[]);
        assert_eq!(r.programs, ["bin/app"]);
        // The programs need these, directly or through libraries of the tree.
        assert!(["libcore.so.1", "libc.so.6", "libgl.so.1", "libutil.so.2"]
            .iter()
            .all(|n| r.required.contains(*n)));
        assert!(!r.required.contains("libplug.so.5") && !r.required.contains("libother.so.1"));
        // Only the modules ask for these, and the tree does not have them; the library that a program also needs is not among them.
        let names: Vec<&str> = r.unbundled.iter().map(|u| u.lib.as_str()).collect();
        assert_eq!(names, ["libother.so.1", "libplug.so.5"]);
        assert_eq!(r.unbundled[1].count, 2);
        assert_eq!(r.unbundled[1].by, ["plugins/a.so", "plugins/b.so"]);
        let optional = r.optional_of(&["libplug.so.5".into(), "libgl.so.1".into()], false);
        assert_eq!(
            optional,
            ["libplug.so.5"],
            "a library that a program needs is never optional"
        );
    }

    #[test]
    fn the_text_is_the_same_for_the_same_tree_and_parses_back() {
        let (files, bundled) = tree();
        let r = make(&files, &bundled, &[]);
        let text = r.render();
        assert_eq!(text, make(&files, &bundled, &[]).render());
        assert_eq!(Report::parse(&text).unwrap(), r);
        assert_eq!(hash(text.as_bytes()).len(), 64);
        // Not exactly the form: refused.
        let newer = Report::parse("panpak modules 3\n").unwrap_err().to_string();
        assert!(newer.contains("update panpak"), "{newer}");
        assert!(
            Report::parse("panpak modules\n").is_err()
                && Report::parse("panpak modules 01\n").is_err()
                && Report::parse("panpak modules 1.0\n").is_err()
        );
        // The groups in their order, each in ascending order without a repeat.
        assert!(
            Report::parse("panpak modules 1\nneeds\tb\nneeds\ta\n").is_err(),
            "not ascending"
        );
        assert!(
            Report::parse("panpak modules 1\nneeds\ta\nneeds\ta\n").is_err(),
            "a repeat"
        );
        assert!(
            Report::parse("panpak modules 1\nneeds\ta\nprogram\tp\n").is_err(),
            "groups out of order"
        );
        assert!(
            Report::parse("panpak modules 1\nmodule\tl\t1\tb\ta\n").is_err(),
            "paths not ascending"
        );
        assert!(
            Report::parse("panpak modules 1\nmodule\tl\t1\ta\tb\n").is_err(),
            "a count below the paths"
        );
        assert!(
            Report::parse("panpak modules 1\nmodule\tl\t2\ta\tb\tc\td\te\n").is_err(),
            "more than three paths"
        );
        assert!(Report::parse("panpak modules 1\nmodule\tl\t2\ta\tb\n").is_ok());
        assert!(Report::parse(&text.replace("program\t", "prog\t")).is_err());
        assert!(
            Report::parse(text.trim_end()).is_err(),
            "a missing final newline"
        );
        assert!(Report::parse("panpak modules 1\nneeds\ta\u{7}b\n").is_err());
    }

    #[test]
    fn a_tree_with_no_program_has_everything_optional() {
        let files = vec![file("lib/a.so", false, &["libx.so.1"])];
        let r = make(&files, &HashMap::new(), &[]);
        assert!(r.programs.is_empty() && r.required.is_empty());
        assert_eq!(r.optional_of(&["libx.so.1".into()], false), ["libx.so.1"]);
    }

    #[test]
    fn a_secondary_program_has_its_own_libraries_and_the_main_ones_are_required() {
        let (mut files, mut bundled) = tree();
        // A program that the entry does not run: it needs a library of the tree, and through it one that nothing provides, and one that the main program also needs.
        files.push(file(
            "bin/picker",
            true,
            &["libkit.so.5", "libc.so.6", "libgl.so.1"],
        ));
        files.push(file("lib/libkit.so.5", false, &["libkf.so.5", "libc.so.6"]));
        bundled.insert("libkit.so.5".into(), PathBuf::from("lib/libkit.so.5"));
        let r = make(&files, &bundled, &["bin/app".to_string()]);
        assert_eq!(r.programs, ["bin/app", "bin/picker"]);
        assert_eq!(r.main, ["bin/app"]);
        assert!(!r.required.contains("libkf.so.5") && !r.required.contains("libkit.so.5"));
        assert_eq!(
            r.secondary,
            [Secondary {
                program: "bin/picker".into(),
                libs: vec!["libkf.so.5".into()]
            }],
            "only what the tree does not have and no main program needs"
        );
        // The library of the tree that only the secondary program reaches is not a module.
        assert!(r
            .unbundled
            .iter()
            .all(|u| u.by.iter().all(|b| b != "lib/libkit.so.5")));
        // Converted: the library of the secondary program may be missing (that program will not work); built: it is required.
        assert_eq!(r.optional_of(&["libkf.so.5".into()], true), ["libkf.so.5"]);
        assert!(r.optional_of(&["libkf.so.5".into()], false).is_empty());
        // The form 2, which parses back to the same report.
        let text = r.render();
        assert!(
            text.starts_with(
                "panpak modules 2\nmain\tbin/app\nprogram\tbin/picker\tlibkf.so.5\nneeds\t"
            ),
            "{text}"
        );
        assert_eq!(Report::parse(&text).unwrap(), r);
        // Which programs will not work here: the ones with a library that the system lacks.
        assert_eq!(
            r.programs_missing(|_| false),
            [("bin/picker".to_string(), vec!["libkf.so.5".to_string()])]
        );
        assert!(r.programs_missing(|l| l == "libkf.so.5").is_empty());
        // Every program main: the form 1, as before.
        let all = make(&files, &bundled, &[]);
        assert!(all
            .render()
            .starts_with("panpak modules 1\nprogram\tbin/app\nprogram\tbin/picker\n"));
        assert!(all.required.contains("libkf.so.5") && all.secondary.is_empty());
    }

    #[test]
    fn the_form_1_makes_every_program_main_and_the_form_2_is_checked() {
        let r =
            Report::parse("panpak modules 1\nprogram\tbin/a\nprogram\tbin/b\nneeds\tlibx.so.1\n")
                .unwrap();
        assert_eq!(r.main, ["bin/a", "bin/b"]);
        assert_eq!(r.programs, ["bin/a", "bin/b"]);
        assert!(r.secondary.is_empty());
        let ok = "panpak modules 2\nmain\tbin/a\nprogram\tbin/b\tliby.so.1\tlibz.so.1\nprogram\tbin/c\nneeds\tlibx.so.1\n";
        let r = Report::parse(ok).unwrap();
        assert_eq!(r.programs, ["bin/a", "bin/b", "bin/c"]);
        assert_eq!(r.secondary[1].libs, Vec::<String>::new());
        for (bad, why) in [
            (
                "panpak modules 1\nmain\tbin/a\n",
                "a main line in the form 1",
            ),
            (
                "panpak modules 1\nprogram\tbin/a\tliby.so.1\n",
                "libraries in the form 1",
            ),
            (
                "panpak modules 2\nmain\tbin/a\nneeds\tlibx.so.1\n",
                "the form 2 with no secondary program",
            ),
            (
                "panpak modules 2\nmain\tbin/a\nprogram\tbin/a\n",
                "a program both main and secondary",
            ),
            (
                "panpak modules 2\nprogram\tbin/b\nmain\tbin/a\n",
                "groups out of order",
            ),
            (
                "panpak modules 2\nmain\tbin/a\nprogram\tbin/b\tlibz.so.1\tliby.so.1\n",
                "libraries not ascending",
            ),
            (
                "panpak modules 2\nmain\tbin/a\nprogram\tbin/b\tliby.so.1\tliby.so.1\n",
                "a repeated library",
            ),
            (
                "panpak modules 2\nmain\tbin/a\nprogram\tbin/b\t\n",
                "an empty library",
            ),
        ] {
            assert!(Report::parse(bad).is_err(), "{why}");
        }
    }

    #[test]
    fn the_main_programs_are_the_ones_that_the_entry_script_names() {
        let programs: Vec<String> = [
            "opt/app/program/app.bin",
            "opt/app/program/splash",
            "opt/app/program/picker",
            "opt/app/program/file_picker",
            "bin/tool",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let files = [
            "bin/.panpak-run",
            "opt/app/program/start",
            "opt/app/program/app.bin",
            "opt/app/program/splash",
            "opt/app/program/picker",
            "opt/app/program/file_picker",
            "bin/tool",
            "bin/tool-link",
            "opt/app/program/helper.sh",
            "opt/app/program/deep1",
            "opt/app/program/deep2",
            "opt/app/program/deep3",
        ];
        let scripts: HashMap<&str, &str> = [
            ("bin/.panpak-run", "#!/bin/sh\nexec \"$TREE\"/opt/app/program/start \"$@\"\n"),
            ("opt/app/program/start", "#!/bin/sh\n\"$sd_prog/splash\" \"$@\"\nexec \"$sd_prog/app.bin\" \"$@\"\n. helper.sh\n"),
            ("opt/app/program/helper.sh", "# sourced\nTOOL=tool-link\nexec deep1\n"),
            ("opt/app/program/deep1", "#!/bin/sh\n\"$here\"/file_picker\nexec deep2\n"),
            ("opt/app/program/deep2", "#!/bin/sh\nexec deep3\n"),
            ("opt/app/program/deep3", "#!/bin/sh\nexec picker\n"),
        ]
        .into_iter()
        .collect();
        let links: HashMap<String, String> = [("bin/tool-link".to_string(), "tool".to_string())]
            .into_iter()
            .collect();
        let mut read =
            |p: &str| -> Option<Vec<u8>> { scripts.get(p).map(|t| t.as_bytes().to_vec()) };
        let main = main_programs("bin/.panpak-run", &programs, &files, &links, &mut read);
        // `tool` is named through a link by a fragment without `#!` that `start` sources; `file_picker` (a name with `_`) by a script `SCRIPT_DEPTH` levels
        // below the entry; `picker` only by a script two levels deeper, which is not read.
        assert_eq!(
            main,
            [
                "bin/tool",
                "opt/app/program/app.bin",
                "opt/app/program/file_picker",
                "opt/app/program/splash"
            ]
        );
        // Past the budgets every program is main: the names that the scripts lead to, and the bytes read.
        let mut all = programs.clone();
        all.sort();
        let sorted = |v: Vec<String>| {
            let mut v = v;
            v.sort();
            v
        };
        assert_eq!(
            sorted(main_programs_within(
                "bin/.panpak-run",
                &programs,
                &files,
                &links,
                &mut read,
                7,
                MAX_SCRIPT_BYTES
            )),
            all
        );
        assert_eq!(
            sorted(main_programs_within(
                "bin/.panpak-run",
                &programs,
                &files,
                &links,
                &mut read,
                MAX_SCRIPT_LOOKUPS,
                100
            )),
            all
        );
        assert_eq!(
            main_programs_within(
                "bin/.panpak-run",
                &programs,
                &files,
                &links,
                &mut read,
                8,
                MAX_SCRIPT_BYTES
            )
            .len(),
            4,
            "eight lookups are enough for this tree"
        );
        // A program entry is the only main program.
        assert_eq!(
            main_programs("bin/tool", &programs, &files, &links, &mut read),
            ["bin/tool"]
        );
        // A script that names no program: every program is main.
        let mut silent =
            |_: &str| -> Option<Vec<u8>> { Some(b"#!/bin/sh\nexec \"$(cat name)\"\n".to_vec()) };
        assert_eq!(
            main_programs("bin/.panpak-run", &programs, &files, &links, &mut silent),
            programs
        );
        // A word is whole: `app.bin.old` and `xsplash` are not `app.bin` and `splash`.
        let mut near = |_: &str| -> Option<Vec<u8>> {
            Some(b"#!/bin/sh\nexec app.bin.old xsplash\n".to_vec())
        };
        assert_eq!(
            main_programs("bin/.panpak-run", &programs, &files, &links, &mut near),
            programs
        );
    }

    #[test]
    fn a_link_is_followed_inside_the_tree_only() {
        let links: HashMap<String, String> = [
            ("usr/bin/a", "../../opt/a/a.bin"),
            ("usr/bin/out", "../../../etc/passwd"),
            ("usr/bin/abs", "/usr/bin/true"),
            ("usr/bin/loop", "loop"),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(follow("usr/bin/a", &links).as_deref(), Some("opt/a/a.bin"));
        assert_eq!(follow("bin/x", &links).as_deref(), Some("bin/x"));
        assert!(follow("usr/bin/out", &links).is_none());
        assert!(follow("usr/bin/abs", &links).is_none());
        assert!(follow("usr/bin/loop", &links).is_none());
    }

    #[test]
    fn a_link_to_a_folder_on_the_way_is_followed_too() {
        let links: HashMap<String, String> = [
            ("usr/lib/app", "../../opt/app"),
            ("opt/app/helper", "helper.bin"),
            ("usr/lib/out", "../../.."),
            ("a/b", "../c"),
            ("c/d", "../a/b/d"),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        // A folder that is a link, then a file that is a link.
        assert_eq!(
            follow("usr/lib/app/helper", &links).as_deref(),
            Some("opt/app/helper.bin")
        );
        assert_eq!(
            follow("usr/lib/app/plugins/x.so", &links).as_deref(),
            Some("opt/app/plugins/x.so")
        );
        // `..` after a link goes up from where the link leads (opt/app/.. is opt).
        assert_eq!(
            follow("usr/lib/app/../other", &links).as_deref(),
            Some("opt/other")
        );
        // A folder link that leaves the tree, and a loop through folders.
        assert!(follow("usr/lib/out/etc/passwd", &links).is_none());
        assert!(follow("a/b/d", &links).is_none());
    }

    #[test]
    fn the_closures_of_the_secondary_programs_have_a_budget_past_which_every_program_is_main() {
        let (mut files, mut bundled) = tree();
        files.push(file("bin/picker", true, &["libkit.so.5", "libc.so.6"]));
        files.push(file("lib/libkit.so.5", false, &["libkf.so.5", "libc.so.6"]));
        bundled.insert("libkit.so.5".into(), PathBuf::from("lib/libkit.so.5"));
        let main = ["bin/app".to_string()];
        // The picker visits four names (two of its own, two of libkit).
        assert_eq!(make_within(&files, &bundled, &main, 4).secondary.len(), 1);
        let over = make_within(&files, &bundled, &main, 3);
        assert!(
            over.secondary.is_empty() && over.required.contains("libkf.so.5"),
            "{over:?}"
        );
        assert_eq!(over, make(&files, &bundled, &[]));
    }

    #[test]
    fn a_name_is_written_with_its_unsafe_characters_escaped() {
        assert!(super::holds("lib/libx.so.1"));
        assert!(!super::holds(""));
        assert_eq!(super::escaped("doc\u{202e}fdp.exe"), "doc\\u{202e}fdp.exe");
        assert_eq!(super::escaped("notes\n.txt"), "notes\\u{a}.txt");
        assert_eq!(super::escaped("caf\u{e9}"), "caf\u{e9}");
        for c in ['\u{202e}', '\u{2066}', '\u{2028}', '\u{200f}', '\u{7f}'] {
            assert!(!super::holds(&format!("a{c}b")));
            assert!(super::escaped(&format!("a{c}b"))
                .chars()
                .all(|c| c.is_ascii_graphic()));
        }
    }

    #[test]
    fn a_field_with_a_bidirectional_control_is_refused() {
        for c in ['\u{202e}', '\u{2066}', '\u{2028}', '\u{200f}'] {
            let text = format!("panpak modules 2\nmain\tbin/a\nprogram\tbin/b\tlib{c}x.so.1\n");
            assert!(Report::parse(&text).is_err(), "{c:?}");
        }
    }
}
