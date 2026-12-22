// SPDX-License-Identifier: MIT OR Apache-2.0
//! A library included in the package wins over a system library with the same SONAME.
//!
//! Two shared libraries are built with Zig in a temporary folder: a "system" one that has only
//! `foo_old`, and an "included" one that has only `foo_new`, both named `libfoo.so.1`. A program
//! that calls `foo_new` is run with the library folders `apply` makes from the decisions of
//! `decide`. With the system library the loader stops with "symbol lookup error". Nothing is
//! installed and nothing outside the temporary folder is touched. Zig is found by the search of `scripts/zig-env.sh` (also the venv of the main
//! working tree from a git worktree); without it the test stops at once, saying where it looked and how to make it.
#[path = "../../testsupport/skip.rs"]
mod skip;
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use panpak_core::abi::{apply, decide, Source};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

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
        panic!(
            "Zig is missing, so this test cannot run (this is not a defect of the code):\n{why}"
        );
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
        .is_ok_and(|o| {
            if !o.status.success() {
                eprintln!("zig cc {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            }
            o.status.success()
        })
}

struct Lab {
    dir: PathBuf,
}

impl Lab {
    fn new() -> Option<Lab> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("panpak-bundle-first-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["sys", "tree/lib", "tree/bin", "store"] {
            fs::create_dir_all(dir.join(d)).ok()?;
        }
        fs::write(dir.join("old.c"), "int foo_old(void) { return 1; }\n").ok()?;
        fs::write(dir.join("new.c"), "int foo_new(void) { return 2; }\n").ok()?;
        fs::write(
            dir.join("main.c"),
            "#include <stdio.h>\nint foo_new(void);\nint main(void) { printf(\"%d\\n\", foo_new()); return 0; }\n",
        )
        .ok()?;
        let ok = zig_cc(
            &dir,
            &[
                "-shared",
                "-fPIC",
                "-Wl,-soname,libfoo.so.1",
                "-o",
                "sys/libfoo.so.1",
                "old.c",
            ],
        ) && zig_cc(
            &dir,
            &[
                "-shared",
                "-fPIC",
                "-Wl,-soname,libfoo.so.1",
                "-o",
                "tree/lib/libfoo.so.1",
                "new.c",
            ],
        ) && zig_cc(
            &dir,
            &[
                "-o",
                "tree/bin/app",
                "main.c",
                "tree/lib/libfoo.so.1",
                "-Wl,-z,now",
            ],
        );
        ok.then_some(Lab { dir })
    }

    fn host(&self) -> HashMap<String, PathBuf> {
        HashMap::from([("libfoo.so.1".to_string(), self.dir.join("sys/libfoo.so.1"))])
    }

    fn bundled(&self) -> HashMap<String, PathBuf> {
        HashMap::from([("libfoo.so.1".to_string(), PathBuf::from("lib/libfoo.so.1"))])
    }

    /// Run the program with the library folders of these decisions.
    fn run(&self, decisions: &[(String, Source)]) -> (bool, String) {
        let plan = apply(
            &self.dir.join("store"),
            "root",
            &panpak_core::treefs::Tree::open(&self.dir.join("tree")).unwrap(),
            decisions,
            &[],
            &self.bundled(),
            &[],
        )
        .unwrap();
        let path = std::env::join_paths(plan.ld_path.iter()).unwrap();
        let out = Command::new(self.dir.join("tree/bin/app"))
            .env_clear()
            .env("LD_LIBRARY_PATH", path)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text.trim().to_string())
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_system_library_alone_gives_a_symbol_lookup_error() {
    let Some(lab) = Lab::new() else {
        skip::skip(
            "the_system_library_alone_gives_a_symbol_lookup_error",
            "Zig cannot be run (set PANPAK_ZIG)",
        );
        return;
    };
    let system = vec![(
        "libfoo.so.1".to_string(),
        Source::Host(lab.dir.join("sys/libfoo.so.1")),
    )];
    let (ok, text) = lab.run(&system);
    assert!(!ok, "{text}");
    assert!(
        text.contains("symbol lookup error") || text.contains("undefined symbol"),
        "{text}"
    );
}

#[test]
fn the_included_library_wins_and_the_program_starts() {
    let Some(lab) = Lab::new() else {
        skip::skip(
            "the_included_library_wins_and_the_program_starts",
            "Zig cannot be run (set PANPAK_ZIG)",
        );
        return;
    };
    let needs = ["libfoo.so.1".to_string()];
    let decisions = decide(&needs, &[], &[], &lab.host(), &lab.bundled()).unwrap();
    let (ok, text) = lab.run(&decisions);
    assert!(ok, "the program does not start with {decisions:?}: {text}");
    assert_eq!(text, "2");
    assert_eq!(
        decisions,
        vec![(
            "libfoo.so.1".to_string(),
            Source::Bundled(PathBuf::from("lib/libfoo.so.1"))
        )]
    );
}

/// Build `dir/libstdc++.so.6` that defines `GLIBCXX_<v>` for each version in `versions`
/// (one symbol per version, `sym_<i>`).
fn cxx_lib(lab: &Path, dir: &str, versions: &[&str]) -> bool {
    fs::create_dir_all(lab.join(dir)).unwrap();
    let mut c = String::new();
    let mut script = String::new();
    let mut prev = String::new();
    for (i, v) in versions.iter().enumerate() {
        c.push_str(&format!("int sym_{i}(void) {{ return {i}; }}\n"));
        script.push_str(&format!("GLIBCXX_{v} {{ global: sym_{i}; }}{prev};\n"));
        prev = format!(" GLIBCXX_{v}");
    }
    fs::write(lab.join(format!("{dir}.c")), c).unwrap();
    fs::write(lab.join(format!("{dir}.map")), script).unwrap();
    zig_cc(
        lab,
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libstdc++.so.6",
            &format!("-Wl,--version-script={dir}.map"),
            "-o",
            &format!("{dir}/libstdc++.so.6"),
            &format!("{dir}.c"),
        ],
    )
}

