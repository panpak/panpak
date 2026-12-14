// SPDX-License-Identifier: MIT OR Apache-2.0
//! The first Python files of a tree (PANPAK-FORMAT.md §7.6): the sources that the programs of the tree import when they start, found once, when the tree
//! is made, by code of Panpak. Nothing of the tree runs: the folders of `sys.path` come from the layout of the tree, the programs are the `.py` files
//! outside those folders whose first line is a Python shebang, and only the files reached by following the imports from the programs (and a fixed list:
//! what the interpreter loads by itself, and the private modules of PyGObject) are read in full, as text. The names are resolved in the signed index,
//! not on the disk. The list orders the work of the compile: a file it misses is compiled later with the rest, never left out.
//!
//! This reads files of the package outside the sandbox, so every part of it is bounded: the bytes read (`MAX_READ`, `MAX_TOTAL`), one statement
//! (`MAX_CONT_LINES`, `MAX_STATEMENT`), the names of one file (`MAX_NAMES`, `MAX_NAME`, `MAX_PARTS`) and the files they lead to (`MAX_FOUND`), the
//! folders of `sys.path` (`MAX_PATHS`), the
//! lookups in the index, one per part of a name tried (`MAX_LOOKUPS`), the memory (files are worked in batches of `BATCH`, and of each file only its
//! resolved paths are kept, at most `MAX_FOUND_BYTES`), and above all of them the time: the whole scan stops at `MAX_TIME`. When a bound is reached the
//! list is shorter: it only orders the compile, which still compiles every file.
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// What the interpreter loads by itself at its start; their imports are followed.
const FIXED: &[&str] = &[
    "site",
    "encodings",
    "encodings.aliases",
    "encodings.utf_8",
    "encodings.utf_8_sig",
    "encodings.latin_1",
    "encodings.ascii",
];
/// A file read for its imports is read up to this size; the rest of a larger file is not looked at.
const MAX_READ: u64 = 4 << 20;
/// All the files read for their imports, together, up to this size; the files after it are listed but not read.
const MAX_TOTAL: u64 = 128 << 20;
/// One import statement is joined with at most this many continuation lines, and up to this many bytes.
const MAX_CONT_LINES: usize = 200;
const MAX_STATEMENT: usize = 64 << 10;
/// The names one file may import (each counted once); the others are not followed.
const MAX_NAMES: usize = 4096;
/// A name longer than this, or with more parts, is not a module name worth following.
const MAX_NAME: usize = 256;
const MAX_PARTS: usize = 32;
/// The files the imports of one file may lead to (each counted once), and their paths together in bytes; the others are not followed.
const MAX_FOUND: usize = 4096;
const MAX_FOUND_BYTES: usize = 256 << 10;
/// The time of the whole scan. GIMP 3.2.8 takes 0.07 s after its install and 0.3 s on a cold disk.
const MAX_TIME: Duration = Duration::from_secs(10);
/// The folders of `sys.path` taken from the layout.
const MAX_PATHS: usize = 64;
/// The lookups in the index for the whole tree (one per part of a name tried in a folder). GIMP 3.2.8 makes 14 715.
const MAX_LOOKUPS: u64 = 1_000_000;
/// How many files are worked at a time (read, parsed and resolved by `READERS` threads); only their resolved paths are kept until they are merged.
const BATCH: usize = 64;
/// How many threads work a batch: on a cold cache the time is the wait for the disk, and more reads at a time cut it.
const READERS: usize = 8;

/// The folders of `sys.path` of the tree, from its layout alone: each `usr/lib*/python3.N` that holds `os.py`, its `lib-dynload`, and the
/// `site-packages` and `dist-packages` folders of the usual places, at most `MAX_PATHS`. `files` are the paths of the `.py` files of the tree.
pub fn sys_path(files: &HashSet<&str>) -> Vec<String> {
    let mut libs: Vec<&str> = files
        .iter()
        .filter_map(|f| f.strip_suffix("/os.py"))
        .filter(|d| is_stdlib(d))
        .collect();
    libs.sort();
    // A folder of packages has 4 or 5 components: only those prefixes of each file are looked at (the work is linear in the size of the index).
    let mut extra: HashSet<&str> = HashSet::new();
    for f in files {
        let comps: Vec<&str> = f.splitn(7, '/').collect();
        for k in [4, 5] {
            if comps.len() > k {
                let len = comps[..k].iter().map(|c| c.len()).sum::<usize>() + k - 1;
                let d = &f[..len];
                if is_packages(d) {
                    extra.insert(d);
                }
            }
        }
    }
    let mut extra: Vec<&str> = extra.into_iter().collect();
    extra.sort();
    let mut seen: HashSet<String> = HashSet::new();
    let mut dirs: Vec<String> = Vec::new();
    let candidates = libs
        .iter()
        .flat_map(|l| [l.to_string(), format!("{l}/lib-dynload")])
        .chain(extra.into_iter().map(String::from));
    for d in candidates {
        if dirs.len() == MAX_PATHS {
            break;
        }
        if seen.insert(d.clone()) {
            dirs.push(d);
        }
    }
    dirs
}

