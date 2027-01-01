// SPDX-License-Identifier: MIT OR Apache-2.0
// The JSON contract (docs/JSON.md), with the real program: the documents are the examples in conformance/json/, which a front end is tested against too.
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const ID: &str = "org.example.contract";

struct Lab {
    home: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = Command::new("chmod")
            .args(["-R", "u+w"])
            .arg(&self.home)
            .output();
        let _ = fs::remove_dir_all(&self.home);
        let _ = fs::remove_dir_all(self.runtime());
    }
}

impl Lab {
    fn new(name: &str) -> Lab {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("json-{name}-{}", std::process::id()));
        let l = Lab { home };
        fs::create_dir_all(&l.home).unwrap();
        fs::create_dir_all(l.runtime()).unwrap();
        l
    }

    fn runtime(&self) -> PathBuf {
        let mut s = self.home.as_os_str().to_owned();
        s.push(".run");
        PathBuf::from(s)
    }

    fn cli(&self, lang: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_panpak"))
            .args(args)
            .current_dir(&self.home)
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/panpak-test-no-bus",
            )
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("XDG_RUNTIME_DIR", self.runtime())
            .env_remove("PANPAK_SECRET_FILE")
            .env("PANPAK_TEST_LINK_STORE", "1")
            .env("PANPAK_RECOVERY", format!("blake3:{}", "5a".repeat(32)))
            .env_remove("LANGUAGE")
            .env("LC_ALL", lang)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }

    /// The document of a command: standard output has it, on one line, and nothing else.
    fn doc(&self, lang: &str, args: &[&str]) -> Value {
        let o = self.cli(lang, args);
        let out = String::from_utf8(o.stdout).unwrap();
        assert_eq!(out.lines().count(), 1, "{args:?}: {out}");
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc.get("error").is_none(), o.status.success(), "{doc}");
        doc
    }

    fn package(&self, version: &str, revision: u32) -> PathBuf {
        let few = "[permissions]\nnetwork = true\nnetwork_allow_tcp = [443]\n";
        self.package_asking(version, revision, few)
    }

    fn package_asking(&self, version: &str, revision: u32, permissions: &str) -> PathBuf {
        let tree = self.home.join(format!("tree-{version}"));
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(tree.join("bin/app"), "#!/bin/sh\nexit 0\n").unwrap();
        let _ = Command::new("chmod")
            .arg("+x")
            .arg(tree.join("bin/app"))
            .status();
        let key = self.home.join("test.key");
        if !key.exists() {
            fs::write(&key, format!("{}\n", "29".repeat(32))).unwrap();
            let _ = Command::new("chmod").arg("600").arg(&key).status();
        }
        fs::write(tree.join("panpak.toml"), format!("[app]\nid = \"{ID}\"\nname = \"Contract\"\nversion = \"{version}\"\nentry = \"bin/app\"\n[release]\nrevision = {revision}\n[update]\nurl = \"https://example.org/contract.panpak\"\n{permissions}")).unwrap();
        let out = self.home.join(format!("{version}.panpak"));
        let stub = Path::new(env!("CARGO_BIN_EXE_panpak")).with_file_name("panpak-stub");
        assert!(
            stub.exists(),
            "{} is missing: build it first (cargo build -p panpak-stub)",
            stub.display()
        );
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
                out.to_str().unwrap(),
            ],
        );
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let o = self.cli(
            "C",
            &[
                "install-runtime",
                stub.to_str().unwrap(),
                "--allow-unsigned",
            ],
        );
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        out
    }
}

