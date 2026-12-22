// SPDX-License-Identifier: MIT OR Apache-2.0
// Protected mode, the client side (PANPAK-FORMAT.md 3.1.10): what `list` and `doctor` say about an installed version below the floor its author set,
// `allow-internet` (the confirmation, the choice kept for one app, its cancelling), and the end of the mode when the fixed version arrives. The start
// itself (no network, no written programs) is tested in `tests/protected_mode.py` and in the unit tests of the stub.
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The runtime folder of a test, beside its home (`<home>.run`), as a session has it outside the home: the isolated view does not make a
/// runtime folder that is in the home (`PANPAK-E3003`).
fn runtime_of(home: &Path) -> PathBuf {
    let mut s = home.as_os_str().to_owned();
    s.push(".run");
    PathBuf::from(s)
}

const ID: &str = "org.example.prot";

fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_panpak"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/panpak-test-no-bus",
        )
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_RUNTIME_DIR", runtime_of(home))
        .env_remove("PANPAK_SECRET_FILE")
        .env("PANPAK_TEST_LINK_STORE", "1")
        .env_remove("LANGUAGE")
        .env("LC_ALL", "C")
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

struct Lab {
    home: PathBuf,
    key: PathBuf,
    pubkey: String,
}

impl Drop for Lab {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = Command::new("chmod")
                .args(["-R", "u+w"])
                .arg(&self.home)
                .output();
            let _ = fs::remove_dir_all(&self.home);
            let _ = fs::remove_dir_all(runtime_of(&self.home));
        }
    }
}

