// SPDX-License-Identifier: MIT OR Apache-2.0
//! The GLib family of a package (PANPAK-FORMAT.md §7, rule 3, and §7.7), through `resolve_tree` as a start does it: which members count.
//!
//! Small libraries are built with Zig in a temporary folder: a GLib of the system (`libglib-2.0.so.0`, `libgobject-2.0.so.0`,
//! `libgthread-2.0.so.0`) and one of the tree without `libgthread-2.0.so.0`, whose `libglib-2.0.so.0` exports one symbol more (so the package's
//! side wins, §7.7). The program needs GLib and GObject; `libgthread-2.0.so.0` is asked by a secondary program, by a module, or by a library of
//! the system that the program needs. Nothing is installed and nothing outside the temporary folder is touched.
//! Zig is found by the search of `scripts/zig-env.sh` (also the venv of the main
//! working tree from a git worktree); without it the test stops at once, saying where it looked and how to make it.
#[path = "../../testsupport/skip.rs"]
mod skip;
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use panpak_core::abi::{resolve_tree, InfoCache, Source};
use panpak_core::modules::ElfFile;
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
        .is_ok_and(|o| o.status.success())
}

/// A shared library or program `out`, from `code`, linked to `libs`; `soname` makes it a shared library.
fn build(dir: &Path, out: &str, soname: Option<&str>, code: &str, libs: &[&str]) -> bool {
    let stem = out.replace('/', "_");
    fs::write(dir.join(format!("{stem}.c")), code).unwrap();
    let mut args: Vec<String> = Vec::new();
    if let Some(s) = soname {
        args.extend(["-shared".into(), "-fPIC".into(), format!("-Wl,-soname,{s}")]);
    }
    args.extend(["-o".into(), out.to_string(), format!("{stem}.c")]);
    args.extend(libs.iter().map(|l| l.to_string()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    zig_cc(dir, &args)
}

const GLIB: &str = "libglib-2.0.so.0";
const GOBJECT: &str = "libgobject-2.0.so.0";
const GTHREAD: &str = "libgthread-2.0.so.0";

/// Who asks `libgthread-2.0.so.0`.
#[derive(Clone, Copy, PartialEq)]
enum Asker {
    /// A program of the tree that the entry does not run.
    Secondary,
    /// A library of the tree that no program needs.
    Module,
    /// `libpx.so.1`, a library of the system that the program needs.
    SystemLib,
    /// A library of the tree that no program needs, and that asks GLib and GObject too: the program needs no member.
    OnlyModules,
    /// `libpy.so.1` of the system, that the program needs, asks `libpkg.so.1` of the tree, which asks GThread.
    SystemThenTree,
}

struct Lab {
    dir: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Lab {
    fn new() -> Option<Lab> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("panpak-glib-family-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["sys", "tree/lib", "tree/bin", "tree/.panpak"] {
            fs::create_dir_all(dir.join(d)).ok()?;
        }
        let gobject = "int g_one(void);\nint g_obj(void) { return g_one(); }\n";
        let ok = build(&dir, &format!("sys/{GLIB}"), Some(GLIB), "int g_one(void) { return 1; }\n", &[])
            && build(&dir, &format!("tree/lib/{GLIB}"), Some(GLIB), "int g_one(void) { return 1; }\nint g_two(void) { return 2; }\n", &[])
            && build(&dir, &format!("sys/{GOBJECT}"), Some(GOBJECT), gobject, &[&format!("sys/{GLIB}")])
            && build(&dir, &format!("tree/lib/{GOBJECT}"), Some(GOBJECT), gobject, &[&format!("tree/lib/{GLIB}")])
            && build(&dir, &format!("sys/{GTHREAD}"), Some(GTHREAD), "int g_one(void);\nint g_thr(void) { return g_one(); }\n", &[&format!("sys/{GLIB}")])
            && build(&dir, "sys/libpx.so.1", Some("libpx.so.1"), "int g_thr(void);\nint px(void) { return g_thr(); }\n", &[&format!("sys/{GTHREAD}")])
            && build(&dir, "tree/lib/libmod.so", Some("libmod.so"), "int g_thr(void);\nint m(void) { return g_thr(); }\n", &[&format!("sys/{GTHREAD}")])
            && build(
                &dir,
                "tree/lib/libmod2.so",
                Some("libmod2.so"),
                "int g_one(void);\nint g_obj(void);\nint g_thr(void);\nint m2(void) { return g_one() + g_obj() + g_thr(); }\n",
                &[&format!("tree/lib/{GLIB}"), &format!("tree/lib/{GOBJECT}"), &format!("sys/{GTHREAD}")],
            )
            && build(
                &dir,
                "tree/lib/libpkg.so.1",
                Some("libpkg.so.1"),
                "int g_thr(void);\nint pkg(void) { return g_thr(); }\n",
                &[&format!("sys/{GTHREAD}")],
            )
            && build(
                &dir,
                "sys/libpy.so.1",
                Some("libpy.so.1"),
                "int pkg(void);\nint py(void) { return pkg(); }\n",
                &["tree/lib/libpkg.so.1"],
            )
            && build(&dir, "tree/bin/tool", None, "int g_thr(void);\nint main(void) { return g_thr() == 0; }\n", &[&format!("sys/{GTHREAD}")])
            && build(
                &dir,
                "tree/bin/app",
                None,
                "int g_one(void);\nint g_obj(void);\nint main(void) { return g_one() + g_obj() == 0; }\n",
                &[&format!("tree/lib/{GLIB}"), &format!("tree/lib/{GOBJECT}")],
            );
        ok.then_some(Lab { dir })
    }

    fn tree(&self) -> PathBuf {
        self.dir.join("tree")
    }

    /// The libraries of the system: the test's GLib and `libpx.so.1`, and the C library of this computer.
    fn host(&self) -> HashMap<String, PathBuf> {
        let mut map: HashMap<String, PathBuf> = panpak_core::abi::host_libs()
            .into_iter()
            .filter(|(n, _)| n.starts_with("libc.so") || n.starts_with("ld-linux"))
            .collect();
        for n in [GLIB, GOBJECT, GTHREAD, "libpx.so.1", "libpy.so.1"] {
            map.insert(n.into(), self.dir.join("sys").join(n));
        }
        map
    }

    fn bundled(&self, asker: Asker) -> HashMap<String, PathBuf> {
        let mut map = HashMap::from([
            (GLIB.to_string(), PathBuf::from(format!("lib/{GLIB}"))),
            (GOBJECT.to_string(), PathBuf::from(format!("lib/{GOBJECT}"))),
        ]);
        if asker == Asker::Module {
            map.insert("libmod.so".into(), PathBuf::from("lib/libmod.so"));
        }
        if asker == Asker::OnlyModules {
            map.insert("libmod2.so".into(), PathBuf::from("lib/libmod2.so"));
        }
        if asker == Asker::SystemThenTree {
            map.insert("libpkg.so.1".into(), PathBuf::from("lib/libpkg.so.1"));
        }
        map
    }

    /// The manifest, with the signed report of the modules written in the tree; `converted` adds `[origin]`.
    fn manifest(&self, converted: bool, asker: Asker) -> panpak_core::Manifest {
        let s = |n: &str| n.to_string();
        let mut app = vec![s(GLIB), s(GOBJECT), s("libc.so.6")];
        let mut needs = app.clone();
        let mut files = vec![
            ElfFile {
                path: format!("lib/{GOBJECT}"),
                is_program: false,
                needs: vec![s(GLIB), s("libc.so.6")],
            },
            ElfFile {
                path: format!("lib/{GLIB}"),
                is_program: false,
                needs: vec![s("libc.so.6")],
            },
        ];
        match asker {
            Asker::Secondary => {
                files.push(ElfFile {
                    path: "bin/tool".into(),
                    is_program: true,
                    needs: vec![s(GTHREAD), s("libc.so.6")],
                });
                needs.push(s(GTHREAD));
            }
            Asker::Module => {
                files.push(ElfFile {
                    path: "lib/libmod.so".into(),
                    is_program: false,
                    needs: vec![s(GTHREAD), s("libc.so.6")],
                });
                needs.push(s(GTHREAD));
            }
            Asker::SystemLib => {
                app.push(s("libpx.so.1"));
                needs.push(s("libpx.so.1"));
            }
            Asker::SystemThenTree => {
                app.push(s("libpy.so.1"));
                needs.push(s("libpy.so.1"));
                files.push(ElfFile {
                    path: "lib/libpkg.so.1".into(),
                    is_program: false,
                    needs: vec![s(GTHREAD), s("libc.so.6")],
                });
                needs.push(s(GTHREAD));
            }
            Asker::OnlyModules => {
                app = vec![s("libc.so.6")];
                files.push(ElfFile {
                    path: "lib/libmod2.so".into(),
                    is_program: false,
                    needs: vec![s(GLIB), s(GOBJECT), s(GTHREAD), s("libc.so.6")],
                });
                needs.push(s(GTHREAD));
            }
        }
        files.push(ElfFile {
            path: "bin/app".into(),
            is_program: true,
            needs: app,
        });
        let report =
            panpak_core::modules::make(&files, &self.bundled(asker), &[s("bin/app")]).render();
        fs::write(self.tree().join(".panpak/modules"), &report).unwrap();
        let origin = if converted {
            format!(
                "[origin]\nconverted_from=\"A.AppImage\"\nversion=\"1\"\nsha256=\"{}\"\nsigned_by_upstream=false\n",
                "ab".repeat(32)
            )
        } else {
            String::new()
        };
        let needs: Vec<String> = needs.iter().map(|n| format!("\"{n}\"")).collect();
        toml::from_str(&format!(
            "[app]\nid=\"org.example.glib\"\nname=\"G\"\nversion=\"1\"\nentry=\"bin/app\"\n[abi]\nneeds=[{}]\nmodules=\"{}\"\n{origin}",
            needs.join(","),
            panpak_core::modules::hash(report.as_bytes())
        ))
        .unwrap()
    }

    fn resolve(&self, converted: bool, asker: Asker) -> anyhow::Result<Vec<(String, Source)>> {
        let man = self.manifest(converted, asker);
        let tree = panpak_core::treefs::Tree::open(&self.tree())?;
        let mut files = InfoCache::for_tree(tree);
        resolve_tree(
            &mut files,
            Path::new("/"),
            &self.tree(),
            &man,
            &self.host(),
            &self.bundled(asker),
            &[],
        )
        .map(|r| r.decisions)
    }
}

/// The sources of GLib, GObject and GThread.
fn sides(d: &[(String, Source)]) -> String {
    [GLIB, GOBJECT, GTHREAD]
        .iter()
        .map(|n| match d.iter().find(|(m, _)| m == n) {
            Some((_, Source::Host(_))) => 'H',
            Some((_, Source::Bundled(_))) => 'B',
            None => '-',
        })
        .collect()
}

fn skip() {
    skip::here("Zig cannot be run (set PANPAK_ZIG)");
}

#[test]
fn a_member_that_a_secondary_program_of_a_built_package_needs_counts() {
    let Some(lab) = Lab::new() else { return skip() };
    let d = lab.resolve(false, Asker::Secondary).unwrap();
    // A built package: the library of a secondary program is needed (§7.2). The package lacks it, so its GLib does not win alone, and the
    // atomic rule takes the whole family from the system, which has it all.
    assert_eq!(sides(&d), "HHH", "{d:?}");
}

#[test]
fn a_member_that_only_a_secondary_program_of_a_conversion_asks_is_not_available() {
    let Some(lab) = Lab::new() else { return skip() };
    let d = lab.resolve(true, Asker::Secondary).unwrap();
    assert_eq!(sides(&d), "BB-", "{d:?}");
}

#[test]
fn a_member_that_only_a_module_asks_is_not_available() {
    let Some(lab) = Lab::new() else { return skip() };
    for converted in [false, true] {
        let d = lab.resolve(converted, Asker::Module).unwrap();
        assert_eq!(sides(&d), "BB-", "converted {converted}: {d:?}");
    }
}

#[test]
fn a_member_that_a_library_of_the_system_needs_counts() {
    let Some(lab) = Lab::new() else { return skip() };
    let d = lab.resolve(true, Asker::SystemLib).unwrap();
    // libpx of the system needs GThread: it is needed as much as libpx, so the package's GLib would be mixed with it, and the family comes
    // from the system.
    assert_eq!(sides(&d), "HHH", "{d:?}");
}

#[test]
fn a_family_that_only_modules_use_counts_every_member() {
    let Some(lab) = Lab::new() else { return skip() };
    for converted in [false, true] {
        let d = lab.resolve(converted, Asker::OnlyModules).unwrap();
        // No program needs GLib: every member counts, the package lacks GThread, and the whole family comes from the system (as before).
        assert_eq!(sides(&d), "HHH", "converted {converted}: {d:?}");
    }
}

#[test]
fn a_member_that_a_library_of_the_tree_asks_through_a_library_of_the_system_counts() {
    let Some(lab) = Lab::new() else { return skip() };
    let d = lab.resolve(true, Asker::SystemThenTree).unwrap();
    // libpy of the system needs libpkg of the tree, which needs GThread: GThread counts, and the family comes from the system.
    assert_eq!(sides(&d), "HHH", "{d:?}");
}
