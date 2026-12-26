// SPDX-License-Identifier: MIT OR Apache-2.0
// The runtime that comes with `panpak` (the file `panpak-stub` in the same folder): `install` puts it in the store when there is none, and replaces one that is older or of the
// same build, also one that was installed by hand. One of a release with the same ABI stays, and so does one of a later build.
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::RwLock,
};

/// The runtime folder of a test, beside its home (`<home>.run`), as a session has it outside the home: the isolated view does not make a
/// runtime folder that is in the home (`PANPAK-E3003`).
fn runtime_of(home: &Path) -> PathBuf {
    let mut s = home.as_os_str().to_owned();
    s.push(".run");
    PathBuf::from(s)
}

/// A program that was just written cannot be run while any process holds a descriptor of it open for writing, and a program that another test starts at
/// that moment holds a copy of every descriptor of this process until it calls `exec` (the run then fails with "Text file busy"). So a test writes a
/// program under the write side of this gate, and every start of a program takes the read side for the time of the `fork` and `exec` (not for the run).
static GATE: RwLock<()> = RwLock::new(());

/// Start a program: the gate is held until the new process has called `exec`, which `spawn` waits for.
fn start(cmd: &mut Command) -> std::process::Child {
    let _read = GATE.read().unwrap();
    cmd.spawn().unwrap()
}

struct Lab {
    home: PathBuf,
    bin: PathBuf,
    key: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = start(
                Command::new("chmod")
                    .args(["-R", "u+w"])
                    .arg(&self.home)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null()),
            )
            .wait();
            let _ = fs::remove_dir_all(&self.home);
            let _ = fs::remove_dir_all(runtime_of(&self.home));
        }
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn stub_script(path: &Path, abi: u32, note: &str) {
    stub_script_of(path, abi, note, "");
}