/// `usr/lib*/python3.N` or `usr/local/lib*/python3.N`.
fn is_stdlib(d: &str) -> bool {
    let c: Vec<&str> = d.split('/').collect();
    let base = match c.as_slice() {
        ["usr", lib, py] if lib.starts_with("lib") => py,
        ["usr", "local", lib, py] if lib.starts_with("lib") => py,
        _ => return false,
    };
    base.strip_prefix("python3.")
        .is_some_and(|v| !v.is_empty() && v.len() <= 3 && v.bytes().all(|b| b.is_ascii_digit()))
}

/// `usr/lib*/python3/dist-packages`, `usr/lib*/python3.N/{site,dist}-packages`, and the same under `usr/local`.
fn is_packages(d: &str) -> bool {
    let c: Vec<&str> = d.split('/').collect();
    let (py, last) = match c.as_slice() {
        ["usr", lib, py, last] if lib.starts_with("lib") => (py, last),
        ["usr", "local", lib, py, last] if lib.starts_with("lib") => (py, last),
        _ => return false,
    };
    let py_ok = *py == "python3"
        || py.strip_prefix("python3.").is_some_and(|v| {
            !v.is_empty() && v.len() <= 3 && v.bytes().all(|b| b.is_ascii_digit())
        });
    py_ok && (*last == "site-packages" || *last == "dist-packages")
}

fn under(f: &str, dirs: &[String]) -> bool {
    dirs.iter()
        .any(|d| f.len() > d.len() && f.starts_with(d.as_str()) && f.as_bytes()[d.len()] == b'/')
}

/// Open a regular file of the tree for reading, below its root whatever its links are (`treefs`): never through a link at its last component, never a
/// device, never waiting on a pipe.
fn open(tree: &crate::treefs::Tree, rel: &str) -> Option<File> {
    tree.open_regular_nofollow(Path::new(rel)).ok()
}

/// The programs: the `.py` files outside the folders of `sys.path` whose first line is a Python shebang. Only the first line of each is read (256 bytes,
/// one file of the index at most once), until `deadline`.
pub fn programs(
    tree: &crate::treefs::Tree,
    files: &[&str],
    paths: &[String],
    deadline: Instant,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
    for (i, f) in files.iter().enumerate() {
        if i.is_multiple_of(256) && Instant::now() >= deadline {
            break;
        }
        if under(f, paths) {
            continue;
        }
        let Some(mut h) = open(tree, f) else { continue };
        let n = h.read(&mut buf).unwrap_or(0);
        let line = buf[..n].split(|b| *b == b'\n').next().unwrap_or(&[]);
        if line.starts_with(b"#!") && line.windows(6).any(|w| w == b"python") {
            out.push(f.to_string());
        }
    }
    out
}

/// The names one source imports, each once, at most `MAX_NAMES`, as `(name, level)`: the level is the number of dots of a relative import (its package is
/// that many folders up from the file, at most `MAX_PARTS`), 0 for an absolute one. Only the lines that start an import statement are looked at, joined
/// with their continuation (an open parenthesis or a final backslash, up to `MAX_CONT_LINES` lines); a statement, its first line too, is cut at
/// `MAX_STATEMENT` bytes. The work is linear in the size of the text and the memory is one statement, so a parenthesis in a string changes nothing.
pub fn imports(text: &str) -> Vec<(String, usize)> {
    imports_until(text, Instant::now() + MAX_TIME)
}

