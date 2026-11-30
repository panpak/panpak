// SPDX-License-Identifier: MIT OR Apache-2.0
//! The first Python files of a tree (PANPAK-FORMAT.md §7.6): the sources that the programs of the tree import when they start, found once, when the tree
//! is made, by code of Panpak. Nothing of the tree runs: the folders of `sys.path` come from the layout of the tree, the programs are the `.py` files
//! outside those folders whose first line is a Python shebang, and only the files reached by following the imports from the programs (and a fixed list:
//! what the interpreter loads by itself, and the private modules of PyGObject) are read in full, as text. The names are resolved in the signed index,
//! not on the disk. The list orders the work of the compile: a file it misses is compiled later with the rest, never left out.
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// What the interpreter loads by itself at its start; their imports are followed.
const FIXED: &[&str] = &["site", "encodings", "encodings.aliases", "encodings.utf_8", "encodings.utf_8_sig", "encodings.latin_1", "encodings.ascii"];
/// A file read for its imports is read up to this size; the rest of a larger file is not looked at.
const MAX_READ: u64 = 4 << 20;
/// All the files read for their imports, together, up to this size; the files after it are listed but not read (the work and the memory of the scan,
/// which runs outside the sandbox on files of the package, are bounded).
const MAX_TOTAL: u64 = 128 << 20;
/// One import statement is joined with at most this many continuation lines, and up to this many bytes.
const MAX_CONT_LINES: usize = 200;
const MAX_STATEMENT: usize = 64 << 10;

/// The folders of `sys.path` of the tree, from its layout alone: each `usr/lib*/python3.N` that holds `os.py`, its `lib-dynload`, and the
/// `site-packages` and `dist-packages` folders of the usual places. `files` are the paths of the `.py` files of the tree, relative to it.
pub fn sys_path(files: &HashSet<&str>) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    let add = |d: String, dirs: &mut Vec<String>| {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    };
    let mut libs: Vec<&str> = files.iter().filter_map(|f| f.strip_suffix("/os.py")).filter(|d| is_stdlib(d)).collect();
    libs.sort();
    for lib in &libs {
        add(lib.to_string(), &mut dirs);
        add(format!("{lib}/lib-dynload"), &mut dirs);
    }
    let mut extra: Vec<String> = Vec::new();
    for f in files {
        let mut cur = *f;
        while let Some((parent, _)) = cur.rsplit_once('/') {
            if is_packages(parent) && !extra.iter().any(|e| e == parent) {
                extra.push(parent.to_string());
            }
            cur = parent;
        }
    }
    extra.sort();
    for e in extra {
        add(e, &mut dirs);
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
    base.strip_prefix("python3.").is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
}

/// `usr/lib*/python3/dist-packages`, `usr/lib*/python3.N/{site,dist}-packages`, and the same under `usr/local`.
fn is_packages(d: &str) -> bool {
    let c: Vec<&str> = d.split('/').collect();
    let (py, last) = match c.as_slice() {
        ["usr", lib, py, last] if lib.starts_with("lib") => (py, last),
        ["usr", "local", lib, py, last] if lib.starts_with("lib") => (py, last),
        _ => return false,
    };
    let py_ok = *py == "python3" || py.strip_prefix("python3.").is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
    py_ok && (*last == "site-packages" || *last == "dist-packages")
}

fn under(f: &str, dirs: &[String]) -> bool {
    dirs.iter().any(|d| f.len() > d.len() && f.starts_with(d.as_str()) && f.as_bytes()[d.len()] == b'/')
}

/// Open a file of the tree for reading, never through a link at its last component.
fn open(tree: &Path, rel: &str) -> Option<File> {
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(tree.join(rel)).ok()
}

/// The programs: the `.py` files outside the folders of `sys.path` whose first line is a Python shebang. Only the first line of each is read.
pub fn programs(tree: &Path, files: &[&str], paths: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
    for f in files {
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

/// The names one source imports, as `(name, relative base)`: the base is the folder of a relative import, `None` for an absolute one. Only the lines that
/// start an import statement are looked at, joined with their continuation (an open parenthesis or a final backslash, up to `MAX_CONT_LINES` lines and
/// `MAX_STATEMENT` bytes: the work is linear in the size of the text), so a parenthesis in a string changes nothing.
pub fn imports(text: &str, path: &str) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let t = line.trim_start_matches([' ', '\t']);
        let is_import = t.strip_prefix("import").is_some_and(|r| r.starts_with([' ', '\t']));
        let is_from = t.strip_prefix("from").is_some_and(|r| r.starts_with([' ', '\t']));
        if !is_import && !is_from {
            continue;
        }
        let mut buf = strip_comment(t).trim_end().to_string();
        let depth = |s: &str| s.matches('(').count() as isize - s.matches(')').count() as isize;
        let mut open = depth(&buf);
        let mut joined = 0;
        while (buf.ends_with('\\') || open > 0) && joined < MAX_CONT_LINES && buf.len() < MAX_STATEMENT {
            let Some(next) = lines.next() else { break };
            if buf.ends_with('\\') {
                buf.pop();
            }
            let next = strip_comment(next).trim();
            open += depth(next);
            buf.push(' ');
            buf.push_str(next);
            joined += 1;
        }
        if is_import {
            for n in names(&buf["import".len()..]) {
                found.push((n, None));
            }
            continue;
        }
        let rest = buf["from".len()..].trim_start();
        let Some((module, what)) = split_from(rest) else { continue };
        let dots = module.bytes().take_while(|b| *b == b'.').count();
        let module = &module[dots..];
        if !module.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
            continue;
        }
        let subs: Vec<String> = names(what).into_iter().filter(|n| n != "*").collect();
        if dots > 0 {
            let mut base = parent(path);
            for _ in 1..dots {
                base = parent(base);
            }
            let base = Some(base.to_string());
            if !module.is_empty() {
                found.push((module.to_string(), base.clone()));
            }
            for s in subs {
                let n = if module.is_empty() { s } else { format!("{module}.{s}") };
                found.push((n, base.clone()));
            }
        } else if !module.is_empty() {
            found.push((module.to_string(), None));
            for s in subs {
                found.push((format!("{module}.{s}"), None));
            }
        }
    }
    found
}

