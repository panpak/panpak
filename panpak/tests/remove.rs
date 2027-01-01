// SPDX-License-Identifier: MIT OR Apache-2.0
// `panpak list` and `panpak remove`: what they take away, what they keep, what they refuse, and that
// a link put in place of any folder they touch never makes them delete anything outside.
#[path = "../../testsupport/skip.rs"]
mod skip;
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use std::{
    fs::{self, File},
    os::unix::{
        fs::{symlink, PermissionsExt},
        io::AsRawFd,
    },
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

fn work(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("remove-{name}-{}", std::process::id()));
    let _ = Command::new("chmod").args(["-R", "u+w"]).arg(&d).output();
    let _ = fs::remove_dir_all(&d);
    let _ = fs::remove_dir_all(runtime_of(&d));
    fs::create_dir_all(&d).unwrap();
    fs::create_dir_all(runtime_of(&d)).unwrap();
    fs::set_permissions(runtime_of(&d), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn cmd(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_panpak"));
    c.env(
        "DBUS_SESSION_BUS_ADDRESS",
        "unix:path=/nonexistent/panpak-test-no-bus",
    );
    c.args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_RUNTIME_DIR", runtime_of(home))
        .env_remove("PANPAK_SECRET_FILE")
        .env_remove("PANPAK_TEST_KILL_AT")
        // The store of each test holds the debug `panpak` that `install` puts there (about 100 MB): a link, not a copy (a debug build only).
        .env("PANPAK_TEST_LINK_STORE", "1")
        // The messages are in English whatever the language of the user who runs the tests.
        .env_remove("LANGUAGE")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null());
    c
}

fn cli(home: &Path, args: &[&str]) -> Output {
    cmd(home, args).output().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

struct Env {
    home: PathBuf,
    key: PathBuf,
    pubkey: String,
}

/// The scratch folder holds a copy of the `panpak` binary (`install` puts one in the store), which is about 100 MB in a debug
/// build: it is removed when the test ends, unless the test failed (then it stays for a look).
impl Drop for Env {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::process::Command::new("chmod")
                .args(["-R", "u+w"])
                .arg(&self.home)
                .output();
            let _ = std::fs::remove_dir_all(&self.home);
            let _ = std::fs::remove_dir_all(runtime_of(&self.home));
        }
    }
}

/// The `panpak` that `install` puts in the store of a test is the binary under test itself (a link), not a copy of 100 MB.
#[test]
fn the_store_of_a_test_holds_a_link_to_the_binary_not_a_copy() {
    use std::os::unix::fs::MetadataExt;
    let e = env("link-binary");
    e.install(A, "1", "a");
    let stored = e.store().join("bin/panpak");
    let me = Path::new(env!("CARGO_BIN_EXE_panpak"));
    assert_eq!(
        fs::metadata(&stored).unwrap().ino(),
        fs::metadata(me).unwrap().ino(),
        "{} is a copy",
        stored.display()
    );
}