fn imports_until(text: &str, deadline: Instant) -> Vec<(String, usize)> {
    let mut found: Vec<(String, usize)> = Vec::new();
    let mut seen: HashSet<(String, usize)> = HashSet::new();
    let mut add = |name: String, level: usize, found: &mut Vec<(String, usize)>| {
        if found.len() < MAX_NAMES
            && name.len() <= MAX_NAME
            && name.split('.').count() <= MAX_PARTS
            && seen.insert((name.clone(), level))
        {
            found.push((name, level));
        }
    };
    let mut lines = text.lines();
    let mut count = 0usize;
    while let Some(line) = lines.next() {
        count += 1;
        if found.len() >= MAX_NAMES || (count.is_multiple_of(1024) && Instant::now() >= deadline) {
            break;
        }
        let t = line.trim_start_matches([' ', '\t']);
        let is_import = t
            .strip_prefix("import")
            .is_some_and(|r| r.starts_with([' ', '\t']));
        let is_from = t
            .strip_prefix("from")
            .is_some_and(|r| r.starts_with([' ', '\t']));
        if !is_import && !is_from {
            continue;
        }
        // each statement can cost up to MAX_NAMES names: the deadline is checked before each one
        if Instant::now() >= deadline {
            break;
        }
        let mut buf = cut(strip_comment(t).trim_end(), MAX_STATEMENT).to_string();
        let depth = |s: &str| s.matches('(').count() as isize - s.matches(')').count() as isize;
        let mut open = depth(&buf);
        let mut joined = 0;
        while (buf.ends_with('\\') || open > 0)
            && joined < MAX_CONT_LINES
            && buf.len() < MAX_STATEMENT
        {
            let Some(next) = lines.next() else { break };
            if buf.ends_with('\\') {
                buf.pop();
            }
            let next = cut(
                strip_comment(next).trim(),
                MAX_STATEMENT - buf.len().min(MAX_STATEMENT),
            );
            open += depth(next);
            buf.push(' ');
            buf.push_str(next);
            joined += 1;
        }
        let room = MAX_NAMES - found.len();
        if is_import {
            for n in names(&buf["import".len()..], room) {
                add(n, 0, &mut found);
            }
            continue;
        }
        let rest = buf["from".len()..].trim_start();
        let Some((module, what)) = split_from(rest) else {
            continue;
        };
        let dots = module.bytes().take_while(|b| *b == b'.').count();
        if dots > MAX_PARTS {
            continue;
        }
        let module = &module[dots..];
        // a module longer than a name can be is skipped before any name is built from it
        if module.len() > MAX_NAME
            || !module
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        {
            continue;
        }
        if !module.is_empty() {
            add(module.to_string(), dots, &mut found);
        }
        if dots == 0 && module.is_empty() {
            continue;
        }
        for s in names(what, room).into_iter().filter(|n| n != "*") {
            let n = if module.is_empty() {
                s
            } else {
                format!("{module}.{s}")
            };
            add(n, dots, &mut found);
        }
    }
    found
}

fn parent(p: &str) -> &str {
    p.rsplit_once('/').map_or("", |(d, _)| d)
}

/// At most `max` bytes of `s`, cut at a character boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn strip_comment(l: &str) -> &str {
    // A `#` inside a string of an import line is not a case worth reading: the names of modules have none.
    l.split('#').next().unwrap_or("")
}

/// `X import Y` → (`X`, `Y`).
fn split_from(rest: &str) -> Option<(&str, &str)> {
    let end = rest.find([' ', '\t'])?;
    let (module, tail) = rest.split_at(end);
    let tail = tail.trim_start().strip_prefix("import")?;
    tail.starts_with([' ', '\t', '(']).then_some((module, tail))
}

/// The names of `a, b as c, (d, e)`, at most `max`.
fn names(part: &str, max: usize) -> Vec<String> {
    part.split(',')
        .filter_map(|n| {
            let n = n
                .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
                .find(|w| !w.is_empty())?;
            n.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                .then(|| n.to_string())
        })
        .take(max)
        .collect()
}

/// The files of a module name, from the first base where it is found: the `__init__.py` of each package on the way, then the module itself. Each part
/// tried in a base costs one lookup of `lookups`; none is made when they are spent.
fn resolve(name: &str, bases: &[&str], files: &HashSet<&str>, lookups: &AtomicU64) -> Vec<String> {
    let parts: Vec<&str> = name.split('.').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Vec::new();
    }
    for base in bases {
        let mut out = Vec::new();
        let mut cur = base.to_string();
        let mut found = true;
        for (i, part) in parts.iter().enumerate() {
            if lookups.fetch_add(1, Ordering::Relaxed) >= MAX_LOOKUPS {
                return Vec::new();
            }
            let pkg = if cur.is_empty() {
                part.to_string()
            } else {
                format!("{cur}/{part}")
            };
            let init = format!("{pkg}/__init__.py");
            let module = format!("{pkg}.py");
            if files.contains(init.as_str()) {
                out.push(init);
                cur = pkg;
            } else if i == parts.len() - 1 && files.contains(module.as_str()) {
                out.push(module);
            } else {
                found = false;
                break;
            }
        }
        if found && !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

/// What the files of the tree share while they are worked.
struct Scan<'a> {
    tree: &'a crate::treefs::Tree,
    set: HashSet<&'a str>,
    paths: Vec<&'a str>,
    bytes: AtomicU64,
    lookups: AtomicU64,
    deadline: Instant,
}