fn lab(name: &str) -> Lab {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("protected-{name}-{}", std::process::id()));
    let _ = Command::new("chmod")
        .args(["-R", "u+w"])
        .arg(&home)
        .output();
    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(runtime_of(&home));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(runtime_of(&home)).unwrap();
    fs::set_permissions(runtime_of(&home), fs::Permissions::from_mode(0o700)).unwrap();
    let key = home.join("secret.key");
    let o = cli(&home, &["keygen", "-o", key.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let pubkey = text(&o)
        .lines()
        .find_map(|l| l.strip_prefix("key:    "))
        .unwrap()
        .trim()
        .to_string();
    // An install makes the app ready with the runtime, and the checks of a later install read the tree that this made: the runtime is the real
    // stub next to `panpak` (a file that `cargo test` does not build by itself: `cargo build -p panpak-stub` first). The stub that `pack` embeds
    // is a script.
    let real = Path::new(env!("CARGO_BIN_EXE_panpak")).with_file_name("panpak-stub");
    assert!(
        real.is_file(),
        "{} is missing: build it first (cargo build -p panpak-stub, with the same --target)",
        real.display()
    );
    let stub = home.join("stub");
    fs::write(&stub, "#!/bin/sh\necho 1\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    Lab { home, key, pubkey }
}

impl Lab {
    /// Pack `name` (the file is `<name>.panpak`): the tree holds `body`, the `[release]` text is the author's (may be empty), `previous` is the
    /// package that this one follows. Returns the package or the failed output.
    fn pack(
        &self,
        name: &str,
        body: &str,
        release: &str,
        previous: Option<&Path>,
    ) -> Result<PathBuf, Output> {
        let tree = self.home.join(format!("tree-{name}"));
        let _ = fs::remove_dir_all(&tree);
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(tree.join("bin/hello"), format!("#!/bin/sh\necho {body}\n")).unwrap();
        fs::set_permissions(tree.join("bin/hello"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            tree.join("panpak.toml"),
            format!("[app]\nid = \"{ID}\"\nname = \"Rel\"\nversion = \"{name}\"\nentry = \"bin/hello\"\n{release}[update]\nkey = \"{}\"\n", self.pubkey),
        )
        .unwrap();
        let out = self.home.join(format!("{name}.panpak"));
        let stub = self.home.join("stub");
        let (tree_s, stub_s, key_s, out_s) = (
            tree.to_str().unwrap(),
            stub.to_str().unwrap(),
            self.key.to_str().unwrap(),
            out.to_str().unwrap(),
        );
        let mut args = vec![
            "pack",
            tree_s,
            "--stub",
            stub_s,
            "--secret-file",
            key_s,
            "-o",
            out_s,
        ];
        if let Some(p) = previous {
            args.extend(["--previous", p.to_str().unwrap()]);
        }
        let o = cli(&self.home, &args);
        if o.status.success() {
            Ok(out)
        } else {
            Err(o)
        }
    }

    fn pack_ok(&self, name: &str, body: &str, release: &str, previous: Option<&Path>) -> PathBuf {
        self.pack(name, body, release, previous)
            .unwrap_or_else(|o| panic!("pack {name}: {}", text(&o)))
    }

    fn install(&self, pkg: &Path, flags: &[&str]) -> Output {
        cli(
            &self.home,
            &[
                &["install", "--yes", "--trust-first-key"],
                flags,
                &[pkg.to_str().unwrap()],
            ]
            .concat(),
        )
    }
}

fn code_of(o: &Output, code: &str) -> bool {
    !o.status.success() && text(o).contains(code)
}

fn ok(o: &Output) -> bool {
    o.status.success()
}

/// The floor that the trust record of an app holds (`floor=` in `apps/<id>/trust`).
fn floor_of(appdir: &Path) -> String {
    fs::read_to_string(appdir.join("trust"))
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("floor="))
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Put a floor into the trust record of an app.
fn set_floor(appdir: &Path, floor: u64) {
    let t = fs::read_to_string(appdir.join("trust")).unwrap();
    let out: Vec<String> = t
        .lines()
        .map(|l| {
            if l.starts_with("floor=") {
                format!("floor={floor}")
            } else {
                l.to_string()
            }
        })
        .collect();
    fs::write(appdir.join("trust"), out.join("\n") + "\n").unwrap();
}

#[test]
fn a_floor_above_the_installed_version_shows_in_list_and_doctor_and_the_internet_is_turned_back_on_by_the_person_for_that_app(
) {
    let l = lab("cycle");
    let v1 = l.pack_ok("1", "a", "", None);
    assert!(ok(&l.install(&v1, &[])));
    let appdir = l.home.join(".local/share/panpak/apps").join(ID);
    // Not in protected mode: nothing to turn on, nothing said.
    let o = cli(&l.home, &["allow-internet", "--yes", ID]);
    assert!(
        !ok(&o) && text(&o).contains("not in protected mode"),
        "{}",
        text(&o)
    );
    assert!(!text(&cli(&l.home, &["list"])).contains("protected mode"));
    // A package of another channel with floor 2 is refused, and its floor is seen.
    let beta = l.pack_ok(
        "2",
        "b",
        "[release]\nchannel = \"beta\"\nfloor = 2\nrevision = 2\n",
        None,
    );
    assert!(code_of(&l.install(&beta, &[]), "PANPAK-E4005"));
    assert_eq!(floor_of(&appdir), "2");
    let list = text(&cli(&l.home, &["list"]));
    assert!(
        list.contains(
            "protected mode until updated: no internet, and downloaded program files do not start"
        ),
        "{list}"
    );
    let json = text(&cli(&l.home, &["list", "--json"]));
    assert!(
        json.contains("\"protected\":{\"internet_back_on\":false}"),
        "{json}"
    );
    let doctor = text(&cli(&l.home, &["doctor"]));
    assert!(
        doctor.contains("(org.example.prot) is in protected mode")
            && !doctor.contains("panpak update"),
        "{doctor}"
    );
    // The state for a front end, with the texts, and the menu of the app (the action to turn the internet back on appears with the mode).
    let state = text(&cli(&l.home, &["protected", "--json", ID]));
    assert!(
        state.contains("\"protected\":true")
            && state.contains("\"floor\":2")
            && state.contains("\"actions\":[\"internet_on\"]")
            && state.contains("\"update\":null")
            && state.contains("\"kind\":\"terminal\""),
        "{state}"
    );
    assert!(
        state.contains("\"title\":\"Rel is running in protected mode\""),
        "{state}"
    );
    let other = text(&cli(&l.home, &["protected", "--json", "org.example.other"]));
    assert!(other.contains("PANPAK-E2004"), "{other}");
    // A start that opens a file the app may change is not told that the app is kept in: without the document portal the file, and with a rename
    // its folder, are given to the app directly. A start without a file still is.
    let start = text(&cli(&l.home, &["protected-start", ID, "--with-file"]));
    assert!(
        start.contains("reported a serious problem") && !start.contains("no internet"),
        "{start}"
    );
    let start = text(&cli(&l.home, &["protected-start", ID]));
    assert!(
        start.contains("is in protected mode: no internet."),
        "{start}"
    );
    // While another copy of the app runs (it holds the lock of the copies, shared), a later start is not told that the app is kept in: one router
    // serves all the copies, and that copy may not be kept in. A lock file that no copy holds changes nothing.
    {
        use std::os::unix::io::AsRawFd;
        let dir = panpak_core::stalelocks::app_runtime_dir(
            &runtime_of(&l.home),
            &panpak_core::space::Space::first(ID).unwrap(),
        );
        fs::create_dir_all(&dir).unwrap();
        let running = fs::File::create(dir.join("lock")).unwrap();
        // SAFETY: plain flock(2) on a descriptor of this test.
        assert_eq!(
            unsafe { libc::flock(running.as_raw_fd(), libc::LOCK_SH) },
            0
        );
        let start = text(&cli(&l.home, &["protected-start", ID]));
        assert!(
            start.contains("reported a serious problem") && !start.contains("no internet"),
            "{start}"
        );
        drop(running);
        let start = text(&cli(&l.home, &["protected-start", ID]));
        assert!(
            start.contains("is in protected mode: no internet."),
            "{start}"
        );
        // A copy that a runtime before the short folder name started holds only the lock of that time: it counts too.
        let old = panpak_core::stalelocks::old_copies_lock_path(
            &runtime_of(&l.home),
            &panpak_core::space::Space::first(ID).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        let older = fs::File::create(&old).unwrap();
        // SAFETY: plain flock(2) on a descriptor of this test.
        assert_eq!(unsafe { libc::flock(older.as_raw_fd(), libc::LOCK_SH) }, 0);
        let start = text(&cli(&l.home, &["protected-start", ID]));
        assert!(!start.contains("no internet"), "{start}");
        drop(older);
        // A lock that cannot be looked at (a link in its place) counts as a copy.
        fs::remove_file(dir.join("lock")).unwrap();
        std::os::unix::fs::symlink(l.home.join("elsewhere"), dir.join("lock")).unwrap();
        let start = text(&cli(&l.home, &["protected-start", ID]));
        assert!(!start.contains("no internet"), "{start}");
        fs::remove_dir_all(runtime_of(&l.home).join("panpak")).unwrap();
    }
    // Where the document portal may serve the app (its folder in the runtime folder), the files that the person gives it are a way out, and no
    // text says "no internet"; a runtime folder that is not set counts as the portal.
    let portal = runtime_of(&l.home).join("doc/by-app");
    fs::create_dir_all(&portal).unwrap();
    let list = text(&cli(&l.home, &["list"]));
    assert!(
        list.contains("protected mode until updated") && !list.contains("no internet"),
        "{list}"
    );
    let state = text(&cli(&l.home, &["protected", "--json", ID]));
    assert!(state.contains("\"reach\":\"partial\""), "{state}");
    fs::remove_dir_all(runtime_of(&l.home).join("doc")).unwrap();
    let mut unset = Command::new(env!("CARGO_BIN_EXE_panpak"));
    unset
        .args(["protected", "--json", ID])
        .current_dir(&l.home)
        .env("HOME", &l.home)
        .env("XDG_CONFIG_HOME", l.home.join(".config"))
        .env("XDG_DATA_HOME", l.home.join(".local/share"))
        .env("XDG_CACHE_HOME", l.home.join(".cache"))
        .env_remove("XDG_RUNTIME_DIR")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/panpak-test-no-bus",
        )
        .env("PANPAK_TEST_LINK_STORE", "1")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null());
    let state = text(&unset.output().unwrap());
    assert!(state.contains("\"reach\":\"partial\""), "{state}");
    let state = text(&cli(&l.home, &["protected", "--json", ID]));
    assert!(state.contains("\"reach\":\"kept\""), "{state}");
    let entry = l
        .home
        .join(format!(".local/share/applications/panpak.{ID}.desktop"));
    let menu = fs::read_to_string(&entry).unwrap();
    assert!(
        menu.contains("Actions=Uninstall;Internet;")
            && menu.contains(&format!("allow-internet --ask {ID}"))
            && menu.contains("Name=Turn the internet back on"),
        "{menu}"
    );
    // Without a terminal and without --yes the question is not answered for the person.
    let o = cli(&l.home, &["allow-internet", ID]);
    assert!(
        !ok(&o) && !appdir.join("protected-net").exists(),
        "{}",
        text(&o)
    );
    // With --yes: the risk is told first, the choice is kept, and list says so.
    let o = cli(&l.home, &["allow-internet", "--yes", ID]);
    assert!(
        ok(&o)
            && text(&o).contains("can be used against you")
            && text(&o).contains("Close and reopen"),
        "{}",
        text(&o)
    );
    assert!(
        !text(&o).contains("panpak "),
        "no command in the text: {}",
        text(&o)
    );
    assert!(fs::read_to_string(&entry)
        .unwrap()
        .contains("Name=Turn the internet off again"));
    assert!(appdir.join("protected-net").is_file());
    assert!(text(&cli(&l.home, &["list"])).contains("you turned the internet back on"));
    assert!(text(&cli(&l.home, &["list", "--json"])).contains("\"internet_back_on\":true"));
    // It can be cancelled, twice without harm.
    for _ in 0..2 {
        assert!(ok(&cli(&l.home, &["allow-internet", "--undo", ID])));
    }
    assert!(!appdir.join("protected-net").exists());
    // The fixed version (revision 2, floor 2, the channel of the installed one) ends the mode, tells it, and clears a choice made before.
    assert!(ok(&cli(&l.home, &["allow-internet", "--yes", ID])));
    let fixed = l.pack_ok("3", "c", "[release]\nrevision = 2\nfloor = 2\n", Some(&v1));
    let o = l.install(&fixed, &[]);
    assert!(
        ok(&o) && text(&o).contains("The problem is fixed and the internet works again"),
        "{}",
        text(&o)
    );
    assert!(!appdir.join("protected-net").exists() && !appdir.join("protected").exists());
    assert!(
        !fs::read_to_string(&entry)
            .unwrap()
            .contains("allow-internet"),
        "the action goes with the mode"
    );
    assert!(!text(&cli(&l.home, &["list"])).contains("protected mode"));
    assert!(!text(&cli(&l.home, &["doctor"])).contains("is in protected mode"));
    // The same status in another language, with the catalog of the program (the words are checked in `po/it.po` by the tests of the core).
    set_floor(&appdir, 9);
    let it = Command::new(env!("CARGO_BIN_EXE_panpak"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/panpak-test-no-bus",
        )
        .args(["list"])
        .current_dir(&l.home)
        .env("HOME", &l.home)
        .env("XDG_DATA_HOME", l.home.join(".local/share"))
        .env("XDG_CACHE_HOME", l.home.join(".cache"))
        .env("XDG_CONFIG_HOME", l.home.join(".config"))
        .env("LC_ALL", "it_IT.UTF-8")
        .output()
        .unwrap();
    assert!(
        !text(&it).contains("protected mode") && text(&it).contains(ID),
        "the status is not in English: {}",
        text(&it)
    );
}

#[test]
fn the_end_of_protected_mode_is_told_only_when_the_app_was_in_it() {
    let l = lab("ended");
    let v1 = l.pack_ok("1", "a", "", None);
    assert!(ok(&l.install(&v1, &[])));
    let appdir = l.home.join(".local/share/panpak/apps").join(ID);
    let told =
        |o: &Output| text(o).contains("is updated") || text(o).contains("The problem is fixed");
    // An ordinary update: nothing about protected mode.
    let v2 = l.pack_ok("2", "b", "", Some(&v1));
    let o = l.install(&v2, &[]);
    assert!(ok(&o) && !told(&o), "{}", text(&o));
    // A package that is its own fix (it raises the floor to its own revision), over an app that never ran in the mode: it was not in the mode, so nothing is told.
    let v3 = l.pack_ok("3", "c", "[release]\nrevision = 3\nfloor = 3\n", Some(&v2));
    let o = l.install(&v3, &[]);
    assert!(ok(&o) && !told(&o), "{}", text(&o));
    assert!(!appdir.join("protected").exists());
    // An app that is in the mode (a floor above it was seen, here from a package of another channel that is refused): the fix tells it, once.
    let beta = l.pack_ok(
        "4",
        "d",
        "[release]\nchannel = \"beta\"\nfloor = 9\nrevision = 9\n",
        None,
    );
    assert!(code_of(&l.install(&beta, &[]), "PANPAK-E4005"));
    assert!(appdir.join("protected").is_file(), "the mode is marked");
    let v5 = l.pack_ok("5", "e", "[release]\nrevision = 9\nfloor = 9\n", Some(&v3));
    let o = l.install(&v5, &[]);
    assert!(ok(&o) && told(&o), "{}", text(&o));
    // And an update after it is ordinary again.
    let v6 = l.pack_ok("6", "f", "", Some(&v5));
    let o = l.install(&v6, &[]);
    assert!(ok(&o) && !told(&o), "{}", text(&o));
}