impl Lab {
    fn install(&self, pkg: &Path) {
        let args = [
            "install",
            "--yes",
            "--trust-first-key",
            pkg.to_str().unwrap(),
        ];
        let o = self.cli("C", &args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }

    fn appdir(&self, id: &str) -> PathBuf {
        self.home.join(".local/share/panpak/apps").join(id)
    }

    /// The link `name` of an app names the record of `version`, as an update that is staged or a rollback leaves it.
    fn link(&self, id: &str, name: &str, version: &str) {
        let record = fs::read_dir(self.home.join(".local/share/panpak/packages"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .find(|n| n.starts_with(&format!("{id}@{version}@")))
            .unwrap();
        let link = self.appdir(id).join(name);
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(format!("../../packages/{record}"), link).unwrap();
    }

    fn checked_now(&self, id: &str) {
        fs::write(self.appdir(id).join("update-state"), "last_check=1\n").unwrap();
    }

    fn set_floor(&self, id: &str, floor: u32) {
        let trust = self.appdir(id).join("trust");
        let text = fs::read_to_string(&trust).unwrap();
        let mut lines: Vec<&str> = text.lines().filter(|l| !l.starts_with("floor=")).collect();
        let floor = format!("floor={floor}");
        lines.push(&floor);
        fs::write(&trust, lines.join("\n") + "\n").unwrap();
    }

    fn app(&self) -> Value {
        self.doc("C", &["list", "--json"])["data"]["apps"][0].clone()
    }
}

/// What depends on the machine or on the build becomes a fixed value.
fn fixed(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, v) in m.iter_mut() {
                match k.as_str() {
                    "panpak" if v.is_string() => *v = json!("0.0.0"),
                    "package" | "tree" | "data" | "cache" if v.is_u64() => *v = json!(4096),
                    "key_fingerprint" | "root" => *v = json!("0000000000000000"),
                    "bytes" | "files" if v.is_u64() => *v = json!(1),
                    // The library of the computer that runs the test.
                    "system" if v.is_string() => *v = json!("2.41"),
                    // An older libxcb adds a sentence to the explanation of X11.
                    "detail" => {
                        let open = format!(" {}", panpak_core::permissions::X11_SOCKETS_OPEN);
                        *v = json!(v.as_str().unwrap().replace(&open, ""));
                    }
                    _ => fixed(v),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(fixed),
        _ => {}
    }
}

/// The document is the example `name`. `PANPAK_UPDATE_JSON=1` writes the examples again.
fn is_example(name: &str, mut doc: Value) {
    fixed(&mut doc);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../conformance/json/{name}.json"));
    let text = serde_json::to_string_pretty(&doc).unwrap() + "\n";
    if std::env::var_os("PANPAK_UPDATE_JSON").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &text).unwrap();
    }
    let have = fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(have, text, "{name}: the contract changed; docs/JSON.md says what may change (then: PANPAK_UPDATE_JSON=1)");
}

#[test]
fn the_documents_are_the_examples() {
    let l = Lab::new("examples");
    is_example("version", l.doc("C", &["version", "--json"]));
    let pkg = l.package("1.0", 1);
    let o = l.cli(
        "C",
        &[
            "install",
            "--yes",
            "--trust-first-key",
            pkg.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // What this computer enforces changes the document: the examples are of a computer with every protection.
    let list = l.doc("C", &["list", "--json=1"]);
    if list["data"]["protection"]["key"] == "full" {
        is_example("list", list);
        is_example("list-it", l.doc("it_IT.UTF-8", &["list", "--json"]));
        is_example("inspect-app", l.doc("C", &["inspect", "--json", ID]));
        is_example(
            "inspect-file",
            l.doc("C", &["inspect", "--json", "--", pkg.to_str().unwrap()]),
        );
    } else {
        skip::here("this computer has not every protection: the documents of an app differ");
    }
    is_example("icon", l.doc("C", &["icon", "--json", ID]));
    is_example("verify", l.doc("C", &["verify", "--json", ID]));
    is_example("protected", l.doc("C", &["protected", "--json", ID]));
    is_example(
        "error-not-installed",
        l.doc("C", &["start", "--json", "org.example.nothere"]),
    );
}

#[path = "../../testsupport/skip.rs"]
mod skip;

#[test]
fn one_document_whatever_happens() {
    use std::os::unix::fs::PermissionsExt;
    let l = Lab::new("one");
    let pkg = l.package("1.0", 1);
    let o = l.cli(
        "C",
        &[
            "install",
            "--yes",
            "--trust-first-key",
            pkg.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // An app that is not here is never "not in protected mode".
    let d = l.doc("C", &["protected", "--json", "org.example.nothere"]);
    assert_eq!(d["error"]["code"], "PANPAK-E2004");
    // A file with the name of the app in the current folder does not take its place, and is read only after `--`.
    fs::write(l.home.join(ID), "not a package").unwrap();
    let d = l.doc("C", &["inspect", "--json", "./1.0.panpak"]);
    assert_eq!(d["error"]["class"], "usage", "{d}");
    let d = l.doc("C", &["inspect", "--json", "org.example.nothere"]);
    assert_eq!(d["error"]["class"], "not_installed", "{d}");
    assert_eq!(l.doc("C", &["inspect", "--json", ID])["data"]["id"], ID);
    let d = l.doc("C", &["inspect", "--json", "--", ID]);
    assert!(d.get("error").is_some(), "{d}");
    // A damaged file: the document says so, there is no second one, and a script sees it in the exit status.
    let tree = fs::read_dir(l.home.join(".local/share/panpak/trees")).unwrap();
    let file = tree
        .flatten()
        .map(|e| e.path().join("bin/app"))
        .find(|p| p.is_file())
        .unwrap();
    fs::set_permissions(file.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&file, "#!/bin/sh\nexit 1\n").unwrap();
    let o = l.cli("C", &["verify", "--json", ID]);
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(out.lines().count(), 1, "{out}");
    let d: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(d["data"]["ok"], false);
    assert!(!o.status.success());
    // Another program in the place of the launcher is not started.
    let launcher = l.home.join(".local/bin").join(ID);
    fs::write(
        &launcher,
        format!("#!/bin/sh\ntouch {}/ran\n", l.home.display()),
    )
    .unwrap();
    l.cli("C", &["start", "--json", ID]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!l.home.join("ran").exists());
    // An id is an id, and a file is a file: no path as an id, nothing that would wait for ever.
    let d = l.doc("C", &["inspect", "--json", "../apps/x"]);
    assert!(d.get("error").is_some(), "{d}");
    let fifo = l.home.join("fifo");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let d = l.doc("C", &["inspect", "--json", "--", "fifo"]);
    assert_eq!(d["error"]["code"], "PANPAK-E5001");
    assert_eq!(
        l.doc("C", &["inspect", "--json", ID, "--"])["data"]["id"],
        ID
    );
}

/// A package that asks for a lot: the app is tested against this document, so that no permission is left out of its page.
#[test]
fn every_permission_of_a_package_is_in_the_document() {
    let l = Lab::new("asks");
    let ask = "[permissions]\nx11 = true\nnetwork = true\naudio = true\nnotifications = true\ntray = true\nmpris = true\ndevices = [\"gamepad\", \"camera\"]\nexec_written = true\ngvfs = true\nprinting = true\nsockets_allow = [\"/run/some/service\"]\n[[permissions.xdg_dirs]]\nname = \"documents\"\naccess = \"rw\"\n[[permissions.xdg_dirs]]\nname = \"music\"\naccess = \"rw\"\n[[permissions.xdg_dirs]]\nname = \"videos\"\naccess = \"ro\"\n[[permissions.home_paths]]\npath = \"Notes\"\naccess = \"rw\"\n";
    let pkg = l.package_asking("1.0", 1, ask);
    let d = l.doc("C", &["inspect", "--json", "--", pkg.to_str().unwrap()]);
    let rows = d["data"]["permissions"]["can"].as_array().unwrap();
    let ids: Vec<_> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    for id in [
        "x11",
        "network-any",
        "audio",
        "notifications",
        "tray",
        "media-keys",
        "devices",
        "camera",
        "exec-written",
        "gvfs",
        "printing",
        "socket",
        "folder-write",
        "folder-read",
        "home-path-write",
    ] {
        assert!(ids.contains(&id), "{id} is not in {ids:?}");
    }
    if l.doc("C", &["list", "--json"])["data"]["protection"]["key"] == "full" {
        is_example("inspect-permissions", d);
    } else {
        skip::here("this computer has not every protection: the documents of an app differ");
    }
}

fn keys(lines: &Value) -> Vec<&str> {
    let lines = lines.as_array().unwrap();
    lines.iter().map(|l| l["key"].as_str().unwrap()).collect()
}

/// Parts of an app that are not there are one sentence for the person; what is wrong in another way keeps its own words.
#[test]
fn an_app_with_missing_parts_says_what_to_do() {
    let l = Lab::new("parts");
    l.install(&l.package("1.0", 1));
    assert!(l.app()["problems"].as_array().unwrap().is_empty());
    let menu = l.home.join(".local/share/applications");
    for f in fs::read_dir(&menu).unwrap().flatten() {
        if f.file_name().to_string_lossy().contains(ID) {
            fs::remove_file(f.path()).unwrap();
        }
    }
    let said = json!(["Some files of Contract are missing. Install it again: your data stays."]);
    assert_eq!(l.app()["problems"], said);
    // Without its current version it still has its name.
    fs::remove_file(l.appdir(ID).join("current")).unwrap();
    let app = l.app();
    assert_eq!(
        (&app["name"], &app["problems"]),
        (&json!("Contract"), &said)
    );
    // Not a part that is missing: installing it again is not known to be the answer.
    fs::write(l.appdir(ID).join("current"), "").unwrap();
    let problems = l.app()["problems"].clone();
    let problems = problems.as_array().unwrap();
    assert!(
        problems.contains(&json!("`current` is not a link")),
        "{problems:?}"
    );
}

/// "Up to date", the update that is ready and the way back are said only when they are true.
#[test]
fn what_is_said_of_the_updates_is_what_the_store_knows() {
    let l = Lab::new("states");
    l.install(&l.package("1.0", 1));
    assert!(l.app()["lines"].as_array().unwrap().is_empty());
    l.checked_now(ID);
    let app = l.app();
    assert_eq!(keys(&app["lines"]), ["current"]);
    assert_eq!(app["version_text"], "Version 1.0, up to date");
    l.install(&l.package("2.0", 2));
    // As an update leaves it.
    l.link(ID, "previous", "1.0");
    assert_eq!(l.app()["previous"]["version"], "1.0");
    // The person goes back: the newer version was seen, so the one that is here is not up to date, and "go back" would go forward.
    let o = l.cli("C", &["rollback", ID]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    l.checked_now(ID);
    let app = l.app();
    assert_eq!(
        (&app["version"], &app["updates"]["state"], &app["previous"]),
        (&json!("1.0"), &json!("older"), &Value::Null)
    );
    assert!(keys(&app["lines"]).is_empty());
    // An update that is ready starts with the app; one that asks for permissions waits for the person; once accepted it waits no more.
    l.link(ID, "pending", "2.0");
    let app = l.app();
    assert_eq!(app["updates"]["state"], "ready");
    assert_eq!(app["updates"]["ready"], "2.0");
    let state = l.appdir(ID).join("pending-state");
    fs::write(&state, "needs_accept=1\nsecurity=0\naccepted=0\n").unwrap();
    let app = l.app();
    assert_eq!(app["waiting"][0]["kind"], "new_permissions");
    panpak_core::pending::accept(&l.appdir(ID)).unwrap();
    let app = l.app();
    assert_eq!(app["updates"]["state"], "ready");
    assert!(app["waiting"].as_array().unwrap().is_empty());
    // In protected mode: never up to date; the update that ends it is all that it takes, and one that is still below the floor is not offered.
    l.set_floor(ID, 2);
    let app = l.app();
    assert!(app["protected"].is_object(), "{app}");
    assert!(app["waiting"].as_array().unwrap().is_empty(), "{app}");
    fs::write(&state, "needs_accept=0\nsecurity=0\naccepted=0\n").unwrap();
    let app = l.app();
    assert!(app["waiting"].as_array().unwrap().is_empty(), "{app}");
    assert_eq!(keys(&app["lines"]), ["must_update"]);
    assert_eq!(app["updates"]["now"], true);
    let why = app["updates"]["why"].as_str().unwrap();
    assert!(why.starts_with("The author reported a problem"), "{why}");
    // The same while a copy is open: the next start applies it, not a click.
    {
        use std::os::fd::AsRawFd;
        let first = panpak_core::space::Space::first(ID).unwrap();
        let folder = panpak_core::stalelocks::app_runtime_dir(&l.runtime(), &first);
        fs::create_dir_all(&folder).unwrap();
        let lock = fs::File::create(folder.join("lock")).unwrap();
        // SAFETY: flock on a descriptor of this test.
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_SH) }, 0);
        let app = l.app();
        assert_eq!(app["updates"]["now"], false, "{app}");
        // That copy may have been open before the mode, with its internet.
        let why = &app["updates"]["why"];
        assert_eq!(why, "The author reported a problem in this version.");
        let line = app["lines"][0]["text"].as_str().unwrap();
        assert!(line.ends_with("Close it and open it again."), "{line}");
    }
    // Reading takes no lock, and does not even make its file: a start that applies the update must never meet it.
    let first = panpak_core::space::Space::first(ID).unwrap();
    let copies = panpak_core::stalelocks::app_runtime_dir(&l.runtime(), &first);
    fs::remove_dir_all(&copies).unwrap();
    assert_eq!(l.app()["updates"]["now"], true);
    assert!(!copies.exists(), "the list made {}", copies.display());
    // Without its state it is not known what the update asks.
    fs::remove_file(&state).unwrap();
    assert!(l.app()["updates"]["offer"].is_null());
    // One that asks for something more waits for an answer, as outside the mode.
    fs::write(&state, "needs_accept=1\nsecurity=0\naccepted=0\n").unwrap();
    let app = l.app();
    assert_eq!(app["waiting"][0]["kind"], "new_permissions");
    assert_eq!(app["updates"]["now"], false);
    assert_eq!(app["updates"]["why"], "");
    fs::write(&state, "needs_accept=0\nsecurity=0\naccepted=0\n").unwrap();
    if l.doc("C", &["list", "--json"])["data"]["protection"]["key"] == "full" {
        is_example("protected-app", l.doc("C", &["protected", "--json", ID]));
    } else {
        skip::here("this computer has not every protection: the documents of an app differ");
    }
    l.set_floor(ID, 3);
    let app = l.app();
    assert_eq!(app["updates"]["ready"], Value::Null);
    assert!(app["waiting"].as_array().unwrap().is_empty());
    assert_eq!(app["updates"]["state"], "unknown");
    // A record that cannot be read: nothing is known, so nothing good is said.
    l.set_floor(ID, 0);
    let record = fs::canonicalize(l.appdir(ID).join("current")).unwrap();
    let _ = fs::remove_file(&record);
    fs::write(&record, "not a record").unwrap();
    let app = l.app();
    assert_ne!(app["updates"]["state"], "current");
    assert!(!keys(&app["lines"]).contains(&"current"));
    assert_eq!(app["version_text"], "");
}

/// `pending-state` was written over a version that could do more: it says that nothing is asked. Over the version of now something is, so no button enters it.
#[test]
fn an_update_that_asks_over_the_version_of_now_has_no_button() {
    let l = Lab::new("less");
    l.install(&l.package("1.0", 1));
    let more = "[permissions]\nnetwork = true\nnotifications = true\n";
    let more = l.package_asking("2.0", 2, more);
    let yes = ["install", "--yes", "--accept-new-permissions"];
    let o = l.cli("C", &[&yes[..], &[more.to_str().unwrap()]].concat());
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    l.link(ID, "current", "1.0");
    l.link(ID, "pending", "2.0");
    let state = l.appdir(ID).join("pending-state");
    fs::write(state, "needs_accept=0\nsecurity=0\naccepted=0\n").unwrap();
    let app = l.app();
    let updates = &app["updates"];
    assert_eq!(updates["state"], "waits_for_you", "{app}");
    assert!(
        updates["offer"].is_null() && updates["now"] == false,
        "{app}"
    );
}

/// Two apps with one name, whatever the case, the spaces and what nobody sees: both say what tells them apart, in the list and alone, until one goes. The data of one that is gone count for nothing.
#[test]
fn two_apps_with_one_name_are_marked() {
    let l = Lab::new("same-name");
    let pkg = l.package("1.0", 1);
    l.install(&pkg);
    let marked = |id: &str| {
        let list = l.doc("C", &["list", "--json"])["data"]["apps"].clone();
        let of = |a: &&Value| a["id"] == id;
        let in_list = list.as_array().unwrap().iter().find(of).unwrap()["apart"].clone();
        let alone = l.doc("C", &["inspect", "--json", id])["data"]["app"]["apart"].clone();
        assert_eq!(in_list, alone, "{id}");
        alone
            .as_str()
            .is_some_and(|a| a.starts_with("installed today at "))
    };
    assert!(!marked(ID));
    // The day is written at the first install, and an update does not change it.
    let day = || {
        let trust = fs::read_to_string(l.appdir(ID).join("trust")).unwrap();
        let line = trust.lines().find(|l| l.starts_with("installed="));
        line.expect("no day of the install").to_string()
    };
    let first = day();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    l.install(&l.package("2.0", 2));
    assert_eq!(day(), first);
    let tree = l.home.join("tree-1.0/panpak.toml");
    let text = fs::read_to_string(&tree).unwrap();
    let twin = "org.example.twin";
    let text = text
        .replace(ID, twin)
        .replace("name = \"Contract\"", "name = \"con TRA\u{200b}ct\"");
    fs::write(&tree, text).unwrap();
    let out = l.home.join("twin.panpak");
    let stub = Path::new(env!("CARGO_BIN_EXE_panpak")).with_file_name("panpak-stub");
    let key = l.home.join("test.key");
    let args = [
        "pack",
        tree.parent().unwrap().to_str().unwrap(),
        "--stub",
        stub.to_str().unwrap(),
        "--secret-file",
        key.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
    ];
    let o = l.cli("C", &args);
    assert!(o.status.success(), "{o:?}");
    l.install(&out);
    assert!(marked(ID) && marked(twin));
    let line = |id: &str| l.doc("C", &["inspect", "--json", id])["data"]["app"]["apart"].clone();
    assert_ne!(line(ID), line(twin));
    // The twin lost its version, and has no page: the list and the page of the other one still agree (`marked` compares them), and the question does not see a twin either.
    let current = l.appdir(twin).join("current");
    let to = fs::read_link(&current).unwrap();
    fs::remove_file(&current).unwrap();
    assert!(!marked(ID));
    std::os::unix::fs::symlink(to, &current).unwrap();
    let data = l.home.join(".local/share/panpak/userdata").join(twin);
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("mine"), "mine").unwrap();
    assert!(l.cli("C", &["remove", "--yes", twin]).status.success());
    assert!(!marked(ID));
}

/// A first install that is refused leaves nothing, and the data that were there stay with their note.
#[test]
fn a_refused_first_install_leaves_nothing() {
    let l = Lab::new("refused");
    let pkg = l.package("1.0", 1);
    let refuse = || {
        // Nobody says whom to trust.
        let o = l.cli("C", &["install", "--yes", pkg.to_str().unwrap()]);
        assert!(!o.status.success());
        assert!(!l.appdir(ID).exists());
        l.doc("C", &["list", "--json"])["data"].clone()
    };
    let list = refuse();
    assert_eq!(list["apps"], json!([]));
    assert_eq!(list["summary"], "0 apps installed");
    // The app was here before, and its data still are.
    l.install(&pkg);
    let store = l.home.join(".local/share/panpak");
    let userdata = store.join("userdata").join(ID);
    fs::create_dir_all(&userdata).unwrap();
    fs::write(userdata.join("mine"), "mine").unwrap();
    let o = l.cli("C", &["remove", "--yes", ID]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let before = l.cli("C", &["data", ID]).stdout;
    let list = refuse();
    assert_eq!(list["apps"][0]["status"], "data-only");
    assert_eq!(fs::read(userdata.join("mine")).unwrap(), b"mine");
    assert_eq!(l.cli("C", &["data", ID]).stdout, before);
    // An installed app stays as it is when another package of it is refused.
    l.install(&pkg);
    let more = l.package_asking(
        "2.0",
        2,
        "[permissions]\nnetwork = true\nnotifications = true\n",
    );
    let o = l.cli("C", &["install", "--yes", more.to_str().unwrap()]);
    assert!(!o.status.success());
    let app = l.app();
    assert_eq!(
        (&app["status"], &app["version"]),
        (&json!("ok"), &json!("1.0"))
    );
}

/// The folder of an app is a link to a folder that is not of the store: whatever is in it, no command writes or deletes anything there.
#[test]
fn a_link_in_the_place_of_the_folder_of_an_app_is_not_followed() {
    let l = Lab::new("linked");
    let pkg = l.package("1.0", 1);
    let pkg = pkg.to_str().unwrap();
    let install = ["install", "--yes", "--trust-first-key", pkg];
    let apps = l.home.join(".local/share/panpak/apps");
    fs::create_dir_all(&apps).unwrap();
    let whole = |d: &Path| {
        let mut all = Vec::new();
        let mut todo = vec![d.to_path_buf()];
        while let Some(p) = todo.pop() {
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                todo.extend(fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
            }
            let link = fs::read_link(&p).ok();
            let text = fs::read(&p).unwrap_or_default();
            all.push((p, link, text, m.modified().unwrap()));
        }
        all.sort();
        all
    };
    for (n, files) in [
        &[][..],
        &["unfinished"],
        &["unfinished", "mine", "photos/one"],
        &["unfinished/mine"],
        &["unfinished", "trust", "current"],
    ]
    .iter()
    .enumerate()
    {
        let outside = l.home.join(format!("outside{n}"));
        for f in *files {
            let f = outside.join(f);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "mine").unwrap();
        }
        fs::create_dir_all(&outside).unwrap();
        // Links as the ones of an app, whose records are not here.
        if n == 2 {
            for link in ["previous", "last_good"] {
                let gone = format!("../../packages/{ID}@0@{}.rec", "ab".repeat(32));
                std::os::unix::fs::symlink(gone, outside.join(link)).unwrap();
            }
        }
        let before = whole(&outside);
        for args in [
            &["list"][..],
            &["list", "--json"],
            &["gc"],
            &install,
            &["remove", "--yes", ID],
            &["remove", "--yes", "--purge-data", ID],
        ] {
            if fs::symlink_metadata(l.appdir(ID)).is_err() {
                std::os::unix::fs::symlink(&outside, l.appdir(ID)).unwrap();
            }
            let o = l.cli("C", args);
            let said = String::from_utf8_lossy(&o.stderr);
            assert_eq!(whole(&outside), before, "{files:?} {args:?}: {said}");
            if args[0] == "install" {
                assert!(
                    !o.status.success() && said.contains("a link is not followed"),
                    "{said}"
                );
            }
        }
        let _ = fs::remove_file(l.appdir(ID));
    }
    // A real app that was put behind a link by hand: the list never followed one, so it is not whole. Its folder is not changed either.
    l.install(Path::new(pkg));
    let moved = l.home.join("moved");
    fs::rename(l.appdir(ID), &moved).unwrap();
    std::os::unix::fs::symlink(&moved, l.appdir(ID)).unwrap();
    let before = whole(&moved);
    for args in [&["gc"][..], &install, &["list"]] {
        l.cli("C", args);
        assert_eq!(whole(&moved), before, "{args:?}");
    }
    assert_eq!(l.app()["status"], "incomplete");
    fs::remove_file(l.appdir(ID)).unwrap();
    // A folder of that name, in a real folder of an app, is no mark: the collection leaves what is there.
    let inside = l.appdir(ID).join("unfinished");
    fs::create_dir_all(&inside).unwrap();
    fs::write(inside.join("mine"), "mine").unwrap();
    for args in [&["list"][..], &["gc"]] {
        l.cli("C", args);
        assert_eq!(fs::read(inside.join("mine")).unwrap(), b"mine", "{args:?}");
    }
}

/// Only the data of an app that was removed: no app, no version, nothing to update.
#[test]
fn what_is_left_of_an_app_is_not_an_app() {
    let l = Lab::new("left");
    l.install(&l.package("1.0", 1));
    fs::create_dir_all(l.home.join(".local/share/panpak/userdata").join(ID)).unwrap();
    let o = l.cli("C", &["remove", "--yes", ID]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let list = l.doc("C", &["list", "--json"]);
    assert_eq!(list["data"]["summary"], "0 apps installed");
    let left = &list["data"]["apps"][0];
    assert_eq!(left["status"], "data-only", "{left}");
    assert!(left["lines"].as_array().unwrap().is_empty());
    assert_eq!(
        (&left["version_text"], &left["updates"]["text"]),
        (&json!(""), &json!(""))
    );
}

/// `start` runs the runtime of the store on the installed version, with no open file of the front end.
#[test]
fn a_start_gives_the_app_nothing_of_the_front_end() {
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
    let l = Lab::new("start");
    l.install(&l.package("1.0", 1));
    let (stub, seen) = (
        l.home.join(".local/share/panpak/bin/panpak-stub"),
        l.home.join("seen"),
    );
    let _ = fs::remove_file(&stub);
    fs::write(
        &stub,
        format!(
            "#!/bin/sh\n{{ echo \"$@\"; ls -l /proc/$$/fd; }} > {0}.part\nmv {0}.part {0}\n",
            seen.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    // A file that the front end holds open, and that its children inherit.
    let held = fs::File::create(l.home.join("held-by-the-front-end")).unwrap();
    // SAFETY: a descriptor of this process, open as long as `held` lives.
    assert_eq!(
        unsafe { libc::fcntl(held.as_raw_fd(), libc::F_SETFD, 0) },
        0
    );
    let d = l.doc("C", &["start", "--json", ID]);
    assert_eq!(d["data"]["result"], "started", "{d}");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !seen.exists() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let text = fs::read_to_string(&seen).unwrap();
    let args = text.lines().next().unwrap();
    assert!(
        args.starts_with("run ") && args.ends_with(&format!("apps/{ID}/current")),
        "{text}"
    );
    assert!(!text.contains("held-by-the-front-end"), "{text}");
}

/// The picture of `icon --json` is the one that the menu shows: the file that `Icon=` of the entry names.
#[test]
fn the_icon_is_the_one_of_the_menu() {
    let l = Lab::new("icon");
    let few = "[desktop]\nwm_class = \"contract\"\n";
    l.install(&l.package_asking("1.0", 1, few));
    let entry = fs::read_dir(l.home.join(".local/share/applications"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap_or_default())
        .find(|t| t.contains(ID))
        .expect("a menu entry");
    let menu = PathBuf::from(entry.lines().find_map(|e| e.strip_prefix("Icon=")).unwrap());
    let icon = || {
        let d = l.doc("C", &["icon", "--json", ID]);
        assert_eq!(d["data"].as_object().unwrap().len(), 2, "{d}");
        let s = |k: &str| d["data"][k].as_str().unwrap().to_string();
        (s("type"), s("data"))
    };
    let initial = (
        "image/svg+xml".to_string(),
        base64(&fs::read(&menu).unwrap()),
    );
    assert_eq!(menu.extension().unwrap(), "svg");
    assert_eq!(icon(), initial);
    // An SVG on the disk is never what the front end gets.
    fs::write(&menu, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
    assert_eq!(icon(), initial);
    let link = menu.with_file_name("icon.png");
    let png = include_bytes!("../../panpak-icon/tests/data/ok-48-rgba.png");
    fs::write(&link, png).unwrap();
    assert_eq!(icon(), ("image/png".to_string(), base64(png)));
    // Not a picture, a header that announces one of enormous size, and a file that is too large: the initial each time.
    let mut huge = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    huge.extend([
        0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff, 8, 6, 0, 0, 0,
    ]);
    huge.extend([0; 4]);
    let mut large = b"\x89PNG\r\n\x1a\n".to_vec();
    large.resize(3 << 20, 0);
    for bad in [b"#!/bin/sh\n".to_vec(), huge, large] {
        fs::write(&link, &bad).unwrap();
        assert_eq!(icon(), initial);
    }
    // What the app takes on the disk is not counted: it could be more than a front end waits for.
    assert!(l.doc("C", &["inspect", "--json", ID])["data"]["app"]
        .get("bytes")
        .is_none());
    // An app that is not whole stays in the list, so it has a picture: the initial of its id, the C of "contract" as the one of its name.
    fs::remove_file(menu.with_file_name("current")).unwrap();
    assert_eq!(
        l.doc("C", &["list", "--json"])["data"]["apps"][0]["status"],
        "incomplete"
    );
    assert_eq!(icon(), initial);
    assert_eq!(
        l.doc("C", &["icon", "--json", "org.example.nothere"])["error"]["code"],
        "PANPAK-E2004"
    );
}

/// With `base64` of the system, not with the code under test.
fn base64(data: &[u8]) -> String {
    use std::io::Write;
    let mut c = Command::new("base64")
        .arg("-w0")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(data).unwrap();
    String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap()
}

#[test]
fn what_cannot_be_asked_is_an_error_in_a_document() {
    let l = Lab::new("errors");
    is_example("error-version", l.doc("C", &["list", "--json=2"]));
    is_example("error-option", l.doc("C", &["list", "--json", "--yes"]));
    is_example("error-no-document", l.doc("C", &["pack", "--json"]));
    // Without the option there is no document, and the text for people is where it was.
    let o = l.cli("C", &["inspect", "org.example.nothere"]);
    assert!(o.stdout.is_empty() && !o.stderr.is_empty() && !o.status.success());
}