impl Scan<'_> {
    /// Read one file, find its imports and resolve them: its files, each once (the text and the names are dropped here).
    fn one(&self, f: &str) -> Vec<String> {
        if Instant::now() >= self.deadline {
            return Vec::new();
        }
        let Some(h) = open(self.tree, f) else {
            return Vec::new();
        };
        let size = h
            .metadata()
            .map(|m| m.len().min(MAX_READ))
            .unwrap_or(MAX_READ);
        if self
            .bytes
            .fetch_add(size, Ordering::Relaxed)
            .saturating_add(size)
            > MAX_TOTAL
        {
            return Vec::new();
        }
        let mut text = Vec::new();
        if h.take(size).read_to_end(&mut text).is_err() {
            return Vec::new();
        }
        let own = parent(f);
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        let mut out_bytes = 0;
        for (name, level) in imports_until(&String::from_utf8_lossy(&text), self.deadline) {
            if Instant::now() >= self.deadline {
                return out;
            }
            let found = if level > 0 {
                let mut base = own;
                for _ in 1..level {
                    base = parent(base);
                }
                resolve(&name, &[base], &self.set, &self.lookups)
            } else {
                let mut bases = vec![own];
                bases.extend(self.paths.iter().copied());
                resolve(&name, &bases, &self.set, &self.lookups)
            };
            for g in found {
                if out.len() == MAX_FOUND || out_bytes + g.len() > MAX_FOUND_BYTES {
                    return out;
                }
                if seen.insert(g.clone()) {
                    out_bytes += g.len();
                    out.push(g);
                }
            }
        }
        out
    }

    /// The files of each file of a batch, in its order; the batch is worked by `READERS` threads.
    fn batch(&self, files: &[String]) -> Vec<Vec<String>> {
        if files.len() < 2 * READERS {
            return files.iter().map(|f| self.one(f)).collect();
        }
        let mut out: Vec<Vec<String>> = vec![Vec::new(); files.len()];
        let chunk = files.len().div_ceil(READERS);
        std::thread::scope(|s| {
            for (part, slots) in files.chunks(chunk).zip(out.chunks_mut(chunk)) {
                s.spawn(move || {
                    for (f, slot) in part.iter().zip(slots.iter_mut()) {
                        *slot = self.one(f);
                    }
                });
            }
        });
        out
    }
}

/// The first Python files of the tree, in the order they are best compiled (breadth first from the programs), as paths relative to the tree.
/// `files` are the `.py` regular files of the signed index.
pub fn first_files(tree: &Path, files: &[&str]) -> Vec<String> {
    first_files_until(tree, files, Instant::now() + MAX_TIME)
}