#[test]
fn the_cxx_runtime_copy_is_chosen_by_symbol_versions() {
    use panpak_core::abi::cxx_runtime_prefs;
    let dir = std::env::temp_dir().join(format!("panpak-cxx-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // old: 3.4.20; new: 3.4.20 and 3.4.30; newer: up to 3.4.31.
    let built = cxx_lib(&dir, "old", &["3.4.20"])
        && cxx_lib(&dir, "new", &["3.4.20", "3.4.30"])
        && cxx_lib(&dir, "newer", &["3.4.20", "3.4.30", "3.4.31"]);
    if !built {
        skip::skip(
            "the_cxx_runtime_copy_is_chosen_by_symbol_versions",
            "Zig cannot be run (set PANPAK_ZIG)",
        );
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    // A program that needs `sym_1`, which is in GLIBCXX_3.4.30.
    fs::write(
        dir.join("app.c"),
        "int sym_1(void);\nint main(void) { return sym_1() - 1; }\n",
    )
    .unwrap();
    assert!(zig_cc(&dir, &["-o", "app", "app.c", "new/libstdc++.so.6"]));
    let app = dir.join("app");
    let map = |d: &str| HashMap::from([("libstdc++.so.6".to_string(), PathBuf::from(d))]);
    // The system copy is `host`, the one in the package is `bundled` (a path relative to the tree).
    let choose = |host: &str, bundled: &str| -> Option<bool> {
        let host = HashMap::from([(
            "libstdc++.so.6".to_string(),
            dir.join(host).join("libstdc++.so.6"),
        )]);
        let prefs = cxx_runtime_prefs(
            &mut panpak_core::abi::InfoCache::default(),
            std::slice::from_ref(&app),
            &host,
            &map(&format!("{bundled}/libstdc++.so.6")),
            &dir,
        );
        prefs.get("libstdc++.so.6").copied()
    };
    // Only one copy has GLIBCXX_3.4.30: that one, wherever it is.
    assert_eq!(choose("old", "new"), Some(false), "bundled has the version");
    assert_eq!(
        choose("new", "old"),
        Some(true),
        "the system copy has the version"
    );
    // Both have it: the newer one wins.
    assert_eq!(choose("newer", "new"), Some(true));
    assert_eq!(choose("new", "newer"), Some(false));
    // Neither has it: the one with more versions, and the bundled one on a tie.
    assert_eq!(choose("old", "old"), Some(false));
    // No preference without both copies.
    let none = cxx_runtime_prefs(
        &mut panpak_core::abi::InfoCache::default(),
        &[app],
        &HashMap::new(),
        &map("new/libstdc++.so.6"),
        &dir,
    );
    assert!(none.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn doctor_diagnosis_reports_a_symbol_that_no_chosen_library_defines() {
    use panpak_core::abi::diagnose;
    let Some(lab) = Lab::new() else {
        skip::skip(
            "doctor_diagnosis_reports_a_symbol_that_no_chosen_library_defines",
            "Zig cannot be run (set PANPAK_ZIG)",
        );
        return;
    };
    let tree = lab.dir.join("tree");
    let system = vec![(
        "libfoo.so.1".to_string(),
        Source::Host(lab.dir.join("sys/libfoo.so.1")),
    )];
    // The system libraries the program needs besides libfoo (libc) are found as the loader finds them.
    let host = panpak_core::abi::host_libs();
    if !host.contains_key("libc.so.6") {
        skip::skip(
            "doctor_diagnosis_reports_a_symbol_that_no_chosen_library_defines",
            "no glibc on this machine",
        );
        return;
    }
    let d = diagnose(&tree, "bin/app", &system, None, &host, &[]).unwrap();
    assert!(d.modules >= 3, "{d:?}");
    assert_eq!(
        d.missing,
        vec![("bin/app".to_string(), "foo_new".to_string(), None)]
    );
    let included = vec![(
        "libfoo.so.1".to_string(),
        Source::Bundled(PathBuf::from("lib/libfoo.so.1")),
    )];
    assert!(diagnose(&tree, "bin/app", &included, None, &host, &[])
        .unwrap()
        .missing
        .is_empty());
}

/// A small version of the QOwnNotes case. The system has `libglib` (with `g_old` and `g_new`),
/// `libgobject` (needs `g_new`) and `libpx` (needs `libgobject`); the package has an older `libglib`
/// with `g_old` only, and no `libgobject`. The program calls `px_fn` and `g_old`.
struct Glib {
    dir: PathBuf,
}

impl Glib {
    /// `bundled_glib_defines`: what the included `libglib` defines; `system_glib_defines`: the system's.
    fn new(tag: &str, bundled_glib: &str, system_glib: &str, extra_call: &str) -> Option<Glib> {
        let dir = std::env::temp_dir().join(format!("panpak-glib-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["host", "tree/lib", "tree/bin", "store"] {
            fs::create_dir_all(dir.join(d)).ok()?;
        }
        let w = |f: &str, t: &str| fs::write(dir.join(f), t).ok();
        w("bglib.c", bundled_glib)?;
        w("hglib.c", system_glib)?;
        w(
            "gobj.c",
            "int g_new(void);\nint gobj_fn(void) { return g_new() + 10; }\n",
        )?;
        w(
            "px.c",
            "int gobj_fn(void);\nint px_fn(void) { return gobj_fn() + 100; }\n",
        )?;
        w(
            "main.c",
            &format!(
                "#include <stdio.h>\nint px_fn(void);\nint g_old(void);\n{extra_call}\nint main(void) {{ printf(\"%d\\n\", px_fn() + g_old()); return 0; }}\n"
            ),
        )?;
        let so = ["-shared", "-fPIC", "-Wl,-z,now"];
        let ok = zig_cc(
            &dir,
            &[
                so.as_slice(),
                &[
                    "-Wl,-soname,libglib-2.0.so.0",
                    "-o",
                    "tree/lib/libglib-2.0.so.0",
                    "bglib.c",
                ],
            ]
            .concat(),
        ) && zig_cc(
            &dir,
            &[
                so.as_slice(),
                &[
                    "-Wl,-soname,libglib-2.0.so.0",
                    "-o",
                    "host/libglib-2.0.so.0",
                    "hglib.c",
                ],
            ]
            .concat(),
        ) && zig_cc(
            &dir,
            &[
                so.as_slice(),
                &[
                    "-Wl,-soname,libgobject-2.0.so.0",
                    "-o",
                    "host/libgobject-2.0.so.0",
                    "gobj.c",
                    "host/libglib-2.0.so.0",
                ],
            ]
            .concat(),
        ) && zig_cc(
            &dir,
            &[
                so.as_slice(),
                &[
                    "-Wl,-soname,libpx.so.1",
                    "-o",
                    "host/libpx.so.1",
                    "px.c",
                    "host/libgobject-2.0.so.0",
                ],
            ]
            .concat(),
        ) && zig_cc(
            &dir,
            &[
                "-o",
                "tree/bin/app",
                "main.c",
                "host/libpx.so.1",
                "tree/lib/libglib-2.0.so.0",
                "-Wl,-z,now",
            ],
        );
        ok.then_some(Glib { dir })
    }

    fn host(&self) -> HashMap<String, PathBuf> {
        ["libglib-2.0.so.0", "libgobject-2.0.so.0", "libpx.so.1"]
            .iter()
            .map(|n| (n.to_string(), self.dir.join("host").join(n)))
            .chain([
                (
                    "libc.so.6".to_string(),
                    PathBuf::from("/lib/x86_64-linux-gnu/libc.so.6"),
                ),
                (
                    "ld-linux-x86-64.so.2".to_string(),
                    PathBuf::from("/lib64/ld-linux-x86-64.so.2"),
                ),
            ])
            .collect()
    }

    fn bundled(&self) -> HashMap<String, PathBuf> {
        HashMap::from([(
            "libglib-2.0.so.0".to_string(),
            PathBuf::from("lib/libglib-2.0.so.0"),
        )])
    }

    fn needs() -> Vec<String> {
        vec!["libglib-2.0.so.0".to_string(), "libpx.so.1".to_string()]
    }

    fn resolve(&self) -> panpak_core::abi::Resolution {
        panpak_core::abi::resolve_consistent(
            &mut panpak_core::abi::InfoCache::default(),
            std::path::Path::new("/"),
            &self.dir.join("tree"),
            "bin/app",
            &Self::needs(),
            &[],
            &[],
            &self.host(),
            &self.bundled(),
        )
        .unwrap()
    }

    fn run(&self, decisions: &[(String, Source)]) -> (bool, String) {
        let plan = apply(
            &self.dir.join("store"),
            "root",
            &panpak_core::treefs::Tree::open(&self.dir.join("tree")).unwrap(),
            decisions,
            &[],
            &self.bundled(),
            &[],
        )
        .unwrap();
        let mut dirs = plan.ld_path.clone();
        dirs.push(self.dir.join("host")); // the system folder: where the loader finds libgobject and libpx
        let out = Command::new(self.dir.join("tree/bin/app"))
            .env_clear()
            .env(
                "LD_LIBRARY_PATH",
                std::env::join_paths(dirs.iter()).unwrap(),
            )
            .output()
            .unwrap();
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
            .trim()
            .to_string(),
        )
    }
}

impl Drop for Glib {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

const NEW_GLIB: &str = "int g_old(void) { return 1; }\nint g_new(void) { return 2; }\n";
const OLD_GLIB: &str = "int g_old(void) { return 1; }\n";

fn skip(reason: &str) {
    skip::here(reason);
}

#[test]
fn a_system_library_that_needs_newer_symbols_moves_the_included_one_to_the_system() {
    let Some(g) = Glib::new("fix", OLD_GLIB, NEW_GLIB, "") else {
        skip("Zig cannot be run (set PANPAK_ZIG)");
        return;
    };
    if !Path::new("/lib/x86_64-linux-gnu/libc.so.6").exists()
        || !Path::new("/lib64/ld-linux-x86-64.so.2").exists()
    {
        skip("no glibc at the usual place");
        return;
    }
    // The rules alone take the included libglib; libgobject, which nothing in `needs` names, is the system's.
    let rules = decide(&Glib::needs(), &[], &[], &g.host(), &g.bundled()).unwrap();
    assert!(rules.contains(&(
        "libglib-2.0.so.0".to_string(),
        Source::Bundled(PathBuf::from("lib/libglib-2.0.so.0"))
    )));
    let (ok, text) = g.run(&rules);
    assert!(
        !ok && text.contains("g_new"),
        "expected a failure on g_new before the symbol check: {text}"
    );
    let r = g.resolve();
    assert_eq!(r.changed, vec!["libglib-2.0.so.0".to_string()]);
    assert!(r.diagnosis.missing.is_empty(), "{:?}", r.diagnosis);
    assert_eq!(r.steps, 1);
    assert!(r.decisions.contains(&(
        "libglib-2.0.so.0".to_string(),
        Source::Host(g.dir.join("host/libglib-2.0.so.0"))
    )));
    let (ok, text) = g.run(&r.decisions);
    assert!(
        ok,
        "the program does not start after the symbol check: {text}"
    );
    assert_eq!(text, "113");
}

#[test]
fn a_symbol_that_nothing_defines_stays_reported_and_nothing_changes() {
    let Some(g) = Glib::new("none", OLD_GLIB, OLD_GLIB, "int nowhere_fn(void);") else {
        skip::skip(
            "a_symbol_that_nothing_defines_stays_reported_and_nothing_changes",
            "Zig cannot be run (set PANPAK_ZIG)",
        );
        return;
    };
    // Neither copy of libglib has `g_new`: libgobject (system) asks for a symbol no copy defines.
    let r = g.resolve();
    assert!(r.changed.is_empty(), "{:?}", r.changed);
    assert!(r.steps <= panpak_core::abi::MAX_CONSISTENCY_STEPS);
    assert!(
        r.diagnosis.missing.iter().any(|(_, s, _)| s == "g_new"),
        "{:?}",
        r.diagnosis
    );
    // The decisions are those of the rules: the included libglib.
    assert!(r.decisions.contains(&(
        "libglib-2.0.so.0".to_string(),
        Source::Bundled(PathBuf::from("lib/libglib-2.0.so.0"))
    )));
}

#[test]
fn a_step_that_does_not_help_is_undone_and_the_loop_ends() {
    // The system libglib has `g_new` but not `g_old`: moving to it fixes one symbol and breaks another.
    let Some(g) = Glib::new("loop", OLD_GLIB, "int g_new(void) { return 2; }\n", "") else {
        skip::skip(
            "a_step_that_does_not_help_is_undone_and_the_loop_ends",
            "Zig cannot be run (set PANPAK_ZIG)",
        );
        return;
    };
    let r = g.resolve();
    assert!(
        r.changed.is_empty(),
        "a step that does not lower the count must be undone: {:?}",
        r.changed
    );
    assert!(
        r.steps >= 1 && r.steps <= panpak_core::abi::MAX_CONSISTENCY_STEPS,
        "steps {}",
        r.steps
    );
    assert!(r.decisions.contains(&(
        "libglib-2.0.so.0".to_string(),
        Source::Bundled(PathBuf::from("lib/libglib-2.0.so.0"))
    )));
    assert!(!r.diagnosis.missing.is_empty());
}

/// A program that uses thread-local storage. The loader defines `__tls_get_addr` and, for glibc itself,
/// the `GLIBC_PRIVATE` symbols; none of the libraries does. An inventory of the system that lacks the
/// loader (the fallback when `ldconfig` cannot be run) used to turn them into a false "missing".
#[test]
fn symbols_defined_by_the_loader_are_not_reported_missing() {
    use panpak_core::abi::{diagnose, resolve_consistent, InfoCache};
    let dir = std::env::temp_dir().join(format!("panpak-tls-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for d in ["tree/bin", "tree/lib"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(
        dir.join("tls.c"),
        "__thread int counter;\nint next(void) { return ++counter; }\n",
    )
    .unwrap();
    fs::write(dir.join("main.c"), "#include <stdio.h>\nint next(void);\nint main(void) { printf(\"%d\\n\", next()); return 0; }\n").unwrap();
    let built = zig_cc(
        &dir,
        &[
            "-shared",
            "-fPIC",
            "-ftls-model=global-dynamic",
            "-Wl,-soname,libtls.so.1",
            "-o",
            "tree/lib/libtls.so.1",
            "tls.c",
        ],
    ) && zig_cc(
        &dir,
        &[
            "-o",
            "tree/bin/app",
            "main.c",
            "tree/lib/libtls.so.1",
            "-Wl,-z,now",
        ],
    );
    let full = panpak_core::abi::host_libs();
    if !built || !full.contains_key("libc.so.6") || !full.contains_key("ld-linux-x86-64.so.2") {
        skip::skip(
            "symbols_defined_by_the_loader_are_not_reported_missing",
            "Zig cannot be run (set PANPAK_ZIG) or there is no glibc here",
        );
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let tree = dir.join("tree");
    let decisions = vec![(
        "libtls.so.1".to_string(),
        Source::Bundled(PathBuf::from("lib/libtls.so.1")),
    )];
    // The program does use __tls_get_addr, and nothing but the loader defines it.
    let mut inventory = full.clone();
    inventory.remove("ld-linux-x86-64.so.2");
    let without_loader = diagnose(&tree, "bin/app", &decisions, None, &inventory, &[]).unwrap();
    assert!(
        without_loader
            .missing
            .iter()
            .any(|(_, s, _)| s.starts_with("__tls_get_addr@")),
        "the control does not see the symbol: {without_loader:?}"
    );
    // With the loader of the system the check is clean.
    let loader = full["ld-linux-x86-64.so.2"].clone();
    assert!(
        diagnose(&tree, "bin/app", &decisions, Some(&loader), &full, &[])
            .unwrap()
            .missing
            .is_empty()
    );
    // And the resolution finds the loader on its own, also when the inventory does not list it.
    let bundled = HashMap::from([("libtls.so.1".to_string(), PathBuf::from("lib/libtls.so.1"))]);
    let r = resolve_consistent(
        &mut InfoCache::default(),
        std::path::Path::new("/"),
        &tree,
        "bin/app",
        &["libtls.so.1".to_string()],
        &[],
        &[],
        &inventory,
        &bundled,
    )
    .unwrap();
    assert!(r.diagnosis.missing.is_empty(), "{:?}", r.diagnosis);
    let _ = fs::remove_dir_all(&dir);
}

/// PANPAK-FORMAT.md §7, rule 4: a file that cannot load (a library it needs is found nowhere, or is itself such a file) is left out of the
/// symbol check. Next to the entry: `plugin.so` needs `libmissing.so.1` (not on the system) and calls `missing_fn`; `libmid.so.1` needs
/// `libmissing.so.1` too; `chain.so` needs `libmid.so.1` and calls `chain_undef`; `user.so` calls `only_in_plugin`, which only `plugin.so`
/// defines. Then `libmissing.so.1` arrives on the system, and last the entry loses its library: it is never left out.
#[test]
fn the_symbol_check_leaves_out_the_files_that_cannot_load() {
    use panpak_core::abi::diagnose;
    let dir = std::env::temp_dir().join(format!("panpak-unloadable-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for d in ["side", "tree/bin", "tree/lib"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    for (name, text) in [
        ("empty.c", "int side_fn(void) { return 0; }\n"),
        ("foo.c", "int foo_new(void) { return 2; }\n"),
        (
            "main.c",
            "int foo_new(void);\nint main(void) { return foo_new(); }\n",
        ),
        (
            "plugin.c",
            "int missing_fn(void);\nint only_in_plugin(void) { return missing_fn(); }\n",
        ),
        ("mid.c", "int mid(void) { return 1; }\n"),
        (
            "chain.c",
            "int chain_undef(void);\nint chain(void) { return chain_undef(); }\n",
        ),
        (
            "user.c",
            "int only_in_plugin(void);\nint user(void) { return only_in_plugin(); }\n",
        ),
    ] {
        fs::write(dir.join(name), text).unwrap();
    }
    let built = [
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libmissing.so.1",
            "-o",
            "side/libmissing.so.1",
            "empty.c",
        ][..],
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libfoo.so.1",
            "-o",
            "tree/lib/libfoo.so.1",
            "foo.c",
        ],
        &["-o", "tree/bin/app", "main.c", "tree/lib/libfoo.so.1"],
        &[
            "-shared",
            "-fPIC",
            "-Wl,--no-as-needed",
            "-o",
            "tree/bin/plugin.so",
            "plugin.c",
            "side/libmissing.so.1",
        ],
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libmid.so.1",
            "-Wl,--no-as-needed",
            "-o",
            "tree/bin/libmid.so.1",
            "mid.c",
            "side/libmissing.so.1",
        ],
        &[
            "-shared",
            "-fPIC",
            "-Wl,--no-as-needed",
            "-o",
            "tree/bin/chain.so",
            "chain.c",
            "tree/bin/libmid.so.1",
        ],
        &["-shared", "-fPIC", "-o", "tree/bin/user.so", "user.c"],
    ]
    .iter()
    .all(|args| zig_cc(&dir, args));
    if !built {
        let _ = fs::remove_dir_all(&dir);
        return skip("Zig cannot be run (set PANPAK_ZIG)");
    }
    let mut host = panpak_core::abi::host_libs();
    if !host.contains_key("libc.so.6") || host.contains_key("libmissing.so.1") {
        let _ = fs::remove_dir_all(&dir);
        return skip("no glibc on this machine, or a libmissing.so.1 of the system");
    }
    let tree = dir.join("tree");
    let foo = vec![(
        "libfoo.so.1".to_string(),
        Source::Bundled(PathBuf::from("lib/libfoo.so.1")),
    )];
    let ours = |d: &panpak_core::abi::Diagnosis| -> Vec<(String, String)> {
        d.missing
            .iter()
            .filter(|(m, _, _)| m.starts_with("bin/"))
            .map(|(m, s, _)| (m.clone(), s.clone()))
            .collect()
    };
    let pair = |m: &str, s: &str| (m.to_string(), s.to_string());
    // Without libmissing: plugin.so, libmid.so.1 and chain.so are left out; only_in_plugin, defined by a file that cannot load, is missing for user.so.
    let d = diagnose(&tree, "bin/app", &foo, None, &host, &[]).unwrap();
    assert_eq!(
        ours(&d),
        vec![pair("bin/user.so", "only_in_plugin")],
        "{d:?}"
    );
    assert_eq!(
        d.unloadable,
        vec![
            ("bin/chain.so".to_string(), "libmid.so.1".to_string(), true),
            (
                "bin/libmid.so.1".to_string(),
                "libmissing.so.1".to_string(),
                false
            ),
            (
                "bin/plugin.so".to_string(),
                "libmissing.so.1".to_string(),
                false
            ),
        ]
    );
    // With libmissing on the system every file loads: their own missing symbols count, and only_in_plugin is defined.
    host.insert(
        "libmissing.so.1".to_string(),
        dir.join("side/libmissing.so.1"),
    );
    let d = diagnose(&tree, "bin/app", &foo, None, &host, &[]).unwrap();
    assert!(d.unloadable.is_empty(), "{d:?}");
    assert_eq!(
        ours(&d),
        vec![
            pair("bin/chain.so", "chain_undef"),
            pair("bin/plugin.so", "missing_fn")
        ],
        "{d:?}"
    );
    // The entry without its library: never left out, so foo_new is missing.
    let d = diagnose(&tree, "bin/app", &[], None, &host, &[]).unwrap();
    assert!(
        !d.unloadable.iter().any(|(m, _, _)| m == "bin/app"),
        "{d:?}"
    );
    assert!(ours(&d).contains(&pair("bin/app", "foo_new")), "{d:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// The places a library is looked for (PANPAK-FORMAT.md §7, rule 4), and the names and folders that are never looked at. Next to the entry, each file
/// calls a function that nothing defines, so a file that is not left out shows in `missing`: `abs.so` and `up.so` need a library named with a path
/// (`/nonexistent/libabs.so.1`, `../libup.so.1`): counted as found, nothing is asked about such a path. `far.so` names a folder outside its tree in
/// its RUNPATH: found too. `near.so` finds `libdep.so.1` through `$ORIGIN/../deps`. `libc_user.so` needs `libc.so.6`, found in a standard folder
/// with an empty inventory. `ldso.so` needs `ld.so`, the loader's name. `escape.so` names `$ORIGIN/../../outside`, which leaves the tree: found,
/// not looked at. Left out: `lost.so`, which needs a library that is nowhere, and `gone.so`, whose `$ORIGIN/../deps` is looked at and does not have
/// its library. Then: the standard folders are those of the root given (a copy of a system with `liblost.so.1`), and past the bound of the steps
/// nothing is left out.
#[test]
fn the_symbol_check_follows_runpath_and_never_looks_at_a_path_that_the_package_names() {
    use panpak_core::abi::{diagnose, diagnose_cached, InfoCache};
    let dir = std::env::temp_dir().join(format!("panpak-unloadable-places-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for d in ["side", "tree/bin", "tree/deps"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(dir.join("lib.c"), "int lib_fn(void) { return 0; }\n").unwrap();
    fs::write(dir.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    fs::write(
        dir.join("call.c"),
        "int nothing_defines(void);\nint call(void) { return nothing_defines(); }\n",
    )
    .unwrap();
    let so = |soname: &str, out: &str| -> Vec<String> {
        [
            "-shared",
            "-fPIC",
            &format!("-Wl,-soname,{soname}"),
            "-o",
            out,
            "lib.c",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    };
    let user = |out: &str, extra: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = [
            "-shared",
            "-fPIC",
            "-o",
            out,
            "call.c",
            "-Wl,--no-as-needed",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.extend(extra.iter().map(|s| s.to_string()));
        v
    };
    let steps: Vec<Vec<String>> = vec![
        so("/nonexistent/libabs.so.1", "side/libabs.so.1"),
        so("../libup.so.1", "side/libup.so.1"),
        so("libfar.so.1", "side/libfar.so.1"),
        so("libdep.so.1", "tree/deps/libdep.so.1"),
        so("ld.so", "side/ld.so"),
        so("liblost.so.1", "side/liblost.so.1"),
        so("libgone.so.1", "side/libgone.so.1"),
        so("libescape.so.1", "side/libescape.so.1"),
        vec!["-o".into(), "tree/bin/app".into(), "main.c".into()],
        user("tree/bin/abs.so", &["side/libabs.so.1"]),
        user("tree/bin/up.so", &["side/libup.so.1"]),
        user(
            "tree/bin/far.so",
            &["side/libfar.so.1", "-Wl,-rpath,/nonexistent/far"],
        ),
        user(
            "tree/bin/near.so",
            &["tree/deps/libdep.so.1", "-Wl,-rpath,$ORIGIN/../deps"],
        ),
        user("tree/bin/libc_user.so", &["-lc"]),
        user("tree/bin/ldso.so", &["side/ld.so"]),
        user("tree/bin/lost.so", &["side/liblost.so.1"]),
        user(
            "tree/bin/gone.so",
            &["side/libgone.so.1", "-Wl,-rpath,$ORIGIN/../deps"],
        ),
        user(
            "tree/bin/escape.so",
            &["side/libescape.so.1", "-Wl,-rpath,$ORIGIN/../../outside"],
        ),
    ];
    let built = steps.iter().all(|args| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        zig_cc(&dir, &args)
    });
    if !built {
        let _ = fs::remove_dir_all(&dir);
        return skip("Zig cannot be run (set PANPAK_ZIG)");
    }
    let tree = dir.join("tree");
    // An empty inventory: libc is found only in a standard folder.
    let d = diagnose(&tree, "bin/app", &[], None, &HashMap::new(), &[]).unwrap();
    assert_eq!(
        d.unloadable,
        vec![
            ("bin/gone.so".to_string(), "libgone.so.1".to_string(), false),
            ("bin/lost.so".to_string(), "liblost.so.1".to_string(), false)
        ],
        "{d:?}"
    );
    let counted: Vec<&str> = d
        .missing
        .iter()
        .filter(|(_, s, _)| s == "nothing_defines")
        .map(|(m, _, _)| m.as_str())
        .collect();
    assert_eq!(
        counted,
        vec![
            "bin/abs.so",
            "bin/escape.so",
            "bin/far.so",
            "bin/ldso.so",
            "bin/libc_user.so",
            "bin/near.so",
            "bin/up.so"
        ],
        "{d:?}"
    );
    // A copy of a system that has liblost.so.1 in a standard folder; libc comes from the inventory.
    let Some(libc) = panpak_core::abi::host_libs().get("libc.so.6").cloned() else {
        let _ = fs::remove_dir_all(&dir);
        return skip("no glibc on this machine");
    };
    let copy = dir.join("copy");
    fs::create_dir_all(copy.join("usr/lib")).unwrap();
    fs::copy(
        dir.join("side/liblost.so.1"),
        copy.join("usr/lib/liblost.so.1"),
    )
    .unwrap();
    let host: HashMap<String, PathBuf> = [("libc.so.6".to_string(), libc)].into();
    let d = diagnose_cached(
        &mut InfoCache::default(),
        &copy,
        &tree,
        "bin/app",
        &[],
        None,
        &host,
        &[],
    );
    assert_eq!(
        d.unloadable,
        vec![("bin/gone.so".to_string(), "libgone.so.1".to_string(), false)],
        "{d:?}"
    );
    // Past the bound of the steps, every file is counted.
    let mut cache = InfoCache::default();
    cache.max_steps = Some(3);
    let d = diagnose_cached(
        &mut cache,
        Path::new("/"),
        &tree,
        "bin/app",
        &[],
        None,
        &HashMap::new(),
        &[],
    );
    assert!(d.unloadable.is_empty(), "{d:?}");
    assert!(
        ["bin/gone.so", "bin/lost.so"].iter().all(|f| d
            .missing
            .iter()
            .any(|(m, s, _)| m == f && s == "nothing_defines")),
        "{d:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `leave_out` is linear: a chain of 200 000 files ordered against the order of the passes, a cycle, a file that needs itself.
#[test]
fn leaving_out_is_linear_and_ends_on_cycles() {
    use panpak_core::abi::{leave_out, Target};
    let n = 200_000;
    // File i needs file i + 1; the last one needs a library that is nowhere: every file is left out, each because of the next one.
    let mut chain: Vec<Vec<Target>> = (0..n - 1)
        .map(|i| vec![Target::Elsewhere, Target::File(i + 1)])
        .collect();
    chain.push(vec![Target::Missing]);
    let started = std::time::Instant::now();
    let out = leave_out(&chain);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(out[n - 1], Some(0));
    assert!(out[..n - 1].iter().all(|w| *w == Some(1)));
    // A cycle with no missing library loads; the same cycle with one left out.
    let cycle = vec![
        vec![Target::File(1)],
        vec![Target::File(2)],
        vec![Target::File(0)],
        vec![Target::File(3)],
    ];
    assert_eq!(leave_out(&cycle), vec![None, None, None, None]);
    let cycle = vec![
        vec![Target::File(1)],
        vec![Target::File(2)],
        vec![Target::File(0), Target::Missing],
    ];
    assert_eq!(leave_out(&cycle), vec![Some(0), Some(0), Some(1)]);
    // A file that needs itself before its real reason is not its own reason.
    let own = vec![
        vec![Target::File(0), Target::File(1)],
        vec![Target::Missing],
    ];
    assert_eq!(leave_out(&own), vec![Some(1), Some(0)]);
}

/// A hostile tree: 2000 copies of a file that needs one library that is nowhere, in a folder with 2000 folders below it. Looked for again for each
/// copy, the places would be 2000 x 2010, past the bound of the steps, and nothing would be left out; the answer is kept for the folder, so every
/// copy is left out, quickly. Each copy has the `RUNPATH` `$ORIGIN/lib`. The steps: the search next to the files, 1 place, 4001 entries of the
/// folder and 2000 places; then 2000 pairs, 1 folder of the `RUNPATH` and 2010 places (next to the file, `bin/lib`, 2000 folders below, 8
/// standard folders); 10013 in all. The bytes kept: the 2000 folders listed, the places asked for the first time, and the key of the answer. Both bounds
/// are exact: at the total every copy is left out, one less and none is, so the removal of any one charge fails the test.
#[test]
fn the_symbol_check_looks_for_a_name_once_per_folder() {
    use panpak_core::abi::diagnose;
    let dir = std::env::temp_dir().join(format!("panpak-unloadable-many-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("tree/bin")).unwrap();
    fs::create_dir_all(dir.join("side")).unwrap();
    fs::write(dir.join("lib.c"), "int lib_fn(void) { return 0; }\n").unwrap();
    fs::write(dir.join("main.c"), "int main(void) { return 0; }\n").unwrap();
    let built = zig_cc(
        &dir,
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libnowhere.so.1",
            "-o",
            "side/libnowhere.so.1",
            "lib.c",
        ],
    ) && zig_cc(
        &dir,
        &[
            "-shared",
            "-fPIC",
            "-nostdlib",
            "-o",
            "tree/bin/app",
            "main.c",
        ],
    ) && zig_cc(
        &dir,
        &[
            "-shared",
            "-fPIC",
            "-nostdlib",
            "-o",
            "side/plugin.so",
            "lib.c",
            "-Wl,--no-as-needed",
            "side/libnowhere.so.1",
            "-Wl,-rpath,$ORIGIN/lib",
        ],
    );
    if !built {
        let _ = fs::remove_dir_all(&dir);
        return skip("Zig cannot be run (set PANPAK_ZIG)");
    }
    let n = 2000;
    for i in 0..n {
        fs::create_dir(dir.join(format!("tree/bin/d{i:04}"))).unwrap();
        fs::hard_link(
            dir.join("side/plugin.so"),
            dir.join(format!("tree/bin/p{i:04}.so")),
        )
        .unwrap();
    }
    let started = std::time::Instant::now();
    let d = diagnose(
        &dir.join("tree"),
        "bin/app",
        &[],
        None,
        &HashMap::new(),
        &[],
    )
    .unwrap();
    let took = started.elapsed();
    assert_eq!(
        d.unloadable.len(),
        n,
        "{:?}",
        &d.unloadable[..d.unloadable.len().min(3)]
    );
    assert!(d
        .unloadable
        .iter()
        .all(|(_, lib, cannot)| lib == "libnowhere.so.1" && !cannot));
    assert!(took < std::time::Duration::from_secs(30), "{took:?}");
    let tree = dir.join("tree");
    assert!(panpak_core::read_elf_info(&tree.join("bin/app"))
        .unwrap()
        .needs
        .is_empty());
    assert_eq!(
        panpak_core::read_elf_info(&tree.join("bin/p0000.so"))
            .unwrap()
            .needs,
        vec!["libnowhere.so.1".to_string()]
    );
    let name = "libnowhere.so.1";
    let bin = tree.join("bin");
    let len = |p: &Path| p.as_os_str().len();
    let folders: Vec<PathBuf> = (0..n).map(|i| bin.join(format!("d{i:04}"))).collect();
    let bytes = folders
        .iter()
        .map(|d| len(d) + len(&d.join(name)))
        .sum::<usize>()
        + len(&bin.join(name))
        + len(&bin.join("lib").join(name))
        + panpak_core::abi::STANDARD_LIB_DIRS
            .iter()
            .map(|d| len(&Path::new(d).join(name)))
            .sum::<usize>()
        + len(&bin)
        + name.len();
    for (steps, max_bytes, expect) in [
        (Some(10013), None, n),
        (Some(10012), None, 0),
        (None, Some(bytes), n),
        (None, Some(bytes - 1), 0),
    ] {
        let mut cache = panpak_core::abi::InfoCache::default();
        cache.max_steps = steps;
        cache.max_bytes = max_bytes;
        let d = panpak_core::abi::diagnose_cached(
            &mut cache,
            Path::new("/"),
            &tree,
            "bin/app",
            &[],
            None,
            &HashMap::new(),
            &[],
        );
        assert_eq!(
            d.unloadable.len(),
            expect,
            "bounds {steps:?} {max_bytes:?} (bytes {bytes})"
        );
    }
    // The bytes are counted for the whole cache (one resolution): a second check on the same cache adds the key of the answer again and passes
    // the bound.
    let mut cache = panpak_core::abi::InfoCache::default();
    cache.max_bytes = Some(bytes);
    for expect in [n, 0] {
        let d = panpak_core::abi::diagnose_cached(
            &mut cache,
            Path::new("/"),
            &tree,
            "bin/app",
            &[],
            None,
            &HashMap::new(),
            &[],
        );
        assert_eq!(d.unloadable.len(), expect, "a second check on one cache");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A file of the copy of a system (floor-check) whose `RUNPATH` is `$ORIGIN` with more `..` than the copy has folders: the folder is looked at
/// inside the copy, never on this machine. `libsys.so.1` of the copy needs `libout.so.1`, which is only in a folder next to the copy that its
/// `RUNPATH` names when it is read as a path of this machine: it is not found, so `libsys.so.1` is left out.
#[test]
fn a_runpath_of_a_copied_system_stays_inside_the_copy() {
    use panpak_core::abi::{diagnose_cached, InfoCache};
    let Some(lab) = Lab::new() else {
        return skip("Zig cannot be run (set PANPAK_ZIG)");
    };
    let dir = lab.dir.clone();
    for d in ["outside", "copy/usr/lib", "tree/bin"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    // Each file calls a function of the library it links, so the name stays in its DT_NEEDED without `--no-as-needed`. Links with that
    // option failed now and then when the tests of this file ran Zig at once (tests/UNSTABLE.md; the cause is not proven).
    fs::write(dir.join("out.c"), "int out_fn(void) { return 0; }\n").unwrap();
    fs::write(
        dir.join("sys.c"),
        "int out_fn(void);\nint sys_fn(void) { return out_fn(); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.c"),
        "int sys_fn(void);\nint main(void) { return sys_fn(); }\n",
    )
    .unwrap();
    let steps: [&[&str]; 3] = [
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libout.so.1",
            "-o",
            "outside/libout.so.1",
            "out.c",
        ],
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libsys.so.1",
            "-o",
            "copy/usr/lib/libsys.so.1",
            "sys.c",
            "outside/libout.so.1",
            "-Wl,-rpath,$ORIGIN/../../../outside",
        ],
        &["-o", "tree/bin/app", "main.c", "copy/usr/lib/libsys.so.1"],
    ];
    for args in steps {
        assert!(zig_cc(&dir, args), "zig cc {args:?}");
    }
    // As a path of this machine, the RUNPATH of libsys.so.1 is the folder that has libout.so.1.
    assert!(dir
        .join("copy/usr/lib/../../../outside/libout.so.1")
        .is_file());
    let Some(libc) = panpak_core::abi::host_libs().get("libc.so.6").cloned() else {
        return skip("no glibc on this machine");
    };
    let copy = dir.join("copy");
    let tree = dir.join("tree");
    let host: HashMap<String, PathBuf> = [
        ("libc.so.6".to_string(), libc),
        ("libsys.so.1".to_string(), copy.join("usr/lib/libsys.so.1")),
    ]
    .into();
    let mut cache = InfoCache::default();
    cache.use_tree(&tree).unwrap();
    cache.use_system(&copy).unwrap();
    let d = diagnose_cached(&mut cache, &copy, &tree, "bin/app", &[], None, &host, &[]);
    assert!(
        d.unloadable
            .iter()
            .any(|(f, lib, cannot)| f.ends_with("usr/lib/libsys.so.1")
                && lib == "libout.so.1"
                && !cannot),
        "{d:?}"
    );
}

/// The folder of a file is read only up to the steps that are left when a library is looked for in it: with a bound of 50 steps and 300 names
/// next to the entry, no listing made by the check reads more than 51 names (one past the bound says that the folder is too large). The entry
/// needs `libmissing.so.1`, which is neither chosen nor in the inventory, so it is looked for next to the entry.
#[test]
fn a_folder_is_read_only_up_to_the_steps_left() {
    use panpak_core::abi::{diagnose_cached, InfoCache};
    let dir = std::env::temp_dir().join(format!("panpak-listing-bound-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for d in ["side", "tree/bin"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(dir.join("lib.c"), "int lib_fn(void) { return 0; }\n").unwrap();
    fs::write(
        dir.join("main.c"),
        "int lib_fn(void);\nint main(void) { return lib_fn(); }\n",
    )
    .unwrap();
    let steps: [&[&str]; 2] = [
        &[
            "-shared",
            "-fPIC",
            "-Wl,-soname,libmissing.so.1",
            "-o",
            "side/libmissing.so.1",
            "lib.c",
        ],
        &["-o", "tree/bin/app", "main.c", "side/libmissing.so.1"],
    ];
    for args in steps {
        assert!(zig_cc(&dir, args), "zig cc {args:?}");
    }
    for i in 0..300 {
        fs::write(dir.join(format!("tree/bin/n{i}")), "").unwrap();
    }
    let tree = dir.join("tree");
    let mut cache = InfoCache::default();
    cache.use_tree(&tree).unwrap();
    cache.max_steps = Some(50);
    let _ = diagnose_cached(
        &mut cache,
        Path::new("/"),
        &tree,
        "bin/app",
        &[],
        None,
        &HashMap::new(),
        &[],
    );
    let most = cache.most_names_listed.get();
    let _ = fs::remove_dir_all(&dir);
    assert!(most > 0 && most <= 51, "{most} names read in one listing");
}