fn env(name: &str) -> Env {
    let home = work(name);
    let key = home.join("secret.key");
    let o = cli(&home, &["keygen", "-o", key.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let pubkey = text(&o)
        .lines()
        .find_map(|l| l.strip_prefix("key:    "))
        .unwrap()
        .trim()
        .to_string();
    let stub = home.join("stub");
    fs::write(&stub, "#!/bin/sh\necho 1\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    let o = cli(
        &home,
        &[
            "install-runtime",
            stub.to_str().unwrap(),
            "--allow-unsigned",
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    Env { home, key, pubkey }
}

impl Env {
    /// Pack an app: same `body` gives the same tree root, so two apps can share a tree.
    fn pack(&self, id: &str, version: &str, body: &str) -> PathBuf {
        let tree = self.home.join(format!("tree-{id}-{version}"));
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(tree.join("bin/hello"), format!("#!/bin/sh\necho {body}\n")).unwrap();
        fs::set_permissions(tree.join("bin/hello"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            tree.join("panpak.toml"),
            format!("[app]\nid = \"{id}\"\nname = \"App {id}\"\nversion = \"{version}\"\nentry = \"bin/hello\"\n[release]\nrevision = {}\n[update]\nkey = \"{}\"\n", revision_of(version), self.pubkey),
        )
        .unwrap();
        let pkg = self.home.join(format!("{id}-{version}.src.panpak"));
        let stub = self.home.join("stub");
        let o = cli(
            &self.home,
            &[
                "pack",
                tree.to_str().unwrap(),
                "--stub",
                stub.to_str().unwrap(),
                "--secret-file",
                self.key.to_str().unwrap(),
                "-o",
                pkg.to_str().unwrap(),
            ],
        );
        assert!(o.status.success(), "{}", text(&o));
        pkg
    }

    fn install(&self, id: &str, version: &str, body: &str) -> String {
        let pkg = self.pack(id, version, body);
        let o = cli(
            &self.home,
            &[
                "install",
                "--yes",
                "--trust-first-key",
                pkg.to_str().unwrap(),
            ],
        );
        assert!(o.status.success(), "{}", text(&o));
        root_of(&pkg)
    }

    fn store(&self) -> PathBuf {
        self.home.join(".local/share/panpak")
    }
    fn launcher(&self, id: &str) -> PathBuf {
        self.home.join(".local/bin").join(id)
    }
    fn desktop(&self, id: &str) -> PathBuf {
        self.home
            .join(".local/share/applications")
            .join(format!("panpak.{id}.desktop"))
    }
    fn userdata(&self, id: &str) -> PathBuf {
        self.store().join("userdata").join(id)
    }
    fn cache(&self, id: &str) -> PathBuf {
        self.home.join(".cache/panpak").join(id)
    }
    fn remove(&self, args: &[&str]) -> Output {
        cli(&self.home, &[&["remove"], args].concat())
    }
    /// What an app leaves in the store once it has run: an unpacked tree and a farm, read-only like the real ones.
    fn fake_tree(&self, root: &str) {
        // `install` makes the real tree now (and its farm): nothing to fake.
        if self
            .store()
            .join("trees")
            .join(root)
            .join(".complete")
            .exists()
        {
            return;
        }
        let t = self.store().join("trees").join(root);
        fs::create_dir_all(t.join("bin/sub")).unwrap();
        fs::write(t.join("bin/sub/file"), "x").unwrap();
        fs::write(
            self.store().join("trees").join(format!("{root}.readonly")),
            "",
        )
        .unwrap();
        for p in ["bin/sub", "bin", ""] {
            fs::set_permissions(t.join(p), fs::Permissions::from_mode(0o555)).unwrap();
        }
        let f = self.store().join("farms").join(root);
        fs::create_dir_all(&f).unwrap();
        fs::write(f.join("lib"), "x").unwrap();
    }
    /// User data and cache with a file each, and the mark "in use".
    fn fake_data(&self, id: &str) {
        for d in [self.userdata(id).join(".local/share"), self.cache(id)] {
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("file"), "user data").unwrap();
        }
        fs::write(
            self.store().join("userdata").join(format!("{id}.in-use")),
            "",
        )
        .unwrap();
    }
    fn shared_tmp(&self, id: &str) {
        let d = panpak_core::stalelocks::app_runtime_dir(
            &runtime_of(&self.home),
            &panpak_core::space::Space::first(id).unwrap(),
        );
        fs::create_dir_all(d.join("tmp")).unwrap();
        fs::write(d.join("tmp/sock"), "").unwrap();
        // The folder for large temporary files of the view, outside the cache.
        let v = self.view_tmp(id);
        fs::create_dir_all(&v).unwrap();
        fs::write(v.join("big"), "x").unwrap();
    }
    fn view_tmp(&self, id: &str) -> PathBuf {
        self.cache(id).parent().unwrap().join(".tmp").join(id)
    }
}

/// The tree root of a package: the last 32 bytes of its footer, as hex.
fn root_of(pkg: &Path) -> String {
    let b = fs::read(pkg).unwrap();
    b[b.len() - 32..]
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// The file name of the record that `install` made for `id` at `version` (`<id>@<version>@<root>.rec`).
fn rec_of(e: &Env, id: &str, version: &str) -> String {
    let prefix = format!("{id}@{version}@");
    names(&e.store().join("packages"))
        .into_iter()
        .find(|n| n.starts_with(&prefix) && n.ends_with(".rec"))
        .unwrap_or_else(|| {
            panic!(
                "no record for {id} {version}: {:?}",
                names(&e.store().join("packages"))
            )
        })
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

const A: &str = "org.example.alpha";
const B: &str = "org.example.beta";

#[test]
fn remove_takes_the_entry_out_of_mimeapps_list_and_leaves_the_rest() {
    let e = env("mimeapps");
    let root = e.install(A, "1", "a");
    e.fake_tree(&root);
    let list = e.home.join(".config/mimeapps.list");
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    let mine = format!("panpak.{A}.desktop");
    fs::write(&list, format!("[Default Applications]\ntext/plain={mine};\nimage/png=eog.desktop;{mine};\n[Added Associations]\ntext/html=other.desktop;\n")).unwrap();
    let o = e.remove(&[A]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fs::read_to_string(&list).unwrap(), "[Default Applications]\nimage/png=eog.desktop;\n[Added Associations]\ntext/html=other.desktop;\n");
    assert!(!e.desktop(A).exists());
}

#[test]
fn remove_takes_the_app_away_and_keeps_the_data_and_a_reinstall_works() {
    let e = env("basic");
    let root = e.install(A, "1", "a");
    e.fake_tree(&root);
    e.fake_data(A);
    e.shared_tmp(A);
    // What a start moved aside after a partial removal of the folder for large temporary files, and the same name for another app.
    let tmp = e.view_tmp(A).parent().unwrap().to_path_buf();
    fs::create_dir_all(tmp.join(format!(".left-77-{A}/deep"))).unwrap();
    fs::write(tmp.join(format!(".left-77-{A}/deep/f")), "x").unwrap();
    fs::create_dir_all(tmp.join(".left-77-org.other.App")).unwrap();
    assert!(e.launcher(A).exists() && e.desktop(A).exists());
    let o = e.remove(&[A]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(!e.launcher(A).exists() && !e.desktop(A).exists(), "{t}");
    assert!(!e.store().join("apps").join(A).exists());
    assert!(
        names(&e.store().join("packages")).is_empty(),
        "{:?}",
        names(&e.store().join("packages"))
    );
    assert!(
        names(&e.store().join("trees")).is_empty() && names(&e.store().join("farms")).is_empty()
    );
    assert!(names(&e.store().join("removing")).is_empty());
    assert!(
        !panpak_core::stalelocks::app_runtime_dir(
            &runtime_of(&e.home),
            &panpak_core::space::Space::first(A).unwrap()
        )
        .exists(),
        "the shared /tmp is gone"
    );
    assert!(
        !e.view_tmp(A).exists(),
        "the temporary files of the view are gone"
    );
    assert!(
        !tmp.join(format!(".left-77-{A}")).exists(),
        "what was moved aside for them is gone"
    );
    assert!(
        tmp.join(".left-77-org.other.App").exists(),
        "what was moved aside for another app stays"
    );
    // The data stays, and the output says where and how much.
    assert!(e.userdata(A).join(".local/share/file").exists() && e.cache(A).join("file").exists());
    assert!(
        t.contains(e.userdata(A).to_str().unwrap()) && t.contains("panpak data clear"),
        "{t}"
    );
    // The runtime stays.
    assert!(e
        .store()
        .join(format!("runtimes/{}/panpak-stub", panpak_core::RUNTIME_ABI))
        .exists());
    // The same id installs again and finds its data.
    let again = e.install(A, "1", "a");
    assert_eq!(again, root);
    assert!(e.launcher(A).exists() && e.desktop(A).exists());
    assert!(e.userdata(A).join(".local/share/file").exists());
    assert!(text(&cli(&e.home, &["list"])).contains(A));
}

/// The shared `/tmp` and `/dev/shm` of an app in the view are in the system's `/dev/shm`, which these tests share with every program of
/// the user: an id of this test only.
#[test]
fn the_folders_of_the_app_in_the_system_shm_go_with_it() {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    const C: &str = "org.example.removeshm";
    // SAFETY: geteuid(2) cannot fail.
    let uid = unsafe { libc::geteuid() };
    let (mut made, mut kept) = (Vec::new(), Vec::new());
    for top in [format!("panpak-{uid}-tmp"), format!("panpak-{uid}")] {
        let top = PathBuf::from("/dev/shm").join(top);
        let _ = fs::DirBuilder::new().mode(0o700).create(&top);
        let Ok(m) = fs::symlink_metadata(&top) else {
            skip::skip(
                "the_folders_of_the_app_in_the_system_shm_go_with_it",
                "no /dev/shm",
            );
            return;
        };
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
            skip::skip(
                "the_folders_of_the_app_in_the_system_shm_go_with_it",
                &format!("{} is not a private folder of this user", top.display()),
            );
            return;
        }
        let d = top.join(C);
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/file"), "x").unwrap();
        made.push(d);
        // What a start moved aside after a partial removal goes too.
        let aside = top.join(format!(".left-1-{C}"));
        fs::create_dir_all(aside.join("sub")).unwrap();
        made.push(aside);
        // What was moved aside for another app stays, also for an id that starts with this one.
        for other in [
            format!(".left-1-{C}x"),
            ".left-1-org.example.other".to_string(),
        ] {
            let o = top.join(other);
            fs::create_dir_all(&o).unwrap();
            kept.push(o);
        }
    }
    let e = env("system-shm");
    e.install(C, "1", "c");
    let o = e.remove(&[C]);
    assert!(o.status.success(), "{}", text(&o));
    for d in &made {
        assert!(!d.exists(), "{} is left", d.display());
    }
    for d in &kept {
        assert!(d.exists(), "{} is removed", d.display());
        fs::remove_dir(d).unwrap();
    }
}

#[test]
fn a_running_copy_stops_the_removal_and_nothing_is_touched() {
    let e = env("alive");
    e.install(A, "1", "a");
    e.fake_data(A);
    let lock_dir = panpak_core::stalelocks::app_runtime_dir(
        &runtime_of(&e.home),
        &panpak_core::space::Space::first(A).unwrap(),
    );
    fs::create_dir_all(&lock_dir).unwrap();
    let lock = File::create(lock_dir.join("lock")).unwrap();
    // SAFETY: flock on a descriptor of this test.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
        0
    );
    for args in [&[A][..], &["--purge-data", "--yes", A][..]] {
        let o = e.remove(args);
        let t = text(&o);
        assert!(
            !o.status.success()
                && t.contains("PANPAK-E2002")
                && t.contains("is open. Close it and try again"),
            "{t}"
        );
    }
    assert!(
        e.launcher(A).exists()
            && e.desktop(A).exists()
            && e.store().join("apps").join(A).join("current").exists()
    );
    assert!(e.userdata(A).join(".local/share/file").exists());
    drop(lock);
    assert!(e.remove(&[A]).status.success());
}

#[test]
fn a_copy_of_an_older_runtime_stops_the_removal() {
    let e = env("alive-old");
    e.install(A, "1", "a");
    // Runtimes before the short folder name put the lock of the copies in a folder named by the id.
    let lock = panpak_core::stalelocks::old_copies_lock_path(
        &runtime_of(&e.home),
        &panpak_core::space::Space::first(A).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let lock = File::create(lock).unwrap();
    // SAFETY: flock on a descriptor of this test.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
        0
    );
    let o = e.remove(&[A]);
    let t = text(&o);
    assert!(
        !o.status.success()
            && t.contains("PANPAK-E2002")
            && t.contains("is open. Close it and try again"),
        "{t}"
    );
    assert!(e.launcher(A).exists() && e.store().join("apps").join(A).join("current").exists());
    drop(lock);
    assert!(e.remove(&[A]).status.success());
}

#[test]
fn purge_asks_and_without_an_answer_deletes_nothing() {
    let e = env("purge");
    e.install(A, "1", "a");
    e.fake_data(A);
    // No terminal and no --yes: refused, with the code, before anything is removed.
    let o = e.remove(&["--purge-data", A]);
    let t = text(&o);
    assert!(!o.status.success() && t.contains("PANPAK-E5004"), "{t}");
    assert!(
        e.launcher(A).exists()
            && e.userdata(A).join(".local/share/file").exists()
            && e.cache(A).join("file").exists()
    );
    // With --yes the data and the cache go, and the mark.
    let o = e.remove(&["--purge-data", "--yes", A]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!e.userdata(A).exists() && !e.cache(A).exists());
    assert!(!e
        .store()
        .join("userdata")
        .join(format!("{A}.in-use"))
        .exists());
    assert!(!e.launcher(A).exists());
}

/// A private home with a note and a table that a person saved, a link to their real home, an empty file, and what is of the app only.
fn fake_documents(e: &Env) -> PathBuf {
    e.fake_data(A);
    let home = e.userdata(A);
    fs::create_dir_all(home.join("Notes/old/.git")).unwrap();
    fs::create_dir_all(home.join("Empty/folder")).unwrap();
    for f in [
        "Notes/one.md",
        "Notes/old/two.ods",
        "Notes/old/.git/index",
        ".state",
    ] {
        fs::write(home.join(f), "x").unwrap();
    }
    fs::write(home.join("Empty/nothing"), "").unwrap();
    fs::create_dir_all(e.home.join("Pictures")).unwrap();
    fs::write(e.home.join("Pictures/mine.png"), "x").unwrap();
    std::os::unix::fs::symlink(e.home.join("Pictures"), home.join("Pictures")).unwrap();
    fs::create_dir_all(e.view_tmp(A)).unwrap();
    fs::write(e.view_tmp(A).join("big"), "x").unwrap();
    home
}

/// Every file and link below `dir`, by its path from there.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for n in names(dir) {
        let p = dir.join(&n);
        if fs::symlink_metadata(&p).unwrap().is_dir() {
            out.extend(files(&p).into_iter().map(|f| format!("{n}/{f}")));
        } else {
            out.push(n);
        }
    }
    out
}

const DOCUMENTS: [&str; 2] = ["Notes/old/two.ods", "Notes/one.md"];

#[test]
fn a_file_that_a_person_may_have_saved_stays_with_the_note_on_whose_it_is() {
    let e = env("documents");
    e.install(A, "1", "a");
    let home = fake_documents(&e);
    let o = e.remove(&["--purge-data", "--yes", A]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(
        t.contains("2 files that look like yours will stay here."),
        "{t}"
    );
    assert!(
        t.contains("2 files that look like yours are still here."),
        "{t}"
    );
    assert!(t.contains(home.to_str().unwrap()), "{t}");
    assert_eq!(files(&home), DOCUMENTS);
    assert_eq!(
        names(&home),
        ["Notes"],
        "a folder with nothing left in it goes"
    );
    assert!(!e.cache(A).exists() && e.home.join("Pictures/mine.png").exists());
    assert!(!e.view_tmp(A).exists());
    // What is left says the name of the app, which nothing else does now.
    let owner = fs::read_to_string(e.store().join("userdata/.owners").join(A)).unwrap();
    assert!(owner.contains(&format!("\nname=App {A}\n")), "{owner}");
    // They are found again without the app, and the way to delete everything says them.
    let t = text(&cli(&e.home, &["data", A]));
    assert!(t.contains(home.to_str().unwrap()), "{t}");
    let o = cli(&e.home, &["data", "clear", "--yes", A]);
    let t = text(&o);
    assert!(
        o.status.success() && t.contains("2 files that look like yours will be deleted too."),
        "{t}"
    );
    assert!(!home.exists() && !e.store().join("userdata/.owners").join(A).exists());
}

#[test]
fn a_removal_with_the_data_that_stops_anywhere_is_finished_with_the_data() {
    for at in ["moved", "app", "data", "cache", "finished"] {
        let e = env(&format!("purge-kill-{at}"));
        e.install(A, "1", "a");
        let home = fake_documents(&e);
        let o = cmd(&e.home, &["remove", "--purge-data", "--yes", A])
            .env("PANPAK_TEST_KILL_AT", at)
            .output()
            .unwrap();
        assert!(!o.status.success(), "{at}: the process was killed");
        assert_eq!(names(&e.store().join("removing")).len(), 1, "{at}");
        let o = cli(&e.home, &["list"]);
        assert!(o.status.success(), "{at}: {}", text(&o));
        assert!(
            text(&o).contains("finished an interrupted removal"),
            "{at}: {}",
            text(&o)
        );
        assert_eq!(files(&home), DOCUMENTS, "{at}");
        assert!(!e.cache(A).exists() && !e.view_tmp(A).exists(), "{at}");
        assert!(names(&e.store().join("removing")).is_empty(), "{at}");
        assert!(names(&e.store().join("packages")).is_empty(), "{at}");
        assert!(e.store().join("userdata/.owners").join(A).is_file(), "{at}");
    }
    // With no documents nothing is left to say something about.
    let e = env("purge-kill-bare");
    e.install(A, "1", "a");
    e.fake_data(A);
    let _ = cmd(&e.home, &["remove", "--purge-data", "--yes", A])
        .env("PANPAK_TEST_KILL_AT", "finished")
        .output();
    let t = text(&cli(&e.home, &["list"]));
    assert!(
        t.contains("finished an interrupted removal") && !t.contains("not certain"),
        "{t}"
    );
    // Without the choice, nothing of the data goes when the removal is finished.
    let e = env("keep-kill");
    e.install(A, "1", "a");
    let home = fake_documents(&e);
    let before = files(&home);
    let _ = cmd(&e.home, &["remove", A])
        .env("PANPAK_TEST_KILL_AT", "app")
        .output();
    cli(&e.home, &["list"]);
    assert!(files(&home) == before && e.cache(A).join("file").exists());
}

#[test]
fn more_documents_than_can_be_counted_are_said_without_a_number_and_stay() {
    let e = env("many-documents");
    e.install(A, "1", "a");
    e.fake_data(A);
    let many = e.userdata(A).join("Photos");
    fs::create_dir_all(&many).unwrap();
    for n in 0..5001 {
        fs::write(many.join(n.to_string()), "x").unwrap();
    }
    let t = text(&e.remove(&["--purge-data", "--yes", A]));
    assert!(
        t.contains("The files that look like yours will stay here."),
        "{t}"
    );
    // The size of the folder would be of what stays too: it is not said. The one of the cache, which goes whole, is.
    let line = |p: PathBuf| {
        let p = p.display().to_string();
        let l = t.lines().find(|l| l.trim_start().starts_with(&p));
        l.unwrap_or_else(|| panic!("{p}: {t}")).trim().to_string()
    };
    assert_eq!(line(e.userdata(A)), e.userdata(A).display().to_string());
    assert!(line(e.cache(A)).ends_with(')'), "{t}");
    assert_eq!(names(&many).len(), 5001);
    assert_eq!(names(&e.userdata(A)), ["Photos"]);
}

#[test]
fn another_disk_in_the_home_of_the_app_is_left_there_and_said() {
    let e = env("other-disk");
    e.install(A, "1", "a");
    let home = fake_documents(&e);
    let disk = home.join(".cache-of-the-app/disk");
    fs::create_dir_all(&disk).unwrap();
    // A disk in memory, which only this program and what it starts see.
    let script =
        "echo precious > \"$1/file\"; shift; \"$@\"; echo \"status $?\"; cat \"$DISK/file\"";
    let mut c = Command::new("/usr/bin/bwrap");
    for (k, v) in cmd(&e.home, &[]).get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    let o = c
        .env("DISK", &disk)
        .args(["--dev-bind", "/", "/", "--tmpfs"])
        .arg(&disk)
        .args(["/bin/sh", "-c", script, "sh"])
        .arg(&disk)
        .arg(env!("CARGO_BIN_EXE_panpak"))
        .args(["remove", "--purge-data", "--yes", A])
        .output()
        .unwrap();
    let t = text(&o);
    assert!(
        t.contains("on another file system, left in place") && t.contains("precious"),
        "{t}"
    );
    assert!(!t.contains("status 0"), "it is not complete: {t}");
    // The rest went as usual.
    assert!(!e.store().join("apps").join(A).exists() && !home.join(".state").exists());
    assert!(DOCUMENTS.iter().all(|d| home.join(d).exists()), "{t}");
}

#[test]
fn without_the_runtime_folder_nothing_is_deleted() {
    let e = env("no-runtime");
    e.install(A, "1", "a");
    let home = fake_documents(&e);
    let before = files(&home);
    for args in [
        &["remove", "--yes", A][..],
        &["remove", "--purge-data", "--yes", A],
    ] {
        let o = cmd(&e.home, args)
            .env_remove("XDG_RUNTIME_DIR")
            .output()
            .unwrap();
        let t = text(&o);
        assert!(
            !o.status.success() && t.contains("PANPAK-E2002") && t.contains("XDG_RUNTIME_DIR"),
            "{t}"
        );
        assert!(e.launcher(A).exists() && e.cache(A).join("file").exists());
        assert_eq!(files(&home), before);
    }
}

#[test]
fn the_data_of_an_app_that_is_gone_stay_half_deleted_until_they_are_asked_for_again() {
    let e = env("data-only-kill");
    e.install(A, "1", "a");
    let home = fake_documents(&e);
    assert!(e.remove(&["--yes", A]).status.success());
    let o = cmd(&e.home, &["remove", "--purge-data", "--yes", A])
        .env("PANPAK_TEST_KILL_AT", "data")
        .output()
        .unwrap();
    assert!(!o.status.success(), "the process was killed");
    // There is no app, so no journal: another command finishes nothing, and says nothing that is not true.
    let t = text(&cli(&e.home, &["list"]));
    assert!(!t.contains("finished an interrupted removal"), "{t}");
    assert!(e.cache(A).exists(), "the stop was not half way");
    let o = e.remove(&["--purge-data", "--yes", A]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!e.cache(A).exists());
    assert_eq!(files(&home), DOCUMENTS);
}

#[test]
fn a_start_between_the_two_looks_at_the_data_keeps_them() {
    let (e, home, before) = stopped_before_the_data("start-between");
    let o = cmd(&e.home, &["list"])
        .env("PANPAK_TEST_START_BETWEEN", "1")
        .output()
        .unwrap();
    assert!(
        text(&o).contains("the app was used again meanwhile"),
        "{}",
        text(&o)
    );
    assert!(files(&home) == before && e.cache(A).join("file").exists());
}

/// The app with documents, and its removal with the data stopped when the app was gone and the data were not.
fn stopped_before_the_data(name: &str) -> (Env, PathBuf, Vec<String>) {
    let e = env(name);
    e.install(A, "1", "a");
    let home = fake_documents(&e);
    let _ = cmd(&e.home, &["remove", "--purge-data", "--yes", A])
        .env("PANPAK_TEST_KILL_AT", "app")
        .output();
    let before = files(&home);
    assert!(before.contains(&".state".to_string()), "nothing went yet");
    (e, home, before)
}

#[test]
fn an_interrupted_removal_takes_nothing_from_an_app_that_came_back() {
    let (e, home, before) = stopped_before_the_data("purge-back");
    // An install finishes what was interrupted before anything else. Here it did not see it, as when something held the app in that moment.
    let (removing, aside) = (e.store().join("removing"), e.home.join("aside"));
    fs::rename(&removing, &aside).unwrap();
    let root = e.install(A, "1", "a");
    let _ = fs::remove_dir(&removing);
    fs::rename(&aside, &removing).unwrap();
    let o = cli(&e.home, &["list"]);
    let t = text(&o);
    assert!(
        t.contains("was used again meanwhile") && t.contains(&format!("--space {A} {A}")),
        "{t}"
    );
    assert_eq!(files(&home), before);
    assert!(e.cache(A).join("file").exists() && names(&removing).is_empty());
    // The same version has the same record and the same tree: they are of the app that is there now.
    assert!(e.store().join("packages").join(rec_of(&e, A, "1")).exists());
    assert!(e
        .store()
        .join("trees")
        .join(&root)
        .join(".complete")
        .exists());
    let o = cli(&e.home, &["verify", A]);
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn an_interrupted_removal_leaves_data_that_were_used_again_or_are_of_another_owner() {
    // A package file used them: its start leaves a mark.
    let (e, home, before) = stopped_before_the_data("purge-used");
    panpak_core::removal::data_are_used(&e.store(), A);
    let t = text(&cli(&e.home, &["list"]));
    assert!(t.contains("was used again meanwhile"), "{t}");
    assert!(files(&home) == before && names(&e.store().join("removing")).is_empty());

    // The note names another key, or cannot be read.
    for broken in [false, true] {
        let (e, home, before) = stopped_before_the_data(&format!("purge-owner-{broken}"));
        let entry = e
            .store()
            .join("removing")
            .join(&names(&e.store().join("removing"))[0]);
        if broken {
            fs::write(e.store().join("userdata/.owners").join(A), "x").unwrap();
        } else {
            let journal = fs::read_to_string(entry.join("journal")).unwrap();
            let other = journal.replace("owner ed25519:", "owner ed25519:00");
            assert_ne!(journal, other);
            fs::write(entry.join("journal"), other).unwrap();
        }
        // The folder of the app has its key too, and would write the note again.
        let _ = fs::remove_dir_all(entry.join("app"));
        let t = text(&cli(&e.home, &["list"]));
        assert!(t.contains("not certain whose it is"), "{t}");
        assert!(files(&home) == before && names(&e.store().join("removing")).is_empty());
    }
}

#[test]
fn an_interrupted_removal_does_not_outlive_an_install_and_a_removal_that_keeps_the_data() {
    use std::os::fd::AsRawFd;
    let (e, home, before) = stopped_before_the_data("purge-later");
    let removing = e.store().join("removing");
    // Another command holds what is left of it, during the install and during the next removal.
    let held = fs::File::open(removing.join(&names(&removing)[0])).unwrap();
    // SAFETY: flock on a descriptor that `held` owns.
    assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);
    e.install(A, "1", "a");
    let o = e.remove(&[A]);
    assert!(o.status.success() && files(&home) == before, "{}", text(&o));
    assert_eq!(names(&removing).len(), 1);
    drop(held);
    let t = text(&cli(&e.home, &["list"]));
    assert!(t.contains("was used again meanwhile"), "{t}");
    assert!(files(&home) == before && e.cache(A).join("file").exists());
    assert!(names(&removing).is_empty());
}

#[test]
fn an_interrupted_removal_waits_for_who_uses_the_app_and_says_once_what_it_cannot_delete() {
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
    let (e, home, before) = stopped_before_the_data("purge-busy");
    let lock = fs::File::create(e.store().join("locks").join(format!("{A}.lock"))).unwrap();
    // SAFETY: flock on a descriptor that `lock` owns.
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    cli(&e.home, &["list"]);
    assert!(files(&home) == before && names(&e.store().join("removing")).len() == 1);
    drop(lock);
    // A copy of the app, started from its file, uses them.
    let space = panpak_core::space::Space::first(A).unwrap();
    let copies = panpak_core::stalelocks::app_runtime_dir(&runtime_of(&e.home), &space);
    fs::create_dir_all(&copies).unwrap();
    let copy = fs::File::create(copies.join("lock")).unwrap();
    // SAFETY: flock on a descriptor that `copy` owns.
    assert_eq!(unsafe { libc::flock(copy.as_raw_fd(), libc::LOCK_SH) }, 0);
    cli(&e.home, &["list"]);
    assert!(files(&home) == before && names(&e.store().join("removing")).len() == 1);
    drop(copy);
    // Who only looks at what a collection would take finishes nothing.
    let o = cli(&e.home, &["gc", "--dry-run"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(files(&home) == before && names(&e.store().join("removing")).len() == 1);
    // A folder that the app closed even to its owner.
    let shut = home.join(".config/shut/in");
    fs::create_dir_all(&shut).unwrap();
    let shut = shut.parent().unwrap();
    fs::set_permissions(shut, fs::Permissions::from_mode(0o000)).unwrap();
    let said = |o: &Output| text(o).contains("shut");
    assert!(said(&cli(&e.home, &["list"])) && !said(&cli(&e.home, &["list"])));
    fs::set_permissions(shut, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(names(&e.store().join("removing")).is_empty());
    assert_eq!(files(&home), DOCUMENTS);
}

#[test]
fn a_shared_tree_stays_while_another_package_uses_it() {
    let e = env("shared");
    let ra = e.install(A, "1", "same");
    let rb = e.install(B, "1", "same");
    assert_eq!(ra, rb, "same files, same root");
    e.fake_tree(&ra);
    let o = e.remove(&[A]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        e.store().join("trees").join(&ra).exists() && e.store().join("farms").join(&ra).exists(),
        "B still uses it"
    );
    assert!(names(&e.store().join("packages")) == vec![rec_of(&e, B, "1")]);
    assert!(e.remove(&[B]).status.success());
    assert!(
        !e.store().join("trees").join(&ra).exists() && !e.store().join("farms").join(&ra).exists()
    );
}

#[test]
fn the_temporary_file_of_a_record_that_a_kill_left_goes_with_the_app() {
    let e = env("rectmp");
    e.install(A, "1", "a");
    let left = e
        .store()
        .join("packages")
        .join(format!("{}.tmp4242", rec_of(&e, A, "1")));
    fs::write(&left, "half a record").unwrap();
    let o = e.remove(&[A]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("unreadable"), "{}", text(&o));
    assert!(
        names(&e.store().join("packages")).is_empty(),
        "{:?}",
        names(&e.store().join("packages"))
    );
}

#[test]
fn an_id_that_is_a_prefix_of_another_does_not_take_its_packages() {
    let e = env("prefix");
    e.install("org.example.app", "1", "a");
    e.install("org.example.app-extra", "1", "b");
    let o = e.remove(&["org.example.app"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        names(&e.store().join("packages")),
        vec![rec_of(&e, "org.example.app-extra", "1")]
    );
    assert!(e
        .store()
        .join("apps/org.example.app-extra/current")
        .exists());
}

#[test]
fn old_versions_and_the_previous_link_go_with_the_app() {
    let e = env("versions");
    e.install(A, "1", "a");
    e.install(A, "2", "b");
    assert_eq!(names(&e.store().join("packages")).len(), 2);
    fs::write(
        e.store().join("apps").join(A).join("update.url"),
        "https://example.invalid/\n",
    )
    .unwrap();
    // `install` over the version 1 made it.
    assert!(e.store().join("apps").join(A).join("previous").exists());
    assert!(e.remove(&[A]).status.success());
    assert!(names(&e.store().join("packages")).is_empty());
    assert!(!e.store().join("apps").join(A).exists());
}

#[test]
fn incomplete_and_hand_cleaned_installs_are_finished_without_errors() {
    let e = env("incomplete");
    // Only the key pin is left: no current link, no launcher, no entry, no package.
    fs::create_dir_all(e.store().join("apps").join(A)).unwrap();
    fs::write(
        e.store().join("apps").join(A).join("trust"),
        "root=ed25519:x\n",
    )
    .unwrap();
    let t = text(&cli(&e.home, &["list"]));
    assert!(t.contains(A) && t.contains("incomplete"), "{t}");
    let o = e.remove(&[A]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!e.store().join("apps").join(A).exists());
    // An installed app whose launcher and entry were deleted by hand.
    e.install(B, "1", "b");
    fs::remove_file(e.launcher(B)).unwrap();
    fs::remove_file(e.desktop(B)).unwrap();
    let t = text(&cli(&e.home, &["list"]));
    assert!(t.contains("no launcher"), "{t}");
    let o = e.remove(&[B]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(names(&e.store().join("packages")).is_empty());
    // Only data left behind, and nothing says whose it is: listed as such, and not deleted by a command that asks nobody.
    e.fake_data("org.example.gamma");
    let t = text(&cli(&e.home, &["list"]));
    assert!(
        t.contains("org.example.gamma") && t.contains("data-only"),
        "{t}"
    );
    let o = e.remove(&["--purge-data", "--yes", "org.example.gamma"]);
    let t = text(&o);
    assert!(
        !o.status.success() && t.contains("PANPAK-E2013") && t.contains("--unknown-owner"),
        "{t}"
    );
    assert!(e.userdata("org.example.gamma").exists());
    // Nothing at all under an id is an error with a code.
    let o = e.remove(&["org.example.unknown"]);
    assert!(
        !o.status.success() && text(&o).contains("PANPAK-E2004"),
        "{}",
        text(&o)
    );
    let o = e.remove(&["../x"]);
    assert!(!o.status.success());
}

#[test]
fn a_foreign_launcher_and_entry_are_left_alone() {
    let e = env("foreign");
    e.install(A, "1", "a");
    fs::write(e.launcher(A), "#!/bin/sh\necho mine\n").unwrap();
    fs::write(e.desktop(A), "[Desktop Entry]\nName=mine\n").unwrap();
    let legacy = e
        .home
        .join(".local/share/applications")
        .join(format!("{A}.desktop"));
    fs::write(&legacy, "[Desktop Entry]\nName=other\n").unwrap();
    let o = e.remove(&[A]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(fs::read_to_string(e.launcher(A)).unwrap().contains("mine"));
    assert!(e.desktop(A).exists() && legacy.exists());
    assert!(t.contains("kept:"), "{t}");
    // An old entry that panpak wrote goes.
    e.install(B, "1", "b");
    let old = e
        .home
        .join(".local/share/applications")
        .join(format!("{B}.desktop"));
    fs::write(
        &old,
        format!("[Desktop Entry]\nType=Application\nName=old\nX-Panpak-App-Id={B}\n"),
    )
    .unwrap();
    assert!(e.remove(&[B]).status.success());
    assert!(!old.exists());
}

/// Put something precious outside, and make `at` a link to it.
fn plant(e: &Env, at: &Path) -> PathBuf {
    let outside = e.home.join(format!(
        "outside-{}",
        at.file_name().unwrap().to_string_lossy()
    ));
    fs::create_dir_all(outside.join("deep")).unwrap();
    fs::write(outside.join("precious"), "keep").unwrap();
    fs::write(outside.join("deep/precious"), "keep").unwrap();
    let _ = Command::new("chmod").args(["-R", "u+w"]).arg(at).output();
    let _ = fs::remove_dir_all(at);
    let _ = fs::remove_file(at);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    symlink(&outside, at).unwrap();
    outside
}

fn intact(outside: &Path) {
    assert_eq!(
        fs::read_to_string(outside.join("precious")).unwrap(),
        "keep"
    );
    assert_eq!(
        fs::read_to_string(outside.join("deep/precious")).unwrap(),
        "keep"
    );
}

/// One case: install, make `place` a link to a folder with precious files, remove with --purge-data; nothing outside may change.
fn a_link_in_place_of_the_folder_never_deletes_outside(
    label: &str,
    place: impl Fn(&Env) -> PathBuf,
) {
    let e = env(&format!("link-{}", label.replace(['/', '<', '>'], "_")));
    let root = e.install(A, "1", "a");
    e.fake_tree(&root);
    e.fake_data(A);
    e.shared_tmp(A);
    let at = place(&e);
    let outside = plant(&e, &at);
    let o = e.remove(&["--purge-data", "--yes", A]);
    let _ = o; // refused or finished: either way nothing outside may change
    intact(&outside);
    // A second pass and a list do not follow it either.
    let _ = e.remove(&["--purge-data", "--yes", A]);
    let _ = cli(&e.home, &["list"]);
    intact(&outside);
    assert!(fs::symlink_metadata(&at).is_ok() || !at.exists(), "{label}");
}

/// A test for each place that is made a link: they were the twelve rounds of one test, which took 140 s alone on one thread and set the length
/// of this whole file; now they run side by side. Same cases, same checks.
macro_rules! link_cases {
    ($($name:ident: $label:literal => |$e:ident| $place:expr;)*) => {
        $(
            #[test]
            fn $name() {
                a_link_in_place_of_the_folder_never_deletes_outside($label, |$e: &Env| $place);
            }
        )*
    };
}

link_cases! {
    a_link_in_place_of_apps_id_never_deletes_outside: "apps/<id>" => |e| e.store().join("apps").join(A);
    a_link_in_place_of_userdata_id_never_deletes_outside: "userdata/<id>" => |e| e.userdata(A);
    a_link_in_place_of_cache_id_never_deletes_outside: "cache/<id>" => |e| e.cache(A);
    a_link_in_place_of_trees_root_never_deletes_outside: "trees/<root>" => |e| e.store().join("trees").join(root_of(&e.home.join(format!("{A}-1.src.panpak"))));
    a_link_in_place_of_farms_root_never_deletes_outside: "farms/<root>" => |e| e.store().join("farms").join(root_of(&e.home.join(format!("{A}-1.src.panpak"))));
    a_link_in_place_of_packages_never_deletes_outside: "packages" => |e| e.store().join("packages");
    a_link_in_place_of_trees_never_deletes_outside: "trees" => |e| e.store().join("trees");
    a_link_in_place_of_userdata_never_deletes_outside: "userdata" => |e| e.store().join("userdata");
    a_link_in_place_of_run_panpak_id_never_deletes_outside: "run/panpak/<h>" => |e| panpak_core::stalelocks::app_runtime_dir(&runtime_of(&e.home), &panpak_core::space::Space::first(A).unwrap());
    a_link_in_place_of_run_panpak_never_deletes_outside: "run/panpak" => |e| runtime_of(&e.home).join("panpak");
    a_link_in_place_of_removing_never_deletes_outside: "removing" => |e| e.store().join("removing");
    a_link_in_place_of_dot_cache_panpak_never_deletes_outside: ".cache/panpak" => |e| e.home.join(".cache/panpak");
}

#[test]
fn links_inside_the_data_are_removed_and_not_followed() {
    let e = env("inner");
    e.install(A, "1", "a");
    e.fake_data(A);
    let outside = e.home.join("outside-inner");
    fs::create_dir_all(outside.join("deep")).unwrap();
    fs::write(outside.join("precious"), "keep").unwrap();
    fs::write(outside.join("deep/precious"), "keep").unwrap();
    symlink(&outside, e.userdata(A).join(".local/share/home")).unwrap();
    symlink(outside.join("precious"), e.cache(A).join("file-link")).unwrap();
    symlink("/etc", e.userdata(A).join(".config")).unwrap();
    let o = e.remove(&["--purge-data", "--yes", A]);
    assert!(o.status.success(), "{}", text(&o));
    intact(&outside);
    assert!(!e.userdata(A).exists() && !e.cache(A).exists());
    assert!(Path::new("/etc/passwd").exists());
}

#[test]
fn a_launcher_that_is_a_link_is_left_alone() {
    let e = env("launcher-link");
    e.install(A, "1", "a");
    let target = e.home.join("my-script");
    fs::write(&target, "#!/bin/sh\n# X-Panpak-App-Id: org.example.alpha\n").unwrap();
    fs::remove_file(e.launcher(A)).unwrap();
    symlink(&target, e.launcher(A)).unwrap();
    let o = e.remove(&[A]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(target.exists() && fs::symlink_metadata(e.launcher(A)).is_ok());
}

#[test]
fn a_removal_killed_after_the_move_is_finished_by_the_next_command() {
    for next in [&["list"][..], &["list", "--json"][..]] {
        let e = env(&format!("kill-{}", next.len()));
        let root = e.install(A, "1", "a");
        e.fake_tree(&root);
        let o = cmd(&e.home, &["remove", A])
            .env("PANPAK_TEST_KILL_AT", "moved")
            .output()
            .unwrap();
        assert!(!o.status.success(), "the process was killed");
        // Killed after the rename: the app is already out of apps/, the rest is waiting in removing/.
        assert!(!e.store().join("apps").join(A).exists());
        assert!(e.store().join("packages").join(rec_of(&e, A, "1")).exists());
        assert!(e.store().join("trees").join(&root).exists());
        assert_eq!(names(&e.store().join("removing")).len(), 1);
        // As when the removal was one of a panpak from before the file of the owner: the key is only in the folder that waits in removing/.
        let owner = e.store().join("userdata/.owners").join(A);
        let _ = fs::remove_file(&owner);
        let o = cli(&e.home, next);
        assert!(owner.is_file(), "the key of the app went with its folder");
        assert!(o.status.success(), "{}", text(&o));
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("finished an interrupted removal"),
            "{}",
            text(&o)
        );
        assert!(
            names(&e.store().join("packages")).is_empty()
                && names(&e.store().join("trees")).is_empty()
        );
        assert!(
            names(&e.store().join("farms")).is_empty()
                && names(&e.store().join("removing")).is_empty()
        );
    }
}

#[test]
fn a_removal_killed_before_the_move_leaves_the_app_installed() {
    let e = env("kill-early");
    let root = e.install(A, "1", "a");
    e.fake_tree(&root);
    let home = fake_documents(&e);
    let before = files(&home);
    let o = cmd(&e.home, &["remove", "--purge-data", "--yes", A])
        .env("PANPAK_TEST_KILL_AT", "journal")
        .output()
        .unwrap();
    assert!(!o.status.success());
    // The journal was not final and the app was not moved: the next command must not delete its packages.
    let o = cli(&e.home, &["list"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(e.store().join("apps").join(A).join("current").exists());
    assert!(e.store().join("packages").join(rec_of(&e, A, "1")).exists());
    assert!(e.store().join("trees").join(&root).exists());
    // Nor its data: who wants them away asks again.
    assert!(files(&home) == before && e.cache(A).join("file").exists());
    // And the app can be removed afterwards.
    assert!(e.remove(&[A]).status.success());
    assert!(names(&e.store().join("packages")).is_empty());
}

#[test]
fn a_reinstall_after_an_interrupted_removal_is_not_hit_by_it() {
    let e = env("kill-reinstall");
    e.install(A, "1", "a");
    let o = cmd(&e.home, &["remove", A])
        .env("PANPAK_TEST_KILL_AT", "moved")
        .output()
        .unwrap();
    assert!(!o.status.success());
    // `install` finishes the old removal first, then writes the new package.
    e.install(A, "1", "a");
    assert!(e.store().join("packages").join(rec_of(&e, A, "1")).exists());
    assert!(e.store().join("apps").join(A).join("current").exists());
    assert!(names(&e.store().join("removing")).is_empty());
}

#[test]
fn a_damaged_journal_deletes_nothing_it_names() {
    let e = env("bad-journal");
    e.install(A, "1", "a");
    let entry = e.store().join("removing").join("x.1");
    fs::create_dir_all(entry.join("app")).unwrap();
    fs::write(
        entry.join("journal"),
        format!("panpak-removal 1\napp {A}\npackage ../../secret.key\n"),
    )
    .unwrap();
    let o = cli(&e.home, &["list"]);
    assert!(o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("could not finish"),
        "{}",
        text(&o)
    );
    assert!(
        e.home.join("secret.key").exists()
            && e.store().join("packages").join(rec_of(&e, A, "1")).exists()
    );
}

#[test]
fn list_with_none_one_and_several_apps() {
    let e = env("list");
    let t = text(&cli(&e.home, &["list"]));
    assert!(t.contains("no apps installed"), "{t}");
    let none = text(&cli(&e.home, &["list", "--json"]));
    assert!(none.contains("\"apps\":[]"), "{none}");
    e.install(A, "1", "a");
    let t = text(&cli(&e.home, &["list"]));
    assert!(
        t.contains("ID")
            && t.contains(A)
            && t.contains("App org.example.alpha")
            && t.contains(" ok"),
        "{t}"
    );
    e.install(B, "2", "b");
    e.fake_data(B);
    let t = text(&cli(&e.home, &["list"]));
    assert!(t.contains(A) && t.contains(B), "{t}");
    let j = String::from_utf8(cli(&e.home, &["list", "--json"]).stdout).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&j).unwrap();
    let apps = doc["data"]["apps"].as_array().unwrap();
    assert_eq!(apps.len(), 2, "{j}");
    let of = |id: &str| apps.iter().find(|a| a["id"] == id).unwrap();
    assert_eq!(of(A)["status"], "ok");
    assert_eq!(of(B)["version"], "2");
    // Unknown arguments are refused with a code.
    let o = cli(&e.home, &["list", "--bogus"]);
    assert!(!o.status.success() && text(&o).contains("PANPAK-E5001"));
    let o = cli(&e.home, &["remove", "--bogus", A]);
    assert!(!o.status.success() && text(&o).contains("PANPAK-E5001"));
    let o = cli(&e.home, &["remove"]);
    assert!(!o.status.success() && text(&o).contains("PANPAK-E5002"));
}

#[test]
fn control_characters_in_a_name_do_not_reach_the_terminal() {
    let e = env("ctrl");
    let pkg = e.pack(A, "1", "a");
    // A name with an escape sequence cannot be packed; the list cleans what it prints anyway (unit test),
    // so here only check that the plain output has no escape byte.
    let o = cli(
        &e.home,
        &[
            "install",
            "--yes",
            "--trust-first-key",
            pkg.to_str().unwrap(),
        ],
    );
    assert!(o.status.success());
    assert!(!cli(&e.home, &["list"]).stdout.contains(&0x1b));
}

#[test]
fn a_data_folder_that_is_a_link_is_reported_and_left_for_the_user() {
    for which in ["userdata", "cache"] {
        let e = env(&format!("datalink-{which}"));
        e.install(A, "1", "a");
        e.fake_data(A);
        let at = if which == "userdata" {
            e.userdata(A)
        } else {
            e.cache(A)
        };
        let outside = plant(&e, &at);
        let o = e.remove(&["--purge-data", "--yes", A]);
        let t = text(&o);
        // The app itself is gone; the link is not followed and not removed, and the exit status says it is not complete.
        assert!(
            !o.status.success() && t.contains("PANPAK-E2003") && t.contains("not followed"),
            "{t}"
        );
        assert!(!e.launcher(A).exists() && !e.store().join("apps").join(A).exists());
        assert!(fs::symlink_metadata(&at).unwrap().file_type().is_symlink());
        intact(&outside);
    }
}

// --- the menu action "Uninstall" and `remove --ask`

/// Stand-ins for the tools of the desktop, which write their arguments to `<name>.args`. The number is the button that is pressed in a window (its word is printed, as the real
/// ones do), or a status with nothing printed: from 10 on it is the status plus 10.
fn fake_tools(home: &Path, tools: &[(&str, i32)]) -> PathBuf {
    let dir = home.join("fake-tools");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    for (name, press) in tools {
        let p = dir.join(name);
        let args = dir.join(format!("{name}.args"));
        let end = match (*name, *press) {
            (_, n) if n >= 10 => format!("exit {}", n - 10),
            ("zenity", n) => format!(
                "n=0; for a in \"$@\"; do case \"$a\" in --extra-button=*) [ $n = {n} ] && echo \"${{a#--extra-button=}}\"; n=$((n+1));; esac; done; exit 1"
            ),
            ("kdialog", n) => format!("echo choice-{n}"),
            _ => "exit 0".to_string(),
        };
        fs::write(
            &p,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n{end}\n",
                args.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir
}

/// The tests that need a stand-in tool need a build that reads `PANPAK_TEST_TOOLS_DIR` (the feature `test-fake-programs`, which
/// `cargo test` turns on through the dev-dependencies of this crate). Without it a real tool would run on the desktop of whoever runs them.
macro_rules! only_with_fake_tools {
    () => {
        assert!(
            panpak_core::hostprog::READS_FAKE_PROGRAMS,
            "this build does not read PANPAK_TEST_TOOLS_DIR (the feature test-fake-programs)"
        );
    };
}

#[test]
fn the_folder_of_the_files_that_stayed_opens_only_after_the_removal_and_is_never_a_link() {
    only_with_fake_tools!();
    let e = env("show-documents");
    let tools = fake_tools(&e.home, &[("xdg-open", 0)]);
    let opened = tools.join("xdg-open.args");
    let show = |ok: bool| {
        let _ = fs::remove_file(&opened);
        let o = cmd(&e.home, &["show-documents", "--json", A])
            .env("PANPAK_TEST_TOOLS_DIR", &tools)
            .output()
            .unwrap();
        let t = text(&o);
        assert_eq!(o.status.success(), ok, "{t}");
        // Who asks does not learn where it is. (The technical line of an error has the home as `~`.)
        assert!(!t.contains(e.home.to_str().unwrap()), "{t}");
        for _ in 0..if ok { 200 } else { 20 } {
            if fs::read_to_string(&opened).is_ok_and(|s| s.ends_with('\n')) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        fs::read_to_string(&opened).ok()
    };
    e.install(A, "1", "a");
    let home = fake_documents(&e);
    assert_eq!(show(false), None, "the app is installed");
    assert!(e.remove(&["--purge-data", "--yes", A]).status.success());
    assert_eq!(show(true), Some(format!("{}\n", home.display())));
    // While a copy is open, from its file, the folder is in use.
    let lock_dir = panpak_core::stalelocks::app_runtime_dir(
        &runtime_of(&e.home),
        &panpak_core::space::Space::first(A).unwrap(),
    );
    fs::create_dir_all(&lock_dir).unwrap();
    let lock = File::create(lock_dir.join("lock")).unwrap();
    // SAFETY: flock on a descriptor of this test.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
        0
    );
    assert_eq!(show(false), None, "a copy is open");
    drop(lock);
    // A link in its place, and data in two places: nobody knows which one is meant.
    let aside = e.home.join("aside");
    fs::rename(&home, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &home).unwrap();
    assert_eq!(show(false), None, "a link");
    fs::remove_file(&home).unwrap();
    fs::rename(&aside, &home).unwrap();
    let other = home.with_file_name(format!("{A}@00000000000000aa"));
    fs::create_dir_all(other.join("Notes")).unwrap();
    fs::write(other.join("Notes/x"), "x").unwrap();
    assert_eq!(show(false), None, "two places");
    let o = cli(&e.home, &["show-documents", "--json", A]);
    assert!(!text(&o).contains("00000000000000aa"), "{}", text(&o));
    fs::remove_dir_all(&other).unwrap();
    // Nothing that looks like a document.
    fs::remove_dir_all(home.join("Notes")).unwrap();
    fs::write(home.join(".state"), "x").unwrap();
    assert_eq!(show(false), None, "no documents");
}

fn ask(e: &Env, tools: &Path, id: &str) -> Output {
    ask_on("GNOME", e, tools, id)
}

/// A display of another host is taken as one that can be reached, so a window can be asked for.
fn ask_on(desktop: &str, e: &Env, tools: &Path, id: &str) -> Output {
    cmd(&e.home, &["remove", "--ask", id])
        .env("PANPAK_TEST_TOOLS_DIR", tools)
        .env("XDG_CURRENT_DESKTOP", desktop)
        .env("DISPLAY", "away:0")
        .output()
        .unwrap()
}

#[test]
fn the_entry_has_an_uninstall_action_that_runs_the_stable_panpak() {
    let e = env("action");
    e.install(A, "1", "a");
    let d = fs::read_to_string(e.desktop(A)).unwrap();
    // The action runs the copy of panpak in the store, never the binary that happened to run `install`.
    let exe = e.store().join("bin/panpak");
    let exe = exe.to_str().unwrap();
    assert!(exe != env!("CARGO_BIN_EXE_panpak") && Path::new(exe).is_file());
    assert!(d.contains("\nActions=Uninstall;\n"), "{d}");
    assert!(
        d.contains("\n[Desktop Action Uninstall]\nName=Uninstall\n"),
        "{d}"
    );
    assert!(
        d.contains("Name[it]=Disinstalla\n")
            && d.contains("Name[de]=")
            && d.contains("Name[fr]=")
            && d.contains("Name[es]="),
        "{d}"
    );
    assert!(
        d.contains(&format!("Exec=\"{exe}\" remove --ask {A}\n")),
        "{d}"
    );
    // The main group still comes first and carries the marker, so the entry is still recognised as ours.
    assert!(
        d.starts_with("[Desktop Entry]\n")
            && d.find("X-Panpak-App-Id=").unwrap() < d.find("[Desktop Action").unwrap(),
        "{d}"
    );
    assert!(e.remove(&[A]).status.success() && !e.desktop(A).exists());
}

#[test]
fn ask_without_a_dialog_tool_removes_nothing_and_says_the_command() {
    only_with_fake_tools!();
    let e = env("ask-none");
    e.install(A, "1", "a");
    e.fake_data(A);
    let tools = fake_tools(&e.home, &[]);
    let o = ask(&e, &tools, A);
    let t = text(&o);
    assert!(
        !o.status.success() && t.contains("PANPAK-E5004") && t.contains("remove "),
        "{t}"
    );
    assert!(
        e.launcher(A).exists()
            && e.desktop(A).exists()
            && e.userdata(A).join(".local/share/file").exists()
    );
    // With only a notification tool, the explanation goes there.
    let tools = fake_tools(&e.home, &[("notify-send", 0)]);
    let o = ask(&e, &tools, A);
    assert!(!o.status.success());
    let n = fs::read_to_string(tools.join("notify-send.args")).unwrap();
    assert!(
        n.contains("nothing was removed") && n.contains(&format!("remove {A}")),
        "{n}"
    );
    assert!(e.launcher(A).exists());
}

#[test]
fn ask_with_the_answer_no_removes_nothing() {
    only_with_fake_tools!();
    let e = env("ask-no");
    e.install(A, "1", "a");
    e.fake_data(A);
    let tools = fake_tools(&e.home, &[("zenity", 0), ("notify-send", 0)]);
    let o = ask(&e, &tools, A);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        e.launcher(A).exists()
            && e.desktop(A).exists()
            && e.store().join("apps").join(A).join("current").exists()
    );
    assert!(e.userdata(A).join(".local/share/file").exists());
    // The dialog tells in plain words what is removed and what stays; no command, no path, and no stray "?" (a new line is a new line).
    let q = fs::read_to_string(tools.join("zenity.args")).unwrap();
    assert!(
        q.contains("--question")
            && q.contains("--switch")
            && q.contains(&format!("Remove App {A}?")),
        "{q}"
    );
    assert!(
        q.contains("Your settings and data are kept (")
            && q.contains("If you install the app again, they are still there."),
        "{q}"
    );
    assert!(
        !q.contains("--purge-data")
            && !q.contains(e.userdata(A).to_str().unwrap())
            && !q.contains("terminal"),
        "{q}"
    );
    assert_eq!(
        q.matches('?').count(),
        1,
        "only the question mark of the question: {q}"
    );
    assert!(
        !tools.join("notify-send.args").exists(),
        "no notification for a refusal by the user"
    );
}

#[test]
fn ask_with_the_answer_yes_removes_the_app_keeps_the_data_and_notifies() {
    only_with_fake_tools!();
    let e = env("ask-yes");
    e.install(A, "1", "a");
    e.fake_data(A);
    let tools = fake_tools(&e.home, &[("zenity", 1), ("notify-send", 0)]);
    let o = ask(&e, &tools, A);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        !e.launcher(A).exists()
            && !e.desktop(A).exists()
            && !e.store().join("apps").join(A).exists()
    );
    assert!(
        e.userdata(A).join(".local/share/file").exists() && e.cache(A).join("file").exists(),
        "the data stays"
    );
    let n = fs::read_to_string(tools.join("notify-send.args")).unwrap();
    assert!(
        n.contains(&format!(
            "App {A} was removed. Your settings and data are kept."
        )),
        "{n}"
    );
    // Only the word of the button is a yes. A status is not, whatever it is: `kdialog` ends with 1 also when the desktop goes away under it.
    for (desktop, tool, other) in [("GNOME", "zenity", "kdialog"), ("KDE", "kdialog", "zenity")] {
        for (answer, stays) in [
            (0, true),
            (1, false),
            (2, true),
            (10, true),
            (11, true),
            (12, true),
        ] {
            let e = env(&format!("ask-{tool}-{answer}"));
            e.install(A, "1", "a");
            let tools = fake_tools(&e.home, &[(tool, answer), (other, 1)]);
            let o = ask_on(desktop, &e, &tools, A);
            assert!(
                o.status.success() && e.launcher(A).exists() == stays,
                "{tool} {answer}: {}",
                text(&o)
            );
            assert!(!tools.join(format!("{other}.args")).exists());
            let q = fs::read_to_string(tools.join(format!("{tool}.args"))).unwrap();
            let (cancel, remove) = (
                q.find("Cancel").unwrap(),
                q.rfind(&format!("Remove App {A}")),
            );
            assert!(cancel < remove.unwrap() || tool == "kdialog", "{q}");
            if tool == "kdialog" {
                assert!(
                    q.ends_with(&format!(
                        "choice-0\nCancel\nchoice-1\nRemove App {A}\n--default\nCancel\n"
                    )),
                    "{q}"
                );
            }
        }
    }
}

/// The words come from `po/it.po`, so this file has none of its own.
fn italian(id: &'static str) -> String {
    panpak_core::i18n::catalogs()
        .iter()
        .find(|c| c.name == "it")
        .and_then(|c| c.entries.iter().find(|e| e.0 == id))
        .map(|e| e.1.to_string())
        .expect("po/it.po has the message")
}

#[test]
fn the_dialog_and_the_notification_speak_the_language_of_the_system() {
    only_with_fake_tools!();
    use panpak_core::messages as m;
    let e = env("ask-it");
    e.install(A, "1", "a");
    e.fake_data(A);
    let tools = fake_tools(&e.home, &[("zenity", 1), ("notify-send", 0)]);
    let o = cmd(&e.home, &["remove", "--ask", A])
        .env("PANPAK_TEST_TOOLS_DIR", &tools)
        .env("XDG_CURRENT_DESKTOP", "GNOME")
        .env("DISPLAY", "away:0")
        .env("LC_ALL", "it_IT.UTF-8")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let q = fs::read_to_string(tools.join("zenity.args")).unwrap();
    let ask = italian(m::REMOVE_ASK).replace("{name}", &format!("App {A}"));
    assert!(
        q.contains(&ask)
            && q.contains(&italian(m::REMOVE_WHAT))
            && q.contains(&italian(m::REMOVE_OK_LABEL).replace("{name}", &format!("App {A}"))),
        "{q}"
    );
    assert!(
        !q.contains("Remove App") && !q.contains("are kept") && !q.contains("--purge-data"),
        "{q}"
    );
    assert_eq!(q.matches('?').count(), 1, "{q}");
    let n = fs::read_to_string(tools.join("notify-send.args")).unwrap();
    assert!(
        n.contains(&italian(m::REMOVED_TITLE))
            && n.contains(&italian(m::REMOVED_KEPT).replace("{name}", &format!("App {A}"))),
        "{n}"
    );
}

#[test]
fn ask_with_a_running_copy_or_a_wrong_id_removes_nothing_and_says_why() {
    only_with_fake_tools!();
    let e = env("ask-busy");
    e.install(A, "1", "a");
    let lock_dir = panpak_core::stalelocks::app_runtime_dir(
        &runtime_of(&e.home),
        &panpak_core::space::Space::first(A).unwrap(),
    );
    fs::create_dir_all(&lock_dir).unwrap();
    let lock = File::create(lock_dir.join("lock")).unwrap();
    // SAFETY: flock on a descriptor of this test.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
        0
    );
    let tools = fake_tools(&e.home, &[("zenity", 1), ("notify-send", 0)]);
    let o = ask(&e, &tools, A);
    assert!(
        !o.status.success() && text(&o).contains("PANPAK-E2002"),
        "{}",
        text(&o)
    );
    let n = fs::read_to_string(tools.join("notify-send.args")).unwrap();
    assert!(n.contains("is open. Close it and try again"), "{n}");
    assert!(e.launcher(A).exists());
    drop(lock);
    let o = ask(&e, &tools, "org.example.unknown");
    assert!(!o.status.success() && text(&o).contains("PANPAK-E2004"));
    let o = cli(&e.home, &["remove", "--ask", "--yes", A]);
    assert!(!o.status.success() && text(&o).contains("PANPAK-E5001"));
}

#[test]
fn remove_reports_version_and_space_and_a_second_run_has_nothing_to_do() {
    let e = env("report");
    e.install(A, "1.2", "a");
    e.fake_data(A);
    let o = e.remove(&[A]);
    assert!(o.status.success(), "{}", text(&o));
    let out = String::from_utf8_lossy(&o.stdout);
    let first = out.lines().next().unwrap();
    assert!(
        first.starts_with(&format!("removed {A} 1.2: freed ")),
        "{out}"
    );
    assert!(out.contains("kept (use `panpak data clear"), "{out}");
    assert!(
        out.contains("launcher ") && out.contains("desktop entry "),
        "{out}"
    );
    // The same command again: nothing to do, said plainly, with the code and a failing exit; no "removed" line.
    let o = e.remove(&[A]);
    let (so, se) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(
        !o.status.success()
            && se.contains("PANPAK-E2004")
            && se.contains(&format!("{A} is not installed: no app to remove")),
        "{so}{se}"
    );
    // The data of the removed app is still there, so the message says how to delete it.
    assert!(
        se.contains("settings and data") && se.contains("panpak data clear"),
        "{se}"
    );
    assert!(!so.contains("removed"), "{so}");
    // Without the data there is just nothing.
    let o = e.remove(&["--purge-data", "--yes", A]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .any(|l| l.starts_with(&format!("removed {A}: freed "))),
        "{}",
        text(&o)
    );
    let o = e.remove(&[A]);
    let se = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success()
            && se.contains("it was removed already, or never installed")
            && se.contains("panpak list"),
        "{se}"
    );
}

#[test]
fn freed_space_leaves_out_a_tree_that_another_app_uses() {
    let e = env("freed");
    let root = e.install(A, "1", "same");
    e.install(B, "1", "same");
    e.fake_tree(&root);
    let tree_len = |o: &Output| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .unwrap()
            .to_string()
    };
    let o = e.remove(&[A]);
    let first = tree_len(&o);
    assert!(
        o.status.success() && first.starts_with(&format!("removed {A} 1: freed ")),
        "{}",
        text(&o)
    );
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("stays (another package uses it)"),
        "{}",
        text(&o)
    );
    // B was the last user: its tree goes with it, so more is freed.
    let o = e.remove(&[B]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        !e.store().join("trees").join(&root).exists(),
        "the tree stays after the last app"
    );
}

#[test]
fn list_of_an_empty_store_says_how_to_install() {
    let e = env("list-empty");
    let t = text(&cli(&e.home, &["list"]));
    assert!(
        t.contains("no apps installed. Install one with `panpak install <file.panpak>`."),
        "{t}"
    );
    e.install(A, "1", "a");
    let t = String::from_utf8_lossy(&cli(&e.home, &["list"]).stdout).to_string();
    // The table, a blank line, then the explanation of the columns.
    let lines: Vec<&str> = t.lines().collect();
    assert!(
        lines[0].starts_with("ID")
            && lines[1].starts_with(A)
            && lines[2].is_empty()
            && lines[3].starts_with("APP is "),
        "{t}"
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