fn first_files_until(tree: &Path, files: &[&str], deadline: Instant) -> Vec<String> {
    let Ok(tree) = crate::treefs::Tree::open(tree) else {
        return Vec::new();
    };
    let tree = &tree;
    let set: HashSet<&str> = files.iter().copied().collect();
    let paths = sys_path(&set);
    let lookups = AtomicU64::new(0);
    let path_refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut todo: Vec<String> = programs(tree, files, &paths, deadline);
    for n in FIXED {
        todo.extend(resolve(n, &path_refs, &set, &lookups));
    }
    for d in &paths {
        if Instant::now() >= deadline {
            break;
        }
        let prefix = format!("{d}/gi/");
        if set.contains(format!("{prefix}__init__.py").as_str()) {
            let mut private: Vec<&str> = files
                .iter()
                .copied()
                .filter(|f| {
                    f.strip_prefix(prefix.as_str())
                        .is_some_and(|r| r.starts_with('_') && !r.contains('/'))
                })
                .collect();
            private.sort();
            todo.extend(private.into_iter().map(String::from));
            todo.extend(resolve("cairo", &path_refs, &set, &lookups));
        }
    }
    let scan = Scan {
        tree,
        set,
        paths: path_refs,
        bytes: AtomicU64::new(0),
        lookups,
        deadline,
    };
    // Breadth first, by waves: the programs and the fixed list, then what they import, and so on (the same order as one queue). A wave is worked in
    // batches; the results of a batch are merged in order, so the list does not depend on the threads.
    let mut seen: HashSet<String> = HashSet::new();
    let mut wave: Vec<String> = todo
        .into_iter()
        .filter(|f| seen.insert(f.clone()))
        .collect();
    let mut first = Vec::new();
    while !wave.is_empty() && Instant::now() < deadline {
        let mut next = Vec::new();
        for batch in wave.chunks(BATCH) {
            for found in scan.batch(batch) {
                for g in found {
                    if seen.insert(g.clone()) {
                        next.push(g);
                    }
                }
            }
        }
        first.append(&mut wave);
        wave = next;
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_are_read_from_import_lines_only() {
        let src = "\"\"\"doc ( with a parenthesis\nimport fake\n\"\"\"\nimport os, sys as s\nfrom . import _a, _b\nfrom .. sub import x\nfrom gi.repository import (Gimp,\n    Gio)  # comment\nfrom x import *\nimport a.b \\\n  , c\nimport os\n";
        let got = imports(src);
        let has = |n: &str, l: usize| got.iter().any(|(x, y)| x == n && *y == l);
        assert!(has("os", 0) && has("sys", 0));
        assert!(has("_a", 1) && has("_b", 1));
        assert!(
            has("gi.repository", 0) && has("gi.repository.Gimp", 0) && has("gi.repository.Gio", 0)
        );
        assert!(has("x", 0) && !got.iter().any(|(n, _)| n == "x.*"));
        assert!(has("a.b", 0) && has("c", 0));
        // each name once
        assert_eq!(got.iter().filter(|(n, l)| n == "os" && *l == 0).count(), 1);
        // a line inside a docstring that starts with `import` is read too: it only adds work to the list, never removes a file
        assert!(has("fake", 0));
    }

    /// The rules on a small tree: the programs are the `.py` outside `sys.path` with a Python shebang (a module of the standard library with one is not a
    /// program); their imports are followed (absolute, relative, a package and its `__init__`); the fixed list, the private modules of `gi` and pycairo
    /// are in; a module nothing imports is not; the programs come first.
    #[test]
    fn first_files_follow_the_rules() {
        let t = std::env::temp_dir().join(format!("panpak-pyfirst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let files: &[(&str, &str)] = &[
            ("usr/lib/python3.13/os.py", "import abc\n"),
            ("usr/lib/python3.13/abc.py", ""),
            ("usr/lib/python3.13/site.py", "import os\n"),
            (
                "usr/lib/python3.13/encodings/__init__.py",
                "from . import aliases\n",
            ),
            ("usr/lib/python3.13/encodings/aliases.py", ""),
            ("usr/lib/python3.13/encodings/utf_8.py", ""),
            (
                "usr/lib/python3.13/tabnanny.py",
                "#!/usr/bin/env python3\nimport tokenize\n",
            ),
            ("usr/lib/python3.13/tokenize.py", ""),
            (
                "usr/lib/python3/dist-packages/gi/__init__.py",
                "from ._gi import x\n",
            ),
            ("usr/lib/python3/dist-packages/gi/_gi.py", ""),
            ("usr/lib/python3/dist-packages/gi/_option.py", ""),
            ("usr/lib/python3/dist-packages/gi/overrides/Gtk.py", ""),
            ("usr/lib/python3/dist-packages/cairo/__init__.py", ""),
            (
                "usr/share/app/main.py",
                "#!/usr/bin/python3\nimport os, helper\nfrom pkg.sub import thing\nimport gi\n",
            ),
            ("usr/share/app/helper.py", "from . import sibling\n"),
            ("usr/share/app/sibling.py", ""),
            ("usr/share/app/pkg/__init__.py", ""),
            ("usr/share/app/pkg/sub.py", ""),
            ("usr/share/app/unused.py", "import abc\n"),
            (
                "usr/share/app/notes.py",
                "# not a program\nimport tokenize\n",
            ),
        ];
        for (f, text) in files {
            let path = t.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let names: Vec<&str> = files.iter().map(|(f, _)| *f).collect();
        let got = first_files(&t, &names);
        let _ = std::fs::remove_dir_all(&t);
        assert_eq!(
            got.first().map(String::as_str),
            Some("usr/share/app/main.py"),
            "{got:?}"
        );
        for want in [
            "usr/share/app/helper.py",
            "usr/share/app/sibling.py",
            "usr/share/app/pkg/__init__.py",
            "usr/share/app/pkg/sub.py",
            "usr/lib/python3.13/os.py",
            "usr/lib/python3.13/abc.py",
            "usr/lib/python3.13/site.py",
            "usr/lib/python3.13/encodings/__init__.py",
            "usr/lib/python3.13/encodings/aliases.py",
            "usr/lib/python3.13/encodings/utf_8.py",
            "usr/lib/python3/dist-packages/gi/__init__.py",
            "usr/lib/python3/dist-packages/gi/_gi.py",
            "usr/lib/python3/dist-packages/gi/_option.py",
            "usr/lib/python3/dist-packages/cairo/__init__.py",
        ] {
            assert!(
                got.iter().any(|g| g == want),
                "{want} is missing from {got:?}"
            );
        }
        for not in [
            "usr/lib/python3.13/tabnanny.py",
            "usr/lib/python3.13/tokenize.py",
            "usr/share/app/unused.py",
            "usr/share/app/notes.py",
            "usr/lib/python3/dist-packages/gi/overrides/Gtk.py",
        ] {
            assert!(
                !got.iter().any(|g| g == not),
                "{not} should not be in {got:?}"
            );
        }
    }

    /// A parenthesis that is never closed: the statement takes at most `MAX_CONT_LINES` lines, the lines after it are read again as lines, and the
    /// work stays linear (a file of 200 000 lines is read in well under a second, also in a debug build).
    #[test]
    fn an_open_parenthesis_is_bounded() {
        let mut src = String::from("from x import (a,\n");
        for i in 0..200_000 {
            src.push_str(&format!("    n{i},\n"));
        }
        src.push_str("import after\n");
        let t = std::time::Instant::now();
        let got = imports(&src);
        assert!(t.elapsed().as_secs_f64() < 5.0, "{:?}", t.elapsed());
        assert!(
            got.iter().any(|(n, _)| n == "x.a"),
            "{:?}",
            &got[..3.min(got.len())]
        );
        assert!(got.iter().any(|(n, _)| n == "after"));
        assert!(got.len() < 400, "{}", got.len());
    }

    /// Names that lead to deep chains of packages: one file gives at most `MAX_FOUND` files, so a batch holds at most `BATCH` times that.
    #[test]
    fn the_files_of_a_file_are_bounded() {
        let t = std::env::temp_dir().join(format!("panpak-pyfirst-deep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let mut names: Vec<String> = Vec::new();
        let mut src = String::new();
        for i in 0..300 {
            let mut d = format!("p{i}");
            let mut dotted = format!("p{i}");
            for j in 0..20 {
                names.push(format!("{d}/__init__.py"));
                d = format!("{d}/q{j}");
                dotted = format!("{dotted}.q{j}");
            }
            names.push(format!("{d}/__init__.py"));
            src.push_str(&format!("import {dotted}\n"));
        }
        names.push("m.py".into());
        for n in &names {
            let path = t.join(n);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
        }
        std::fs::write(t.join("m.py"), &src).unwrap();
        let set: HashSet<&str> = names.iter().map(String::as_str).collect();
        let tf = crate::treefs::Tree::open(&t).unwrap();
        let scan = Scan {
            tree: &tf,
            set,
            paths: Vec::new(),
            bytes: AtomicU64::new(0),
            lookups: AtomicU64::new(0),
            deadline: Instant::now() + MAX_TIME,
        };
        let got = scan.one("m.py");
        let _ = std::fs::remove_dir_all(&t);
        assert_eq!(
            got.len(),
            MAX_FOUND,
            "300 chains of 21 files: {}",
            got.len()
        );
    }

    /// One line of 4 MiB is cut at `MAX_STATEMENT`; a relative import of more than `MAX_PARTS` levels is not followed.
    #[test]
    fn a_long_line_and_a_deep_level_are_bounded() {
        // the line is cut at MAX_STATEMENT: a name placed after the cut is not read
        // (spaces, so that the name after the cut would be the first name read without it)
        let mut src = String::from("import a,");
        src.push_str(&" ".repeat(MAX_STATEMENT));
        src.push_str("zz\nimport after\n");
        let got = imports(&src);
        assert!(
            got.iter().any(|(n, _)| n == "a") && got.iter().any(|(n, _)| n == "after"),
            "{got:?}"
        );
        assert!(
            !got.iter().any(|(n, _)| n == "zz"),
            "a name after the cut was read"
        );
        // a level of MAX_PARTS is followed, one more is not
        let deep = format!(
            "from {}x import n\nfrom {}y import m\n",
            ".".repeat(MAX_PARTS),
            ".".repeat(MAX_PARTS + 1)
        );
        let got = imports(&deep);
        assert!(got.contains(&("x".to_string(), MAX_PARTS)), "{got:?}");
        assert!(!got.iter().any(|(n, _)| n == "y" || n == "y.m"), "{got:?}");
        assert_eq!(cut("a\u{e8}b", 2), "a");
    }

    /// A module longer than a name: no name is built from it, so many names after it cost nothing.
    #[test]
    fn a_long_module_builds_no_names() {
        // 64 statements of 64 KiB (a file of 4 MiB): building the names would copy about 15 GB
        let src = format!(
            "from {} import {}\n",
            "m".repeat(MAX_STATEMENT - 8 * 1024),
            "a,".repeat(4000)
        )
        .repeat(64);
        let t = Instant::now();
        let got = imports(&src);
        assert!(got.is_empty(), "{:?}", &got[..2.min(got.len())]);
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    }

    /// A file deep in the tree: the paths it leads to are long, and they are kept up to `MAX_FOUND_BYTES` together.
    #[test]
    fn the_bytes_of_the_files_of_a_file_are_bounded() {
        let t = std::env::temp_dir().join(format!("panpak-pyfirst-long-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let own = vec!["d".repeat(200); 15].join("/");
        let mut names: Vec<String> = Vec::new();
        let mut src = String::new();
        for i in 0..2000 {
            names.push(format!("{own}/m{i}.py"));
            src.push_str(&format!("import m{i}\n"));
        }
        names.push(format!("{own}/main.py"));
        for n in &names {
            let path = t.join(n);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
        }
        std::fs::write(t.join(format!("{own}/main.py")), &src).unwrap();
        let set: HashSet<&str> = names.iter().map(String::as_str).collect();
        let tf = crate::treefs::Tree::open(&t).unwrap();
        let scan = Scan {
            tree: &tf,
            set,
            paths: Vec::new(),
            bytes: AtomicU64::new(0),
            lookups: AtomicU64::new(0),
            deadline: Instant::now() + MAX_TIME,
        };
        let got = scan.one(&format!("{own}/main.py"));
        let _ = std::fs::remove_dir_all(&t);
        let total: usize = got.iter().map(String::len).sum();
        assert!(
            total <= MAX_FOUND_BYTES && got.len() < 2000 && !got.is_empty(),
            "{} paths, {total} bytes",
            got.len()
        );
    }

    /// Deep paths in the index: the walk of the layout looks only at prefixes of 4 and 5 parts, so it stays linear.
    #[test]
    fn deep_paths_do_not_slow_the_layout() {
        let deep: Vec<String> = (0..2000)
            .map(|i| format!("{}/x{i}.py", vec!["a"; 2000].join("/")))
            .collect();
        let mut names: Vec<&str> = deep.iter().map(String::as_str).collect();
        names.push("usr/lib/python3/dist-packages/x.py");
        let set: HashSet<&str> = names.into_iter().collect();
        let t = Instant::now();
        let paths = sys_path(&set);
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        assert_eq!(paths, ["usr/lib/python3/dist-packages"]);
    }

    /// Each part tried is one lookup; the time of the scan is bounded by its deadline.
    #[test]
    fn lookups_count_parts_and_the_scan_has_a_deadline() {
        let set: HashSet<&str> = ["a/__init__.py", "a/b/__init__.py", "a/b/c.py"]
            .into_iter()
            .collect();
        let lookups = AtomicU64::new(0);
        assert_eq!(resolve("a.b.c", &[""], &set, &lookups).len(), 3);
        assert_eq!(lookups.load(Ordering::Relaxed), 3);
        let t = std::env::temp_dir().join(format!("panpak-pyfirst-time-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("main.py"), "#!/usr/bin/python3\nimport m\n").unwrap();
        std::fs::write(t.join("m.py"), "").unwrap();
        let names = ["main.py", "m.py"];
        let spent = first_files_until(&t, &names, Instant::now());
        let got = first_files_until(&t, &names, Instant::now() + MAX_TIME);
        // the deadline inside a file: the reading of its lines, and the resolving of its names
        assert!(imports_until("import a\nimport b\n", Instant::now()).is_empty());
        let set: HashSet<&str> = names.into_iter().collect();
        let tf = crate::treefs::Tree::open(&t).unwrap();
        let scan = Scan {
            tree: &tf,
            set,
            paths: Vec::new(),
            bytes: AtomicU64::new(0),
            lookups: AtomicU64::new(0),
            deadline: Instant::now(),
        };
        let late = scan.one("main.py");
        let _ = std::fs::remove_dir_all(&t);
        assert!(spent.is_empty(), "{spent:?}");
        assert_eq!(got, ["main.py", "m.py"]);
        assert!(late.is_empty(), "{late:?}");
    }

    /// Relative imports of level 1 and 2 and `from .pkg import y`, end to end on a small tree.
    #[test]
    fn relative_imports_find_their_package() {
        let t = std::env::temp_dir().join(format!("panpak-pyfirst-rel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let files: &[(&str, &str)] = &[
            (
                "usr/share/app/main.py",
                "#!/usr/bin/python3\nimport top.a.b\n",
            ),
            ("usr/share/app/top/__init__.py", ""),
            ("usr/share/app/top/x.py", ""),
            ("usr/share/app/top/pkg/__init__.py", ""),
            ("usr/share/app/top/pkg/y.py", ""),
            ("usr/share/app/top/a/__init__.py", ""),
            (
                "usr/share/app/top/a/b.py",
                "from .. import x\nfrom ..pkg import y\nfrom . import c\n",
            ),
            ("usr/share/app/top/a/c.py", ""),
        ];
        for (f, text) in files {
            let path = t.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let names: Vec<&str> = files.iter().map(|(f, _)| *f).collect();
        let got = first_files(&t, &names);
        let _ = std::fs::remove_dir_all(&t);
        for want in [
            "usr/share/app/top/x.py",
            "usr/share/app/top/pkg/__init__.py",
            "usr/share/app/top/pkg/y.py",
            "usr/share/app/top/a/c.py",
        ] {
            assert!(
                got.iter().any(|g| g == want),
                "{want} is missing from {got:?}"
            );
        }
    }

    /// Many names in one file: each counted once, at most `MAX_NAMES`; a relative import keeps its level, not a copy of a folder.
    #[test]
    fn the_names_of_a_file_are_bounded() {
        let mut src = String::new();
        for i in 0..100_000 {
            src.push_str(&format!("import m{i}, m{i}\nfrom . import r{i}\n"));
        }
        let got = imports(&src);
        assert_eq!(got.len(), MAX_NAMES);
        assert!(got.iter().all(|(n, l)| n.len() <= MAX_NAME && *l <= 1));
        let long = format!(
            "import {}\nimport {}\nimport ok\n",
            "a".repeat(MAX_NAME + 1),
            vec!["p"; MAX_PARTS + 1].join(".")
        );
        assert_eq!(imports(&long), vec![("ok".to_string(), 0)]);
    }

    /// Many folders of packages in the layout: at most `MAX_PATHS` are taken; the lookups of a tree are bounded by `MAX_LOOKUPS`.
    #[test]
    fn the_folders_and_the_lookups_are_bounded() {
        let mut names: Vec<String> = vec!["usr/lib/python3.13/os.py".into()];
        for i in 0..500 {
            names.push(format!("usr/lib{i}/python3/dist-packages/x.py"));
        }
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let set: HashSet<&str> = refs.iter().copied().collect();
        let paths = sys_path(&set);
        assert_eq!(paths.len(), MAX_PATHS);
        assert_eq!(
            &paths[..2],
            ["usr/lib/python3.13", "usr/lib/python3.13/lib-dynload"]
        );
        let lookups = AtomicU64::new(MAX_LOOKUPS);
        let bases: Vec<&str> = paths.iter().map(String::as_str).collect();
        assert!(
            resolve("os", &bases, &set, &lookups).is_empty(),
            "a lookup was made after the budget"
        );
        let lookups = AtomicU64::new(0);
        assert_eq!(
            resolve("os", &bases, &set, &lookups),
            vec!["usr/lib/python3.13/os.py".to_string()]
        );
    }

    /// The bytes read together are bounded by `MAX_TOTAL`: a file after the budget is listed but not read.
    #[test]
    fn the_bytes_read_are_bounded() {
        let t = std::env::temp_dir().join(format!("panpak-pyfirst-total-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("a")).unwrap();
        std::fs::write(t.join("a/m.py"), "import n\n").unwrap();
        std::fs::write(t.join("a/n.py"), "").unwrap();
        let set: HashSet<&str> = ["a/m.py", "a/n.py"].into_iter().collect();
        let tf = crate::treefs::Tree::open(&t).unwrap();
        let scan = Scan {
            tree: &tf,
            set,
            paths: Vec::new(),
            bytes: AtomicU64::new(MAX_TOTAL),
            lookups: AtomicU64::new(0),
            deadline: Instant::now() + MAX_TIME,
        };
        let spent = scan.one("a/m.py");
        let scan = Scan {
            bytes: AtomicU64::new(0),
            ..scan
        };
        let read = scan.one("a/m.py");
        let _ = std::fs::remove_dir_all(&t);
        assert!(
            spent.is_empty(),
            "a file was read after the budget: {spent:?}"
        );
        assert_eq!(read, vec!["a/n.py".to_string()]);
    }

    #[test]
    fn layout_gives_sys_path() {
        let files = [
            "usr/lib/python3.13/os.py",
            "usr/lib/python3/dist-packages/gi/__init__.py",
            "usr/lib/python3.13/site-packages/x.py",
            "usr/share/app/main.py",
            "opt/python3.13/os.py",
        ];
        let set: HashSet<&str> = files.into_iter().collect();
        assert_eq!(
            sys_path(&set),
            [
                "usr/lib/python3.13",
                "usr/lib/python3.13/lib-dynload",
                "usr/lib/python3.13/site-packages",
                "usr/lib/python3/dist-packages"
            ]
        );
    }
}