/// A stand-in runtime that says `version` for `--build-version` (nothing, as an old one, when it is empty).
fn stub_script_of(path: &Path, abi: u32, note: &str, version: &str) {
    let _write = GATE.write().unwrap();
    fs::write(
        path,
        format!("#!/bin/sh\n# {note}\n[ \"$1\" = --abi-version ] && echo {abi}\n[ \"$1\" = --build-version ] && echo {version}\nexit 0\n"),
    )
    .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Lab {
    fn new(name: &str) -> Lab {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("own-runtime-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(runtime_of(&home));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(runtime_of(&home)).unwrap();
        fs::set_permissions(runtime_of(&home), fs::Permissions::from_mode(0o700)).unwrap();
        // The program in a folder of its own, with the runtime beside it.
        let bin = home.join("prog");
        fs::create_dir_all(&bin).unwrap();
        {
            let _write = GATE.write().unwrap();
            fs::copy(env!("CARGO_BIN_EXE_panpak"), bin.join("panpak")).unwrap();
            fs::set_permissions(bin.join("panpak"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let key = home.join("secret.key");
        let l = Lab { home, bin, key };
        assert!(l
            .cli(&["keygen", "-o", l.key.to_str().unwrap()])
            .status
            .success());
        l
    }
    fn cli(&self, args: &[&str]) -> Output {
        start(
            Command::new(self.bin.join("panpak"))
                .args(args)
                .current_dir(&self.home)
                .env("HOME", &self.home)
                .env("XDG_CACHE_HOME", self.home.join(".cache"))
                .env("XDG_DATA_HOME", self.home.join(".local/share"))
                .env("XDG_CONFIG_HOME", self.home.join(".config"))
                .env("XDG_RUNTIME_DIR", runtime_of(&self.home))
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    "unix:path=/nonexistent/panpak-test-no-bus",
                )
                .env_remove("PANPAK_SECRET_FILE")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped()),
        )
        .wait_with_output()
        .unwrap()
    }
    /// A package made with a stand-in runtime (the one beside the program is not needed for `pack`).
    fn package(&self) -> PathBuf {
        let tree = self.home.join("tree");
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(tree.join("bin/app"), "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(tree.join("bin/app"), fs::Permissions::from_mode(0o755)).unwrap();
        let o = self.cli(&["keygen", "-o", self.home.join("k2").to_str().unwrap()]);
        let pubkey = text(&o)
            .lines()
            .find_map(|l| l.strip_prefix("key:").map(|k| k.trim().to_string()))
            .unwrap();
        fs::write(tree.join("panpak.toml"), format!("[app]\nid = \"org.example.own\"\nname = \"Own\"\nversion = \"1\"\nentry = \"bin/app\"\n[update]\nkey = \"{pubkey}\"\n")).unwrap();
        let stub = self.home.join("pack-stub");
        stub_script(&stub, 1, "for pack");
        let pkg = self.home.join("own.panpak");
        let o = self.cli(&[
            "pack",
            tree.to_str().unwrap(),
            "--stub",
            stub.to_str().unwrap(),
            "--secret-file",
            self.home.join("k2").to_str().unwrap(),
            "-o",
            pkg.to_str().unwrap(),
        ]);
        assert!(o.status.success(), "{}", text(&o));
        pkg
    }
    fn install(&self, pkg: &Path) -> String {
        text(&self.cli(&[
            "install",
            "--yes",
            "--trust-first-key",
            pkg.to_str().unwrap(),
        ]))
    }
    fn stored_note(&self, abi: u32) -> String {
        fs::read_to_string(
            self.home
                .join(format!(".local/share/panpak/runtimes/{abi}/panpak-stub")),
        )
        .unwrap_or_default()
    }
}

#[test]
fn install_puts_the_runtime_that_comes_with_the_program_and_updates_it() {
    let l = Lab::new("auto");
    let pkg = l.package();
    // No panpak-stub beside the program and none installed: the old message, nothing invented.
    let t = l.install(&pkg);
    assert!(!t.contains("runtime 1 installed from"), "{t}");
    // With the runtime beside the program: installed, with one line.
    stub_script(&l.bin.join("panpak-stub"), 1, "first");
    let t = l.install(&pkg);
    assert!(
        t.contains("panpak: runtime 1 installed from") && t.contains("it comes with this program"),
        "{t}"
    );
    assert!(l.stored_note(1).contains("# first"));
    // Nothing to do the next time: no line.
    let t = l.install(&pkg);
    assert!(!t.contains("panpak: runtime"), "{t}");
    // The program is rebuilt (the same ABI, other bytes): the runtime put here by this mechanism follows it.
    stub_script(&l.bin.join("panpak-stub"), 1, "second");
    let t = l.install(&pkg);
    assert!(t.contains("panpak: runtime 1 updated from"), "{t}");
    assert!(l.stored_note(1).contains("# second"));
    // A newer ABI is installed beside the old one.
    stub_script(&l.bin.join("panpak-stub"), 2, "third");
    let t = l.install(&pkg);
    assert!(t.contains("panpak: runtime 2 updated from"), "{t}");
    assert!(l.stored_note(2).contains("# third"));
}

#[test]
fn a_runtime_installed_by_hand_follows_the_program_but_a_release_is_kept() {
    let l = Lab::new("hand");
    let pkg = l.package();
    let mine = l.home.join("mine-stub");
    stub_script(&mine, 1, "by hand");
    let o = l.cli(&[
        "install-runtime",
        mine.to_str().unwrap(),
        "--allow-unsigned",
    ]);
    assert!(o.status.success(), "{}", text(&o));
    // A build of your own, put there by hand: the program that is run now brings its own, and it is the one that stays.
    stub_script(&l.bin.join("panpak-stub"), 1, "beside the program");
    let t = l.install(&pkg);
    assert!(t.contains("panpak: runtime 1 updated from"), "{t}");
    assert!(l.stored_note(1).contains("# beside the program"));
    // A runtime verified as a release (its folder says so) is not replaced by one of the same ABI.
    fs::write(
        l.home.join(".local/share/panpak/runtimes/1/origin"),
        "release\n",
    )
    .unwrap();
    stub_script(&l.bin.join("panpak-stub"), 1, "another build");
    let t = l.install(&pkg);
    assert!(
        !t.contains("panpak: runtime") && t.contains("runtime 1 stays: it is of a signed release"),
        "{t}"
    );
    assert!(l.stored_note(1).contains("# beside the program"));
}

#[test]
fn an_older_program_does_not_take_a_newer_runtime_away() {
    let l = Lab::new("older");
    let pkg = l.package();
    let own = l.bin.join("panpak-stub");
    let put = |note: &str, version: &str| {
        let f = l.home.join("installed-stub");
        stub_script_of(&f, 1, note, version);
        let o = l.cli(&["install-runtime", f.to_str().unwrap(), "--allow-unsigned"]);
        assert!(o.status.success(), "{}", text(&o));
    };
    // What the installed runtime says, what the one beside the program says, and whether the installed one stays.
    for (have, mine, stays) in [
        ("0.1.0 2000", "0.1.0 1000", true),
        ("0.2.0 1000", "0.1.0 2000", true),
        ("0.1.0 2000", "0.1.0", true),
        ("0.1.0 2000", "", true),
        ("0.1.0 1000", "0.1.0 2000", false),
        ("0.1.0 2000", "0.2.0 1000", false),
        // The same code, built again with a change that was not committed.
        ("0.1.0 2000", "0.1.0 2000", false),
        ("", "0.1.0 1000", false),
        ("", "", false),
    ] {
        put("installed", have);
        stub_script_of(&own, 1, "beside the program", mine);
        let t = l.install(&pkg);
        let case = format!("installed {have:?}, beside the program {mine:?}: {t}");
        assert_eq!(l.stored_note(1).contains("# installed"), stays, "{case}");
        assert_eq!(
            t.contains("panpak: the installed runtime 1 stays: "),
            stays,
            "{case}"
        );
        let known = mine.contains(' ');
        assert_eq!(
            t.contains("it is of a newer build"),
            stays && known,
            "{case}"
        );
        assert_eq!(
            t.contains("does not say when it was built"),
            stays && !known,
            "{case}"
        );
        // The way out that the line names works.
        if stays {
            assert!(
                t.contains(&format!(
                    "panpak install-runtime {} --allow-unsigned",
                    own.display()
                )),
                "{case}"
            );
            let d = text(&l.cli(&["doctor"]));
            assert!(
                d.contains("NOTE the installed runtime is of another build than this program"),
                "{d}"
            );
            let o = l.cli(&["install-runtime", own.to_str().unwrap(), "--allow-unsigned"]);
            assert!(
                o.status.success() && l.stored_note(1).contains("# beside the program"),
                "{case}"
            );
            let d = text(&l.cli(&["doctor"]));
            assert!(!d.contains("of another build than this program"), "{d}");
        }
        assert_eq!(
            t.contains("panpak: runtime 1 updated from"),
            !stays,
            "{case}"
        );
    }
}
