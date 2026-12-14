// SPDX-License-Identifier: MIT OR Apache-2.0
// `panpak init` and the checks of `panpak build` that need neither the network nor an image: a recipe with holes, a lock for another image,
// a source that is not pinned. The build itself (image, compiler, sandbox) is tried by hand and by the harness.
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn cli(dir: &Path, args: &[&str]) -> Output {
    let home = dir.join("home");
    fs::create_dir_all(home.join("cache")).unwrap();
    Command::new(env!("CARGO_BIN_EXE_panpak"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/panpak-test-no-bus",
        )
        .args(args)
        .current_dir(dir)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env_remove("PANPAK_SECRET_FILE")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn lab(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("build-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("proj/data")).unwrap();
    fs::write(
        d.join("proj/meson.build"),
        "project('demo', 'c', version: '1.2.3')\ndependency('gtk4')\n",
    )
    .unwrap();
    fs::write(
        d.join("proj/data/org.example.Demo.desktop.in"),
        "[Desktop Entry]\nName=Demo\n",
    )
    .unwrap();
    d
}

fn key(d: &Path) -> PathBuf {
    let k = d.join("secret.key");
    let o = cli(d, &["keygen", "-o", k.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    k
}

#[test]
fn init_writes_a_recipe_and_a_lock_and_build_refuses_the_holes() {
    let d = lab("init");
    let proj = d.join("proj");
    let o = cli(&d, &["init", proj.to_str().unwrap()]);
    let t = text(&o);
    assert!(
        o.status.success()
            && t.contains("found: build system meson, id org.example.Demo")
            && t.contains("TODO"),
        "{t}"
    );
    assert!(proj.join("panpak.toml").is_file() && proj.join("panpak.lock").is_file());
    let lock = fs::read_to_string(proj.join("panpak.lock")).unwrap();
    assert!(
        lock.contains("name = \"debian-13\"")
            && lock.contains("manifest_digest = \"sha256:")
            && lock.contains("snapshot = "),
        "{lock}"
    );
    // Not overwritten.
    let o = cli(&d, &["init", proj.to_str().unwrap()]);
    assert!(
        !o.status.success() && text(&o).contains("does not overwrite"),
        "{}",
        text(&o)
    );
    // build stops at the holes (no commit, no entry), before any download.
    let k = key(&d);
    let stub = d.join("stub");
    fs::write(&stub, "x").unwrap();
    let o = cli(
        &d,
        &[
            "build",
            proj.to_str().unwrap(),
            "--secret-file",
            k.to_str().unwrap(),
            "--stub",
            stub.to_str().unwrap(),
        ],
    );
    let t = text(&o);
    assert!(
        !o.status.success() && t.contains("PANPAK-E6000") && t.contains("panpak.toml"),
        "{t}"
    );
    assert!(
        !d.join("home/cache/panpak/build/images").exists(),
        "nothing was fetched"
    );
    let _ = Command::new("chmod").args(["-R", "u+w"]).arg(&d).output();
    let _ = fs::remove_dir_all(&d);
}

/// `cli` with another `panpak` program (a link to the one under test in another folder).
fn cli_with(bin: &Path, dir: &Path, args: &[&str]) -> Output {
    let home = dir.join("home");
    fs::create_dir_all(home.join("cache")).unwrap();
    Command::new(bin)
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/panpak-test-no-bus",
        )
        .args(args)
        .current_dir(dir)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env_remove("PANPAK_SECRET_FILE")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn build_without_stub_embeds_the_runtime_next_to_the_program_and_installs_nothing() {
    let d = lab("own-stub");
    let proj = d.join("proj");
    let o = cli(&d, &["init", proj.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let k = key(&d);
    // The program in a folder of its own: a hard link keeps the folder that `current_exe` gives (a copy would be 100 MB).
    let place = |name: &str| {
        let dir = d.join(name);
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("panpak");
        if fs::hard_link(env!("CARGO_BIN_EXE_panpak"), &bin).is_err() {
            fs::copy(env!("CARGO_BIN_EXE_panpak"), &bin).unwrap();
        }
        bin
    };
    let build = |bin: &Path| {
        cli_with(
            bin,
            &d,
            &[
                "build",
                proj.to_str().unwrap(),
                "--secret-file",
                k.to_str().unwrap(),
            ],
        )
    };
    let store = d.join("home/.local/share/panpak");
    // No panpak-stub next to the program: an error that says to give one, also when the store has a runtime (it is not taken).
    fs::create_dir_all(store.join("bin")).unwrap();
    fs::write(store.join("bin/panpak-stub"), "x").unwrap();
    let o = build(&place("alone"));
    let t = text(&o);
    assert!(
        !o.status.success()
            && t.contains("is not next to this panpak program")
            && t.contains("--stub <file>"),
        "{t}"
    );
    assert!(!store.join("runtimes").exists(), "a runtime was installed");
    fs::remove_file(store.join("bin/panpak-stub")).unwrap();
    // With one next to it, build goes on to the recipe (it stops at its holes), and still installs no runtime.
    let bin = place("with-stub");
    fs::write(bin.with_file_name("panpak-stub"), "x").unwrap();
    let o = build(&bin);
    let t = text(&o);
    assert!(
        !o.status.success() && t.contains("PANPAK-E6000") && !t.contains("is not next to"),
        "{t}"
    );
    assert!(!store.join("runtimes").exists(), "a runtime was installed");
    assert!(
        !store.join("bin/panpak-stub").exists(),
        "a runtime was installed"
    );
    let _ = Command::new("chmod").args(["-R", "u+w"]).arg(&d).output();
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn build_without_stub_from_the_store_copy_takes_the_installed_runtime_only_of_the_same_build() {
    use std::os::unix::fs::PermissionsExt;
    let d = lab("store-copy");
    let proj = d.join("proj");
    let o = cli(&d, &["init", proj.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let k = key(&d);
    // The program as the copy of panpak in the store, and the link beside it to an installed runtime (here a script that answers --build-version).
    let store = d.join("home/.local/share/panpak");
    fs::create_dir_all(store.join("bin")).unwrap();
    fs::create_dir_all(store.join("runtimes/1")).unwrap();
    let copy = store.join("bin/panpak");
    if fs::hard_link(env!("CARGO_BIN_EXE_panpak"), &copy).is_err() {
        fs::copy(env!("CARGO_BIN_EXE_panpak"), &copy).unwrap();
    }
    std::os::unix::fs::symlink("../runtimes/1/panpak-stub", store.join("bin/panpak-stub")).unwrap();
    let runtime = store.join("runtimes/1/panpak-stub");
    let answer = |body: &str| {
        fs::write(&runtime, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
    };
    let out = |args: &[&str]| {
        String::from_utf8_lossy(&cli(&d, args).stdout)
            .trim()
            .to_string()
    };
    let version = out(&["--version"])
        .trim_start_matches("panpak ")
        .to_string();
    let mine = format!("{version} {}", out(&["--build-epoch"]))
        .trim()
        .to_string();
    let build = || {
        cli_with(
            &copy,
            &d,
            &[
                "build",
                proj.to_str().unwrap(),
                "--secret-file",
                k.to_str().unwrap(),
            ],
        )
    };
    // The same build: taken (build goes on to the recipe, which stops at its holes).
    answer(&format!("[ \"$1\" = --build-version ] && echo '{mine}'"));
    let o = build();
    let t = text(&o);
    assert!(
        !o.status.success() && t.contains("PANPAK-E6000") && !t.contains("another build"),
        "{t}"
    );
    // Another build: an error that says to give --stub.
    answer("[ \"$1\" = --build-version ] && echo '0.0.1 1'");
    let o = build();
    let t = text(&o);
    assert!(
        !o.status.success()
            && t.contains(&format!("PANPAK-E5002: build needs the runtime to embed: the panpak-stub beside this program is a runtime installed in the store, and it comes from another build (0.0.1 1; this program is {mine}); give it with --stub <file>")),
        "{t}"
    );
    // A program outside the store whose panpak-stub is a link into the store: checked the same way.
    let outside = d.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let other = outside.join("panpak");
    if fs::hard_link(env!("CARGO_BIN_EXE_panpak"), &other).is_err() {
        fs::copy(env!("CARGO_BIN_EXE_panpak"), &other).unwrap();
    }
    std::os::unix::fs::symlink(&runtime, outside.join("panpak-stub")).unwrap();
    let o = cli_with(
        &other,
        &d,
        &[
            "build",
            proj.to_str().unwrap(),
            "--secret-file",
            k.to_str().unwrap(),
        ],
    );
    let t = text(&o);
    assert!(
        !o.status.success() && t.contains("comes from another build (0.0.1 1;"),
        "{t}"
    );
    // An older runtime that does not know the option: the same error.
    answer("echo 'PANPAK-E0001: wrong magic: not a panpak file' >&2; exit 1");
    let o = build();
    let t = text(&o);
    assert!(
        !o.status.success()
            && t.contains(&format!(
                "(its version is not known; this program is {mine}); give it with --stub <file>"
            ))
            && t.contains("--stub <file>"),
        "{t}"
    );
    let _ = Command::new("chmod").args(["-R", "u+w"]).arg(&d).output();
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn panpak_and_its_stub_carry_one_version() {
    // `panpak build` compares `panpak-stub --build-version` with its own version: a version moved in one crate only would refuse every runtime.
    let stub = include_str!("../../panpak-stub/Cargo.toml");
    assert!(
        stub.lines()
            .any(|l| l == format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))),
        "panpak-stub/Cargo.toml does not carry the version of panpak ({})",
        env!("CARGO_PKG_VERSION")
    );
}

fn recipe(extra_source: &str) -> String {
    format!("[app]\nid = \"org.example.Demo\"\nname = \"Demo\"\nversion = \"1\"\nentry = \"bin/demo\"\n[source]\n{extra_source}\n[build]\nsystem = \"meson\"\n")
}

#[test]
fn build_refuses_a_source_that_is_not_pinned_and_a_lock_for_another_image() {
    let d = lab("pin");
    let proj = d.join("proj");
    let k = key(&d);
    let stub = d.join("stub");
    fs::write(&stub, "x").unwrap();
    let build = |d: &Path| {
        cli(
            d,
            &[
                "build",
                proj.to_str().unwrap(),
                "--secret-file",
                k.to_str().unwrap(),
                "--stub",
                stub.to_str().unwrap(),
            ],
        )
    };
    for (what, src, want) in [
        ("a tag", "git = \"https://example.org/a.git\"\ncommit = \"v1.0\"", "full commit id"),
        ("no hash", "url = \"https://example.org/a.tar.gz\"", "sha256"),
        ("plain http", "git = \"http://example.org/a.git\"\ncommit = \"0123456789abcdef0123456789abcdef01234567\"", "https://"),
    ] {
        fs::write(proj.join("panpak.toml"), recipe(src)).unwrap();
        let o = build(&d);
        assert!(!o.status.success() && text(&o).contains(want), "{what}: {}", text(&o));
    }
    // A lock for another image than the recipe's.
    fs::write(proj.join("panpak.toml"), recipe("git = \"https://example.org/a.git\"\ncommit = \"0123456789abcdef0123456789abcdef01234567\"").replace("system = \"meson\"", "system = \"meson\"\nimage = \"debian-13\"")).unwrap();
    fs::write(proj.join("panpak.lock"), "[image]\nname = \"debian-12\"\nmanifest_digest = \"sha256:7378260c0a098d27ac206225db5e7d92b8c7c84ea7afccc86eeb513756bbd392\"\nsnapshot = \"20261107T000000Z\"\n").unwrap();
    let o = build(&d);
    assert!(
        !o.status.success() && text(&o).contains("unknown build image"),
        "a lock for an image this panpak does not know: {}",
        text(&o)
    );
    let _ = Command::new("chmod").args(["-R", "u+w"]).arg(&d).output();
    let _ = fs::remove_dir_all(&d);
}
