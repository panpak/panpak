// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Qt family of a package (PANPAK-FORMAT.md §7, rule 3, and §7.9), through `resolve_tree` as a start does it.
//!
//! Small libraries are built with Zig in a temporary folder: a `libQt6Core.so.6` that exports a symbol with the version `Qt_6_PRIVATE_API`, a
//! `libQt6Gui.so.6` and a `libQt6Widgets.so.6`, a copy of each "on the system", and a tree that carries Core and Gui but not Widgets, which its
//! program needs. A platform plug-in of the tree asks the private symbol; a module of the tree asks `libQt6Quick.so.6`, which only the system has.
//! A library of the system, `libpop.so.1`, asks `libQt6Quick.so.6` too.
//! Nothing is installed and nothing outside the temporary folder is touched.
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

struct Lab {
    dir: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A shared library `out` with the SONAME `soname`, from `code`, with a version script when `map` is given, linked to `libs`.
fn lib(dir: &Path, out: &str, soname: &str, code: &str, map: Option<&str>, libs: &[&str]) -> bool {
    let stem = out.replace('/', "_");
    fs::write(dir.join(format!("{stem}.c")), code).unwrap();
    let mut args = vec![
        "-shared".to_string(),
        "-fPIC".to_string(),
        format!("-Wl,-soname,{soname}"),
        "-o".to_string(),
        out.to_string(),
        format!("{stem}.c"),
    ];
    if let Some(m) = map {
        fs::write(dir.join(format!("{stem}.map")), m).unwrap();
        args.push(format!("-Wl,--version-script={stem}.map"));
    }
    args.extend(libs.iter().map(|l| l.to_string()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    zig_cc(dir, &args)
}

const CORE_MAP: &str =
    "Qt_6 { global: qt_core; };\nQt_6_PRIVATE_API { global: qt_private; } Qt_6;\n";
const CORE: &str = "int qt_core(void) { return 1; }\nint qt_private(void) { return 2; }\n";

impl Lab {
    fn new() -> Option<Lab> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("panpak-qt-family-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in [
            "sys",
            "tree/lib",
            "tree/bin",
            "tree/plugins/platforms",
            "tree/qml",
            "tree/.panpak",
        ] {
            fs::create_dir_all(dir.join(d)).ok()?;
        }
        let gui = "int qt_core(void);\nint qt_gui(void) { return qt_core(); }\n";
        let widgets = "int qt_core(void);\nint qt_widgets(void) { return qt_core(); }\n";
        let quick = "int qt_core(void);\nint qt_quick(void) { return qt_core(); }\n";
        let mut ok = true;
        for side in ["sys", "tree/lib"] {
            ok =
                ok && lib(
                    &dir,
                    &format!("{side}/libQt6Core.so.6"),
                    "libQt6Core.so.6",
                    CORE,
                    Some(CORE_MAP),
                    &[],
                ) && lib(
                    &dir,
                    &format!("{side}/libQt6Gui.so.6"),
                    "libQt6Gui.so.6",
                    gui,
                    None,
                    &[&format!("{side}/libQt6Core.so.6")],
                );
        }
        ok =
            ok && lib(
                &dir,
                "sys/libQt6Widgets.so.6",
                "libQt6Widgets.so.6",
                widgets,
                None,
                &["sys/libQt6Core.so.6"],
            ) && lib(
                &dir,
                "sys/libQt6Quick.so.6",
                "libQt6Quick.so.6",
                quick,
                None,
                &["sys/libQt6Core.so.6"],
            ) && lib(
                &dir,
                "sys/libpop.so.1",
                "libpop.so.1",
                "int qt_quick(void);\nint pop(void) { return qt_quick(); }\n",
                None,
                &["sys/libQt6Quick.so.6"],
            ) && lib(
                &dir,
                "tree/plugins/platforms/libqfake.so",
                "libqfake.so",
                "int qt_private(void);\nint plugin(void) { return qt_private(); }\n",
                None,
                &["tree/lib/libQt6Core.so.6"],
            ) && lib(
                &dir,
                "tree/qml/libqmlfake.so",
                "libqmlfake.so",
                "int qt_quick(void);\nint module(void) { return qt_quick(); }\n",
                None,
                &["sys/libQt6Quick.so.6"],
            );
        fs::write(
            dir.join("app.c"),
            "int qt_core(void);\nint qt_gui(void);\nint qt_widgets(void);\nint main(void) { return qt_core() + qt_gui() + qt_widgets() == 0; }\n",
        )
        .ok()?;
        ok = ok
            && zig_cc(
                &dir,
                &[
                    "-o",
                    "tree/bin/app",
                    "app.c",
                    "tree/lib/libQt6Core.so.6",
                    "tree/lib/libQt6Gui.so.6",
                    "sys/libQt6Widgets.so.6",
                ],
            );
        ok.then_some(Lab { dir })
    }

    fn tree(&self) -> PathBuf {
        self.dir.join("tree")
    }

    /// The libraries of the system: the test's Qt, and the C library of this computer.
    fn host(&self) -> HashMap<String, PathBuf> {
        let mut map: HashMap<String, PathBuf> = panpak_core::abi::host_libs()
            .into_iter()
            .filter(|(n, _)| n.starts_with("libc.so") || n.starts_with("ld-linux"))
            .collect();
        for n in [
            "libQt6Core.so.6",
            "libQt6Gui.so.6",
            "libQt6Widgets.so.6",
            "libQt6Quick.so.6",
            "libpop.so.1",
        ] {
            map.insert(n.into(), self.dir.join("sys").join(n));
        }
        map
    }

    /// The inventory of the tree; without the platform plug-in when `plugin` is false.
    fn bundled(&self, plugin: bool) -> HashMap<String, PathBuf> {
        let mut map = HashMap::from([
            (
                "libQt6Core.so.6".to_string(),
                PathBuf::from("lib/libQt6Core.so.6"),
            ),
            (
                "libQt6Gui.so.6".to_string(),
                PathBuf::from("lib/libQt6Gui.so.6"),
            ),
            (
                "libqmlfake.so".to_string(),
                PathBuf::from("qml/libqmlfake.so"),
            ),
        ]);
        if plugin {
            map.insert(
                "libqfake.so".into(),
                PathBuf::from("plugins/platforms/libqfake.so"),
            );
        }
        map
    }

    /// The manifest, with the signed report of the modules written in the tree; `converted` adds `[origin]`, `pop` makes the program need
    /// the system's `libpop.so.1`.
    fn manifest(&self, converted: bool, plugin: bool, pop: bool) -> panpak_core::Manifest {
        let qt = |n: &str| n.to_string();
        let mut app = vec![
            qt("libQt6Core.so.6"),
            qt("libQt6Gui.so.6"),
            qt("libQt6Widgets.so.6"),
            qt("libc.so.6"),
        ];
        if pop {
            app.push(qt("libpop.so.1"));
        }
        let mut files = vec![
            ElfFile {
                path: "bin/app".into(),
                is_program: true,
                needs: app,
            },
            ElfFile {
                path: "lib/libQt6Gui.so.6".into(),
                is_program: false,
                needs: vec![qt("libQt6Core.so.6"), qt("libc.so.6")],
            },
            ElfFile {
                path: "lib/libQt6Core.so.6".into(),
                is_program: false,
                needs: vec![qt("libc.so.6")],
            },
            ElfFile {
                path: "qml/libqmlfake.so".into(),
                is_program: false,
                needs: vec![qt("libQt6Quick.so.6"), qt("libc.so.6")],
            },
        ];
        if plugin {
            files.push(ElfFile {
                path: "plugins/platforms/libqfake.so".into(),
                is_program: false,
                needs: vec![qt("libQt6Core.so.6"), qt("libc.so.6")],
            });
        }
        let report = panpak_core::modules::make(&files, &self.bundled(plugin), &[]).render();
        fs::write(self.tree().join(".panpak/modules"), &report).unwrap();
        let origin = if converted {
            format!(
                "[origin]\nconverted_from=\"A.AppImage\"\nversion=\"1\"\nsha256=\"{}\"\nsigned_by_upstream=false\n",
                "ab".repeat(32)
            )
        } else {
            String::new()
        };
        let pop = if pop { ",\"libpop.so.1\"" } else { "" };
        toml::from_str(&format!(
            "[app]\nid=\"org.example.qt\"\nname=\"Q\"\nversion=\"1\"\nentry=\"bin/app\"\n[abi]\nneeds=[\"libQt6Core.so.6\",\"libQt6Gui.so.6\",\"libQt6Widgets.so.6\",\"libQt6Quick.so.6\",\"libc.so.6\"{pop}]\nmodules=\"{}\"\n{origin}",
            panpak_core::modules::hash(report.as_bytes())
        ))
        .unwrap()
    }

    fn resolve(&self, converted: bool, plugin: bool) -> anyhow::Result<Vec<(String, Source)>> {
        self.resolve_with(converted, plugin, false)
    }

    fn resolve_with(
        &self,
        converted: bool,
        plugin: bool,
        pop: bool,
    ) -> anyhow::Result<Vec<(String, Source)>> {
        let man = self.manifest(converted, plugin, pop);
        if !plugin {
            let _ = fs::remove_file(self.tree().join("plugins/platforms/libqfake.so"));
        }
        let tree = panpak_core::treefs::Tree::open(&self.tree())?;
        let mut files = InfoCache::for_tree(tree);
        resolve_tree(
            &mut files,
            Path::new("/"),
            &self.tree(),
            &man,
            &self.host(),
            &self.bundled(plugin),
            &[],
        )
        .map(|r| r.decisions)
    }
}

fn side(d: &[(String, Source)], name: &str) -> char {
    match d.iter().find(|(n, _)| n == name) {
        Some((_, Source::Host(_))) => 'H',
        Some((_, Source::Bundled(_))) => 'B',
        None => '-',
    }
}

/// The sources of Core, Gui, Widgets and Quick.
fn sides(d: &[(String, Source)]) -> String {
    [
        "libQt6Core.so.6",
        "libQt6Gui.so.6",
        "libQt6Widgets.so.6",
        "libQt6Quick.so.6",
    ]
    .iter()
    .map(|n| side(d, n))
    .collect()
}

fn skip() {
    skip::here("Zig cannot be run (set PANPAK_ZIG)");
}

#[test]
fn a_built_package_whose_qt_lacks_a_name_of_its_program_is_refused() {
    let Some(lab) = Lab::new() else { return skip() };
    let e = lab.resolve(false, true).unwrap_err().to_string();
    assert!(
        e.contains("libQt6Widgets.so.6 is needed by the app and missing from its own Qt6"),
        "{e}"
    );
}

#[test]
fn a_conversion_keeps_its_qt_and_takes_from_the_system_only_the_name_it_lacks() {
    let Some(lab) = Lab::new() else { return skip() };
    let d = lab.resolve(true, true).unwrap();
    // Core and Gui of the package, Widgets of the system (as the AppImage does); Quick, asked only by a module, is not available: never the
    // system's next to the package's Qt.
    assert_eq!(sides(&d), "BBH-", "{d:?}");
}

#[test]
fn a_conversion_without_a_file_that_asks_the_private_api_takes_the_whole_family_from_the_system() {
    let Some(lab) = Lab::new() else { return skip() };
    let d = lab.resolve(true, false).unwrap();
    // The package does not cover what its program needs (Widgets), the system does: the whole family from the system (rule 3), Quick with it.
    assert_eq!(sides(&d), "HHHH", "{d:?}");
}

#[test]
fn a_name_that_a_library_of_the_system_needs_counts_as_the_program_s_own() {
    let Some(lab) = Lab::new() else { return skip() };
    let d = lab.resolve_with(true, true, true).unwrap();
    // The program needs the system's libpop, which needs Quick: Quick is not asked only by a module, so it comes from the system as Widgets
    // does, and libpop loads.
    assert_eq!(sides(&d), "BBHH", "{d:?}");
    assert_eq!(side(&d, "libpop.so.1"), 'H', "{d:?}");
}

#[test]
fn a_conversion_with_more_files_than_the_cap_keeps_its_qt() {
    let dir = std::env::temp_dir().join(format!("panpak-qt-cap-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let lab = Lab { dir: dir.clone() };
    let man: panpak_core::Manifest = toml::from_str(&format!(
        "[app]\nid=\"org.example.qt\"\nname=\"Q\"\nversion=\"1\"\nentry=\"bin/app\"\n[origin]\nconverted_from=\"A.AppImage\"\nversion=\"1\"\nsha256=\"{}\"\nsigned_by_upstream=false\n",
        "ab".repeat(32)
    ))
    .unwrap();
    let needs = vec!["libQt6Core.so.6".to_string()];
    // No file is there: none asks the private API. Below the cap the conversion does not keep its Qt; past it, it does.
    for (count, kept) in [(10, false), (panpak_core::abi::MAX_PRIVATE_API_FILES, true)] {
        let mut bundled = HashMap::from([(
            "libQt6Core.so.6".to_string(),
            PathBuf::from("lib/libQt6Core.so.6"),
        )]);
        for i in 0..count {
            bundled.insert(
                format!("libx{i}.so"),
                PathBuf::from(format!("lib/libx{i}.so")),
            );
        }
        let tree = panpak_core::treefs::Tree::open(&dir).unwrap();
        let mut files = InfoCache::for_tree(tree);
        let own = panpak_core::abi::own_qt(&mut files, &dir, &man, &needs, &bundled);
        assert_eq!(own == vec!["Qt6"], kept, "{count} files: {own:?}");
    }
    drop(lab);
}