fn parent(p: &str) -> &str {
    p.rsplit_once('/').map_or("", |(d, _)| d)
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

/// The names of `a, b as c, (d, e)`.
fn names(part: &str) -> Vec<String> {
    part.replace(['(', ')'], " ")
        .split(',')
        .filter_map(|n| {
            let n = n.split_whitespace().next()?;
            (!n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')).then(|| n.to_string())
        })
        .collect()
}

/// The files of a module name, from the first base where it is found: the `__init__.py` of each package on the way, then the module itself.
fn resolve(name: &str, bases: &[&str], files: &HashSet<&str>) -> Vec<String> {
    'base: for base in bases {
        let mut out = Vec::new();
        let mut cur = base.to_string();
        let parts: Vec<&str> = name.split('.').collect();
        for (i, part) in parts.iter().enumerate() {
            if part.is_empty() {
                continue 'base;
            }
            let pkg = if cur.is_empty() { part.to_string() } else { format!("{cur}/{part}") };
            let init = format!("{pkg}/__init__.py");
            let module = format!("{pkg}.py");
            if files.contains(init.as_str()) {
                out.push(init);
                cur = pkg;
            } else if i == parts.len() - 1 && files.contains(module.as_str()) {
                out.push(module);
            } else {
                continue 'base;
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

/// The first Python files of the tree, in the order they are best compiled (breadth first from the programs), as paths relative to the tree.
/// `files` are the `.py` regular files of the signed index.
pub fn first_files(tree: &Path, files: &[&str]) -> Vec<String> {
    let set: HashSet<&str> = files.iter().copied().collect();
    let paths = sys_path(&set);
    let path_refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut todo: Vec<String> = programs(tree, files, &paths);
    for n in FIXED {
        todo.extend(resolve(n, &path_refs, &set));
    }
    for d in &paths {
        let prefix = format!("{d}/gi/");
        if set.contains(format!("{prefix}__init__.py").as_str()) {
            let mut private: Vec<&str> = files.iter().copied().filter(|f| f.strip_prefix(prefix.as_str()).is_some_and(|r| r.starts_with('_') && !r.contains('/'))).collect();
            private.sort();
            todo.extend(private.into_iter().map(String::from));
            todo.extend(resolve("cairo", &path_refs, &set));
        }
    }
    // Breadth first, by waves: the programs and the fixed list, then what they import, and so on (the same order as one queue). The files of a wave are
    // read by a few threads: on a cold cache the time is the wait for the disk, and more reads at a time cut it.
    let mut seen: HashSet<String> = HashSet::new();
    let mut wave: Vec<String> = todo.into_iter().filter(|f| seen.insert(f.clone())).collect();
    let mut first = Vec::new();
    let budget = std::sync::atomic::AtomicU64::new(0);
    while !wave.is_empty() {
        let found_by_file = imports_all(tree, &wave, &budget);
        let mut next = Vec::new();
        for (f, found) in wave.iter().zip(found_by_file) {
            let own = parent(f).to_string();
            for (name, base) in found {
                let found = match &base {
                    Some(b) => resolve(&name, &[b.as_str()], &set),
                    None => {
                        let mut bases = vec![own.as_str()];
                        bases.extend(path_refs.iter().copied());
                        resolve(&name, &bases, &set)
                    }
                };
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

/// How many threads read the files of a wave.
const READERS: usize = 8;

/// The imports of each file, in the order given (none for a file that cannot be read). Each thread reads and parses one file at a time, so the
/// memory is a few files; `budget` counts the bytes all the files have taken together (at most `MAX_TOTAL`).
fn imports_all(tree: &Path, files: &[String], budget: &std::sync::atomic::AtomicU64) -> Vec<Vec<(String, Option<String>)>> {
    use std::sync::atomic::Ordering;
    let one = |f: &String| {
        let Some(h) = open(tree, f) else { return Vec::new() };
        let size = h.metadata().map(|m| m.len().min(MAX_READ)).unwrap_or(MAX_READ);
        if budget.fetch_add(size, Ordering::Relaxed).saturating_add(size) > MAX_TOTAL {
            return Vec::new();
        }
        let mut text = Vec::new();
        if h.take(size).read_to_end(&mut text).is_err() {
            return Vec::new();
        }
        imports(&String::from_utf8_lossy(&text), f)
    };
    if files.len() < 2 * READERS {
        return files.iter().map(one).collect();
    }
    let mut out: Vec<Vec<(String, Option<String>)>> = vec![Vec::new(); files.len()];
    let chunk = files.len().div_ceil(READERS);
    std::thread::scope(|s| {
        for (part, slots) in files.chunks(chunk).zip(out.chunks_mut(chunk)) {
            s.spawn(move || {
                for (f, slot) in part.iter().zip(slots.iter_mut()) {
                    *slot = one(f);
                }
            });
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_are_read_from_import_lines_only() {
        let src = "\"\"\"doc ( with a parenthesis\nimport fake\n\"\"\"\nimport os, sys as s\nfrom . import _a, _b\nfrom .. sub import x\nfrom gi.repository import (Gimp,\n    Gio)  # comment\nfrom x import *\nimport a.b \\\n  , c\n";
        let got = imports(src, "p/q/m.py");
        let has = |n: &str, b: Option<&str>| got.iter().any(|(x, y)| x == n && y.as_deref() == b);
        assert!(has("os", None) && has("sys", None));
        assert!(has("_a", Some("p/q")) && has("_b", Some("p/q")));
        assert!(has("gi.repository", None) && has("gi.repository.Gimp", None) && has("gi.repository.Gio", None));
        assert!(has("x", None) && !got.iter().any(|(n, _)| n == "x.*"));
        assert!(has("a.b", None) && has("c", None));
        // a line inside a docstring that starts with `import` is read too: it only adds work to the list, never removes a file
        assert!(has("fake", None));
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
            ("usr/lib/python3.13/encodings/__init__.py", "from . import aliases\n"),
            ("usr/lib/python3.13/encodings/aliases.py", ""),
            ("usr/lib/python3.13/encodings/utf_8.py", ""),
            ("usr/lib/python3.13/tabnanny.py", "#!/usr/bin/env python3\nimport tokenize\n"),
            ("usr/lib/python3.13/tokenize.py", ""),
            ("usr/lib/python3/dist-packages/gi/__init__.py", "from ._gi import x\n"),
            ("usr/lib/python3/dist-packages/gi/_gi.py", ""),
            ("usr/lib/python3/dist-packages/gi/_option.py", ""),
            ("usr/lib/python3/dist-packages/gi/overrides/Gtk.py", ""),
            ("usr/lib/python3/dist-packages/cairo/__init__.py", ""),
            ("usr/share/app/main.py", "#!/usr/bin/python3\nimport os, helper\nfrom pkg.sub import thing\nimport gi\n"),
            ("usr/share/app/helper.py", "from . import sibling\n"),
            ("usr/share/app/sibling.py", ""),
            ("usr/share/app/pkg/__init__.py", ""),
            ("usr/share/app/pkg/sub.py", ""),
            ("usr/share/app/unused.py", "import abc\n"),
            ("usr/share/app/notes.py", "# not a program\nimport tokenize\n"),
        ];
        for (f, text) in files {
            let path = t.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let names: Vec<&str> = files.iter().map(|(f, _)| *f).collect();
        let got = first_files(&t, &names);
        let _ = std::fs::remove_dir_all(&t);
        assert_eq!(got.first().map(String::as_str), Some("usr/share/app/main.py"), "{got:?}");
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
            assert!(got.iter().any(|g| g == want), "{want} is missing from {got:?}");
        }
        for not in ["usr/lib/python3.13/tabnanny.py", "usr/lib/python3.13/tokenize.py", "usr/share/app/unused.py", "usr/share/app/notes.py", "usr/lib/python3/dist-packages/gi/overrides/Gtk.py"] {
            assert!(!got.iter().any(|g| g == not), "{not} should not be in {got:?}");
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
        let got = imports(&src, "m.py");
        assert!(t.elapsed().as_secs_f64() < 5.0, "{:?}", t.elapsed());
        assert!(got.iter().any(|(n, _)| n == "x.a"), "{:?}", &got[..3.min(got.len())]);
        assert!(got.iter().any(|(n, _)| n == "after"));
        assert!(got.len() < 400, "{}", got.len());
    }

    #[test]
    fn layout_gives_sys_path() {
        let files = ["usr/lib/python3.13/os.py", "usr/lib/python3/dist-packages/gi/__init__.py", "usr/lib/python3.13/site-packages/x.py", "usr/share/app/main.py", "opt/python3.13/os.py"];
        let set: HashSet<&str> = files.into_iter().collect();
        assert_eq!(sys_path(&set), ["usr/lib/python3.13", "usr/lib/python3.13/lib-dynload", "usr/lib/python3.13/site-packages", "usr/lib/python3/dist-packages"]);
    }
}
