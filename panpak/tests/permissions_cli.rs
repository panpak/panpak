// SPDX-License-Identifier: MIT OR Apache-2.0
// What the commands print about permissions: the summary, the levels in words, what the app cannot do, the language, and what an update lists.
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

struct Lab {
    home: PathBuf,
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

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

impl Lab {
    fn new(name: &str) -> Lab {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("perm-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(runtime_of(&home));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(runtime_of(&home)).unwrap();
        fs::set_permissions(runtime_of(&home), fs::Permissions::from_mode(0o700)).unwrap();
        let l = Lab { home };
        let o = l.cli("C", &["keygen", "-o", l.home.join("k").to_str().unwrap()]);
        let pubkey = text(&o)
            .lines()
            .find_map(|x| x.strip_prefix("key:").map(|k| k.trim().to_string()))
            .expect("keygen prints the key");
        fs::write(l.home.join("k.pub"), pubkey).unwrap();
        // A runtime to install against.
        let stub = l.home.join("rt-stub");
        fs::write(
            &stub,
            "#!/bin/sh\n[ \"$1\" = --abi-version ] && echo 1\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(l
            .cli(
                "C",
                &[
                    "install-runtime",
                    stub.to_str().unwrap(),
                    "--allow-unsigned"
                ]
            )
            .status
            .success());
        l
    }
    fn cli(&self, lang: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_panpak"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/panpak-test-no-bus",
            )
            .args(args)
            .current_dir(&self.home)
            .env("HOME", &self.home)
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("PANPAK_TEST_LINK_STORE", "1")
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_RUNTIME_DIR", runtime_of(&self.home))
            .env("PANPAK_OWN_RUNTIME", "off")
            .env_remove("PANPAK_SECRET_FILE")
            .env_remove("LANGUAGE")
            .env_remove("LC_ALL")
            .env_remove("NO_COLOR")
            .env("LANG", lang)
            .env("TERM", "xterm")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }
    fn package(&self, name: &str, extra: &str) -> PathBuf {
        let tree = self.home.join(format!("tree-{name}"));
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(tree.join("bin/app"), "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(tree.join("bin/app"), fs::Permissions::from_mode(0o755)).unwrap();
        let key = self.home.join("k");
        let pubkey = fs::read_to_string(self.home.join("k.pub")).unwrap();
        fs::write(
            tree.join("panpak.toml"),
            format!("[app]\nid = \"org.example.perm\"\nname = \"Perm\"\nversion = \"1\"\nentry = \"bin/app\"\n[release]\nrevision = {}\n[update]\nkey = \"{pubkey}\"\n{extra}", revision_of(name)),
        )
        .unwrap();
        let stub = self.home.join("pack-stub");
        fs::write(
            &stub,
            "#!/bin/sh\n[ \"$1\" = --abi-version ] && echo 1\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        let pkg = self.home.join(format!("{name}.panpak"));
        let o = self.cli(
            "C",
            &[
                "pack",
                tree.to_str().unwrap(),
                "--stub",
                stub.to_str().unwrap(),
                "--secret-file",
                key.to_str().unwrap(),
                "-o",
                pkg.to_str().unwrap(),
            ],
        );
        assert!(o.status.success(), "{}", text(&o));
        pkg
    }
}

/// The Italian text of a message, read from the catalog, so that the test holds no Italian of its own.
fn it(msgid: &str) -> String {
    let po = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("po")
            .join("it.po"),
    )
    .unwrap();
    let key = format!("msgid \"{msgid}\"\n");
    let at = po
        .find(&key)
        .unwrap_or_else(|| panic!("no {msgid:?} in po/it.po"))
        + key.len();
    let line = po[at..].lines().next().unwrap();
    let line = if line.starts_with("msgid_plural") {
        po[at..].lines().nth(1).unwrap()
    } else {
        line
    };
    line.split_once('"')
        .unwrap()
        .1
        .trim_end_matches('"')
        .replace("\\\"", "\"")
}

/// What this machine keeps, read from `panpak doctor`: the first line of the summary depends on it (the unit tests of `permissions.rs` cover every case).
#[derive(Clone, Copy, PartialEq, Debug)]
enum System {
    All,
    NoView,
    FewerProtections,
    AppsDoNotStart,
}

/// The Landlock ABI that `doctor` reports: the line of the kernel ("kernel <release>, Landlock V8 (...)"), not the note that names V9 as what a
/// newer kernel would add.
fn landlock_abi(doctor: &str) -> Option<u32> {
    doctor
        .lines()
        .filter(|l| l.contains("kernel ") && l.contains(", Landlock "))
        .find_map(|l| l.split(", Landlock V").nth(1))
        .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|n| n.parse::<u32>().ok())
}

impl Lab {
    /// The isolated view works here. Without it `inspect` says nothing of what the app cannot do (PANPAK-FORMAT.md §9.2).
    fn has_view(&self) -> bool {
        text(&self.cli("C", &["doctor"])).contains("OK   isolated view:")
    }

    fn system(&self) -> System {
        let d = text(&self.cli("C", &["doctor"]));
        let abi = landlock_abi(&d);
        if abi.is_none() || !d.contains("OK   seccomp:") {
            System::AppsDoNotStart
        } else if !d.contains("OK   isolated view:") {
            System::NoView
        } else if abi < Some(6) {
            System::FewerProtections
        } else {
            System::All
        }
    }
}

/// The first line that this machine shows for a package that is `state` ("On", "Limited") on a machine with every layer.
fn first_line(sys: System, state: &str) -> String {
    let here = match sys {
        System::All => state,
        System::AppsDoNotStart | System::NoView => "Not available on this computer",
        System::FewerProtections if state == "On" => "Partial on this computer",
        System::FewerProtections => state,
    };
    format!("Protection: {here}\n")
}

const RICH: &str = "[permissions]\nx11 = true\nnetwork = true\nnetwork_allow_tcp = [443]\nnotifications = true\n[[permissions.home_paths]]\npath = \"Notes\"\naccess = \"ro\"\n";

const NOTES_RW: &str = "[permissions]\n[[permissions.home_paths]]\npath = \"Notes\"\naccess = \"rw\"\n[[permissions.xdg_dirs]]\nname = \"documents\"\naccess = \"rw\"\n";

/// `inspect` and `install` say the same, in the language of the person: the state, and under it the warning that says why.
#[test]
fn an_app_that_gets_around_the_protection_is_limited_with_the_reason_under_it() {
    let sys = Lab::new("limited").system();
    for (name, asks, why) in [
        ("docker", "sockets_allow = [\"/run/docker.sock\"]", "Local service. Through /run/docker.sock it can run other programs, often with administrator rights. This way it can start programs outside the protection."),
        ("bus", "sockets_allow = [\"$XDG_RUNTIME_DIR/bus\"]", "Desktop services. It can talk to every service of your session. This way it can start programs outside the protection."),
        ("home", "home = \"rw\"", "except keys and startup files. This way it might start programs outside the protection."),
    ] {
        let l = Lab::new(&format!("limited-{name}"));
        let pkg = l.package(name, &format!("[permissions]\nx11 = true\n{asks}\n"));
        let pkg = pkg.to_str().unwrap();
        for args in [&["inspect", pkg][..], &["install", "--yes", "--trust-first-key", "--accept-new-permissions", pkg]] {
            let t = text(&l.cli("C", args));
            assert!(t.contains(&first_line(sys, "Limited")), "{sys:?} {name}: {t}");
            assert!(!t.contains("Protection: On"), "{t}");
            // The reason comes before the warning of X11, which is there too.
            let (reason, x11) = (t.find(why), t.find("Old-style windows (X11). It can see and control other apps of this kind"));
            assert!(reason.is_some() && x11.is_some() && reason < x11, "{name}: {t}");
        }
    }
    let l = Lab::new("limited-italian");
    let pkg = l.package(
        "italian",
        "[permissions]\nsockets_allow = [\"/run/docker.sock\"]\n",
    );
    let t = text(&l.cli("it_IT.UTF-8", &["inspect", pkg.to_str().unwrap()]));
    assert!(
        t.contains("può avviare programmi fuori dalla protezione."),
        "{t}"
    );
    if matches!(sys, System::All) {
        assert!(t.contains("Protezione: Limitata\n"), "{t}");
    }
}

#[test]
fn the_folders_that_an_app_can_change_are_in_the_list_before_anything_is_asked() {
    let l = Lab::new("folders");
    let pkg = l.package("notes", NOTES_RW);
    let pkg = pkg.to_str().unwrap();
    for args in [
        &["inspect", pkg][..],
        &["install", "--yes", "--trust-first-key", pkg],
    ] {
        let t = text(&l.cli("C", args));
        assert!(
            t.contains("Part of your home folder. It can read, change and delete Notes.")
                && t.contains("in your Documents folder"),
            "{t}"
        );
    }
}

#[test]
fn install_shows_the_summary_the_levels_in_words_and_what_it_cannot_do() {
    let l = Lab::new("install");
    let pkg = l.package("rich", RICH);
    let sys = l.system();
    let t = text(&l.cli(
        "C",
        &[
            "install",
            "--yes",
            "--trust-first-key",
            pkg.to_str().unwrap(),
        ],
    ));
    // X11 does not make it "Limited": its warning is there.
    assert!(
        t.contains(&first_line(sys, "On")) && t.contains("Old-style windows (X11)."),
        "{sys:?}: {t}"
    );
    assert!(
        t.contains("[!!] High risk") && t.contains("[!] Attention") && t.contains("[ ] Normal"),
        "{t}"
    );
    assert!(
        !t.contains("It cannot use the internet"),
        "an app with the network must not say that it cannot use it: {t}"
    );
    // No color and no Unicode symbols when the output is not a terminal and the locale is not UTF-8.
    assert!(!t.contains('\x1b') && !t.contains('\u{26a0}'), "{t}");
    let plain = l.package("plain", "");
    let t = text(&l.cli("C", &["inspect", plain.to_str().unwrap()]));
    assert!(
        t.contains(&first_line(sys, "On"))
            && t.contains("It asks for nothing beyond its own private folders."),
        "{sys:?}: {t}"
    );
    // In the view this sentence is true; without it nothing is said (PANPAK-FORMAT.md §9.2).
    if l.has_view() {
        assert!(
            t.contains("What it cannot do:")
                && t.contains("It cannot see your documents, photos or other personal files."),
            "{t}"
        );
    } else {
        assert!(!t.contains("What it cannot do:"), "{t}");
    }
}

#[test]
fn the_language_comes_from_the_environment_and_english_is_the_fallback() {
    let l = Lab::new("lang");
    let pkg = l.package("rich", RICH);
    let it_out = text(&l.cli("it_IT.UTF-8", &["inspect", pkg.to_str().unwrap()]));
    let sys = l.system();
    let label = match sys {
        System::All => "On",
        System::AppsDoNotStart | System::NoView => "Not available on this computer",
        System::FewerProtections => "Partial on this computer",
    };
    let (partial, high, cannot) = (
        self::it(label),
        self::it("High risk"),
        self::it("What it cannot do:"),
    );
    assert!(
        partial != label
            && it_out.contains(&format!("Protezione: {partial}\n"))
            && it_out.contains(&format!("[!!] {high}")),
        "{it_out}"
    );
    let plain = l.package("plain", "");
    let plain_out = text(&l.cli("it_IT.UTF-8", &["inspect", plain.to_str().unwrap()]));
    if l.has_view() {
        assert!(
            plain_out.contains(&cannot)
                && plain_out.contains(&self::it(
                    "It cannot see your documents, photos or other personal files."
                )),
            "{plain_out}"
        );
    } else {
        assert!(!plain_out.contains(&cannot), "{plain_out}");
    }
    assert!(
        it_out.contains('\u{26a0}'),
        "a UTF-8 locale gets the symbols: {it_out}"
    );
    let xx = text(&l.cli("xx_YY.UTF-8", &["inspect", pkg.to_str().unwrap()]));
    let label = first_line(sys, "On");
    assert!(xx.contains(&label) && xx.contains("[!!] High risk"), "{xx}");
    let c = text(&l.cli("C", &["inspect", pkg.to_str().unwrap()]));
    assert!(c.contains(&label), "{c}");
}

#[test]
fn list_and_inspect_give_ids_and_levels_in_json() {
    let l = Lab::new("json");
    let pkg = l.package("rich", RICH);
    assert!(l
        .cli(
            "C",
            &[
                "install",
                "--yes",
                "--trust-first-key",
                pkg.to_str().unwrap()
            ]
        )
        .status
        .success());
    let j = text(&l.cli("it_IT.UTF-8", &["inspect", "--json", "org.example.perm"]));
    let word = match l.system() {
        System::All => "on",
        System::AppsDoNotStart | System::NoView => "does_not_open",
        System::FewerProtections => "partial",
    };
    let doc: serde_json::Value = serde_json::from_str(&j).unwrap();
    let perms = &doc["data"]["permissions"];
    assert_eq!(perms["protection"]["key"], word, "{j}");
    let row = |id: &str| {
        let rows = perms["can"].as_array().unwrap();
        rows.iter().find(|r| r["id"] == id).unwrap().clone()
    };
    assert_eq!(row("x11")["level"]["key"], "high");
    assert_eq!(row("network-connect")["level"]["key"], "attention");
    assert_eq!(row("network-connect")["subjects"][0], "443");
    // The keys never change with the language, the texts do.
    assert_eq!(doc["lang"], "it");
    assert_eq!(row("network-connect")["level"]["text"], "Attenzione");
    let t = text(&l.cli("C", &["list"]));
    assert!(
        t.contains("PERMISSIONS") && t.contains("High risk, 4 permissions"),
        "{t}"
    );
}

#[test]
fn an_update_lists_only_what_is_new_and_says_the_current_version_stays() {
    let l = Lab::new("update");
    let first = l.package(
        "v1",
        "[permissions]\nnetwork = true\nnetwork_allow_tcp = [443]\nnotifications = true\n",
    );
    assert!(l
        .cli(
            "C",
            &[
                "install",
                "--yes",
                "--trust-first-key",
                first.to_str().unwrap()
            ]
        )
        .status
        .success());
    let second = l.package("v2", "[permissions]\nnetwork = true\nnetwork_allow_tcp = [443, 8080]\nnotifications = true\naudio = true\n");
    let o = l.cli(
        "C",
        &[
            "install",
            "--yes",
            "--trust-first-key",
            second.to_str().unwrap(),
        ],
    );
    let t = text(&o);
    assert!(!o.status.success() && t.contains("PANPAK-E5004"), "{t}");
    assert!(
        t.contains("This package asks for more than the version you have:"),
        "{t}"
    );
    assert!(
        t.contains("Sound and microphone. It can use the microphone") && t.contains("ports 8080"),
        "{t}"
    );
    assert!(
        !t.contains("ports 443") && !t.contains("Show notifications"),
        "only what is new is listed: {t}"
    );
    assert!(
        t.contains("If you do not accept, you stay on the current version."),
        "{t}"
    );
    let it_out = text(&l.cli(
        "it_IT.UTF-8",
        &[
            "install",
            "--yes",
            "--trust-first-key",
            second.to_str().unwrap(),
        ],
    ));
    assert!(
        it_out.contains(&self::it(
            "If you do not accept, you stay on the current version."
        )),
        "{it_out}"
    );
}

#[test]
fn the_table_is_printed_for_the_readme() {
    let l = Lab::new("table");
    let md = text(&l.cli("it_IT.UTF-8", &["permissions", "--markdown"]));
    assert!(
        md.starts_with("| Level |")
            && md.contains(
                "**Old-style windows (X11).** It can see and control other apps of this kind"
            ),
        "the README table is in English whatever the locale: {md}"
    );
    let plain = text(&l.cli("C", &["permissions"]));
    assert!(
        plain.contains("desktop-bus")
            && plain.contains("High risk")
            && plain.contains("Very high risk"),
        "{plain}"
    );
    // The sentences start in one column, after the longest word of a level.
    let col = |id: &str, sentence: &str| {
        let line = plain
            .lines()
            .find(|l| l.starts_with(&format!("{id} ")))
            .unwrap_or_else(|| panic!("{id}: {plain}"));
        line.find(sentence)
            .unwrap_or_else(|| panic!("{id}: {line}"))
    };
    assert_eq!(
        col("outside", "Asks to run"),
        col("notifications", "Show notifications"),
        "{plain}"
    );
    assert_eq!(
        col("x11", "See and control"),
        col("notifications", "Show notifications"),
        "{plain}"
    );
}

/// The revision of a test package follows the number in its version or name ("2" and "v2" are revision 2): a package that replaces another
/// of the same app has to be a later release, and two different packages of one revision are refused.
fn revision_of(name: &str) -> u64 {
    name.split(|c: char| !c.is_ascii_digit())
        .rfind(|s| !s.is_empty())
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1)
}
