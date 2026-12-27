// SPDX-License-Identifier: MIT OR Apache-2.0
// `panpak convert` with icons, end to end: an AppImage is built here (squashfs written by `backhand`), converted, installed, and
// what is installed is looked at. Includes hostile AppImages: links that lead out of the tree must make nothing land outside.
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use std::{
    fs,
    io::Cursor,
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

fn work(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("convert-icons-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let _ = fs::remove_dir_all(runtime_of(&d));
    fs::create_dir_all(&d).unwrap();
    fs::create_dir_all(runtime_of(&d)).unwrap();
    fs::set_permissions(runtime_of(&d), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn cli(home: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_panpak"));
    // A folder of tools that is a file: no program of the system is found.
    if home.join("no-tools").exists() {
        c.env("PANPAK_TEST_TOOLS_DIR", home.join("no-tools"));
    }
    c.env(
        "DBUS_SESSION_BUS_ADDRESS",
        "unix:path=/nonexistent/panpak-test-no-bus",
    )
    .args(args)
    .current_dir(home)
    .env("HOME", home)
    .env("LC_ALL", "C")
    .env_remove("LANGUAGE")
    .env("XDG_CONFIG_HOME", home.join(".config"))
    .env("XDG_CACHE_HOME", home.join(".cache"))
    .env("PANPAK_TEST_LINK_STORE", "1")
    .env("XDG_DATA_HOME", home.join(".local/share"))
    .env("XDG_RUNTIME_DIR", runtime_of(home))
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

fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../panpak-icon/tests/data")
            .join(name),
    )
    .unwrap()
}

const ID: &str = "org.example.converted";

struct Lab {
    home: PathBuf,
    key: PathBuf,
    stub: PathBuf,
}

/// The scratch folder holds a copy of the `panpak` binary (about 100 MB in a debug build): removed when the test ends, kept if it failed.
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
    let home = work(name);
    let key = home.join("secret.key");
    assert!(cli(&home, &["keygen", "-o", key.to_str().unwrap()])
        .status
        .success());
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
    Lab { home, key, stub }
}

enum Node<'a> {
    File(&'a str, Vec<u8>),
    Link(&'a str, &'a str),
}

/// An AppImage: some bytes of "runtime" and a squashfs with the given nodes (parents are made as needed).
fn appimage(mut nodes: Vec<Node>) -> Vec<u8> {
    // Every AppImage has an `AppRun` at its root, the start of a conversion (PANPAK-FORMAT.md §7.9): a test that does not give one gets a script
    // that runs `bin/app`.
    if !nodes
        .iter()
        .any(|n| matches!(n, Node::File("AppRun", _) | Node::Link("AppRun", _)))
    {
        nodes.push(Node::File(
            "AppRun",
            b"#!/bin/sh\nexec \"$APPDIR/bin/app\" \"$@\"\n".to_vec(),
        ));
    }
    appimage_without_apprun(nodes)
}

/// The AppImage of exactly `nodes`.
fn appimage_without_apprun(nodes: Vec<Node>) -> Vec<u8> {
    use backhand::{FilesystemWriter, NodeHeader};
    let h = NodeHeader::new(0o755, 0, 0, 0);
    let mut w = FilesystemWriter::default();
    for n in nodes {
        match n {
            Node::File(p, d) => {
                if let Some(parent) = Path::new(p).parent().filter(|p| !p.as_os_str().is_empty()) {
                    w.push_dir_all(parent, h).unwrap();
                }
                w.push_file(Cursor::new(d), p, h).unwrap();
            }
            Node::Link(p, target) => {
                if let Some(parent) = Path::new(p).parent().filter(|p| !p.as_os_str().is_empty()) {
                    w.push_dir_all(parent, h).unwrap();
                }
                w.push_symlink(target, p, h).unwrap();
            }
        }
    }
    // The runtime: the smallest ELF64 header whose table of section headers (none) ends at 4096, where the image starts (PANPAK-FORMAT.md
    // §7.9, "The image of the AppImage").
    let mut out = vec![0u8; 4096];
    out[0..4].copy_from_slice(b"\x7fELF");
    (out[4], out[5], out[6]) = (2, 1, 1);
    out[0x28..0x30].copy_from_slice(&4096u64.to_le_bytes());
    out[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
    let mut sq = Cursor::new(Vec::new());
    w.write(&mut sq).unwrap();
    out.extend_from_slice(&sq.into_inner());
    out
}

fn desktop_file() -> Vec<u8> {
    b"[Desktop Entry]\nType=Application\nName=Converted\nExec=app\nIcon=app\nStartupWMClass=Converted\n".to_vec()
}

impl Lab {
    fn convert(&self, image: &[u8], extra: &[&str]) -> (Output, PathBuf) {
        let src = self.home.join("app.AppImage");
        fs::write(&src, image).unwrap();
        let out = self.home.join("converted.panpak");
        let _ = fs::remove_file(&out);
        let mut args = vec![
            "convert",
            src.to_str().unwrap(),
            "--id",
            ID,
            "--stub",
            self.stub.to_str().unwrap(),
            "--secret-file",
            self.key.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ];
        // The test images have no X-AppImage-Version=: a version is given unless the test gives its own.
        if !extra.contains(&"--version") {
            args.extend_from_slice(&["--version", "1.0"]);
        }
        args.extend_from_slice(extra);
        (cli(&self.home, &args), out)
    }
    fn manifest(&self, pkg: &Path) -> String {
        let m = self.home.join("manifest.toml");
        let o = cli(
            &self.home,
            &["dump-manifest", pkg.to_str().unwrap(), m.to_str().unwrap()],
        );
        assert!(o.status.success(), "{}", text(&o));
        fs::read_to_string(m).unwrap()
    }
    fn install(&self, pkg: &Path) -> Output {
        cli(
            &self.home,
            &[
                "install",
                "--yes",
                "--trust-first-key",
                pkg.to_str().unwrap(),
            ],
        )
    }
    fn icon(&self, side: u32) -> PathBuf {
        self.home.join(format!(
            ".local/share/icons/hicolor/{side}x{side}/apps/panpak.{ID}.png"
        ))
    }
    fn entry(&self) -> String {
        fs::read_to_string(
            self.home
                .join(format!(".local/share/applications/panpak.{ID}.desktop")),
        )
        .unwrap()
    }
    fn icons_installed(&self) -> Vec<u32> {
        (1..=1024).filter(|s| self.icon(*s).exists()).collect()
    }
}

/// The layout of a real AppImage (Audacity): the files are in `share/`, `usr` is a link to `.`, and `.DirIcon` and the root
/// icon are links.
fn real_layout() -> Vec<Node<'static>> {
    vec![
        Node::File(
            "AppRun",
            b"#!/bin/sh\nexec \"$APPDIR/bin/app\" \"$@\"\n".to_vec(),
        ),
        Node::File("app.desktop", desktop_file()),
        Node::File("bin/app", b"#!/bin/sh\nexit 0\n".to_vec()),
        Node::Link("usr", "."),
        Node::File(
            "share/icons/hicolor/256x256/apps/app.png",
            fixture("ok-256-rgba.png"),
        ),
        Node::File(
            "share/icons/hicolor/32x32/apps/app.png",
            fixture("bad-text.png"),
        ),
        Node::File(
            "share/icons/hicolor/16x16/apps/app.png",
            fixture("ok-16-rgba.png"),
        ),
        Node::Link("app.png", "share/icons/hicolor/256x256/apps/app.png"),
        Node::Link(".DirIcon", "app.png"),
    ]
}

#[test]
fn an_appimage_with_usr_linked_to_dot_gets_its_icons_cleaned_in_the_package() {
    let l = lab("usr-dot");
    let (o, pkg) = l.convert(&appimage(real_layout()), &[]);
    assert!(o.status.success(), "{}", text(&o));
    let t = text(&o);
    // The text chunk of the 32 icon is removed and said; two other sources have the size of the first (256).
    assert!(
        t.contains(
            "panpak pack: icon usr/share/icons/hicolor/32x32/apps/app.png: removed the chunks tEXt"
        ),
        "{t}"
    );
    assert!(
        t.contains("\nIcon: the PNG of the app, 256 pixels.\n"),
        "{t}"
    );
    // The signed manifest points only into `.panpak/icons`, the largest first.
    let m = l.manifest(&pkg);
    assert!(
        m.contains("\".panpak/icons/256.png\", \".panpak/icons/32.png\", \".panpak/icons/16.png\""),
        "{m}"
    );
    assert!(!m.contains("share/icons"), "{m}");
    // Converting again gives the same package. It is asked before the install: once the app is installed a conversion follows it (the revision
    // after the installed one), which is a different package on purpose.
    let first = fs::read(&pkg).unwrap();
    let (o, pkg2) = l.convert(&appimage(real_layout()), &[]);
    assert!(o.status.success());
    assert_eq!(
        first,
        fs::read(pkg2).unwrap(),
        "the same AppImage always gives the same package"
    );
    let o = l.install(&pkg);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        l.icons_installed(),
        Vec::<u32>::new(),
        "nothing is copied to the user's hicolor"
    );
    // The entry names the stable link `<store>/apps/<id>/icon.png`, which points at the largest icon of the tree (256); the 32-pixel icon of the tree is the cleaned one.
    let icon = l
        .entry()
        .lines()
        .find_map(|x| x.strip_prefix("Icon=").map(PathBuf::from))
        .unwrap();
    assert_eq!(
        icon,
        l.home
            .join(".local/share/panpak/apps")
            .join(ID)
            .join("icon.png"),
        "{}",
        icon.display()
    );
    assert_eq!(fs::read(&icon).unwrap(), fixture("ok-256-rgba.png"));
    let tree_file = fs::canonicalize(&icon).unwrap();
    assert!(
        tree_file.starts_with(fs::canonicalize(l.home.join(".local/share/panpak/trees")).unwrap()),
        "{}",
        tree_file.display()
    );
    let cleaned = fs::read(tree_file.with_file_name("32.png")).unwrap();
    assert_ne!(cleaned, fixture("bad-text.png"));
    assert!(!cleaned.windows(4).any(|w| w == b"tEXt"));
    // Converting once more, with the app installed, makes the release after the installed one.
    let (o, pkg3) = l.convert(&appimage(real_layout()), &[]);
    assert!(o.status.success(), "{}", text(&o));
    let m = l.manifest(&pkg3);
    assert!(
        m.contains("revision = 2") && !m.contains("revision = 1"),
        "{m}"
    );
    let o = l.install(&pkg3);
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn a_usr_link_to_a_folder_outside_the_tree_is_never_written_through_or_read() {
    let l = lab("usr-outside");
    let outside = l.home.join("outside");
    fs::create_dir_all(outside.join("share/icons/hicolor/48x48/apps")).unwrap();
    fs::write(
        outside.join("share/icons/hicolor/48x48/apps/app.png"),
        fixture("ok-48-rgba.png"),
    )
    .unwrap();
    fs::write(outside.join("victim"), "keep").unwrap();
    let snapshot = |d: &Path| {
        let mut v = Vec::new();
        let mut stack = vec![d.to_path_buf()];
        while let Some(p) = stack.pop() {
            for e in fs::read_dir(&p).unwrap().flatten() {
                v.push((
                    e.path(),
                    fs::metadata(e.path()).map(|m| m.len()).unwrap_or(0),
                ));
                if e.file_type().unwrap().is_dir() {
                    stack.push(e.path());
                }
            }
        }
        v.sort();
        v
    };
    let before = snapshot(&outside);
    let abs = outside.to_str().unwrap().to_string();
    let image = appimage(vec![
        Node::File("app.desktop", desktop_file()),
        Node::File("bin/app", b"#!/bin/sh\nexit 0\n".to_vec()),
        Node::Link("usr", &abs),
        // The icon is only reachable through the link; `.DirIcon` and a `panpak.toml` point out as well.
        Node::Link(
            ".DirIcon",
            &format!("{abs}/share/icons/hicolor/48x48/apps/app.png"),
        ),
        Node::Link("panpak.toml", &format!("{abs}/victim")),
    ]);
    let (o, pkg) = l.convert(&image, &[]);
    assert!(o.status.success(), "{}", text(&o));
    let t = text(&o);
    // The links that lead out are not taken at all, and the conversion says so.
    assert!(
        t.contains("3 symbolic link(s) point outside the AppImage and were not taken"),
        "{t}"
    );
    assert!(
        t.contains("Icon: the app has none, so it gets one with its initial."),
        "{t}"
    );
    assert_eq!(
        snapshot(&outside),
        before,
        "a file was written outside the tree"
    );
    assert_eq!(fs::read_to_string(outside.join("victim")).unwrap(), "keep");
    // The package has no icon, and the app gets the one with its initial.
    assert!(!l.manifest(&pkg).contains("icons"), "{}", l.manifest(&pkg));
    assert!(l.install(&pkg).status.success());
    assert!(l.icons_installed().is_empty());
    assert!(l.entry().contains(&format!("/apps/{ID}/icon.svg\n")));
}

/// Cura's entry says `Icon=cura-icon.png`: the name of the file, not of the icon. The same for an SVG, which needs the image library of the system.
#[test]
fn an_entry_that_names_the_file_of_its_icon_gets_that_icon() {
    let l = lab("icon-file-name");
    let svg =
        b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 4'><path d='M0 0H8V4H0Z'/></svg>";
    let png = fixture("ok-48-rgba.png");
    let hicolor = "usr/share/icons/hicolor/48x48/apps/app.png";
    for (named, file, data, side) in [
        ("app.png", hicolor, png, 48),
        ("app.svg", "app.svg", svg.to_vec(), 512),
    ] {
        let (o, pkg) = l.convert(&with_icon(named, file, data), &[]);
        let t = text(&o);
        assert!(o.status.success(), "{t}");
        let icon = format!("icons = [\".panpak/icons/{side}.png\"]");
        assert!(l.manifest(&pkg).contains(&icon), "{named}: {t}");
    }
}

/// Without Python the conversion goes on with a smaller PNG of the app, or with none, and names the package.
#[test]
fn without_what_draws_the_next_icon_is_used_and_the_package_is_named() {
    let l = lab("icon-no-python");
    fs::write(l.home.join("no-tools"), "").unwrap();
    let svg =
        b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><path d='M0 0H8V8Z'/></svg>";
    let small = "usr/share/icons/hicolor/48x48/apps/app.png";
    for (png, icon) in [
        (true, "the PNG icon of the app"),
        (false, "an icon with its initial"),
    ] {
        let mut nodes = vec![
            Node::File("app.desktop", desktop_file()),
            Node::File("bin/app", b"#!/bin/sh\nexit 0\n".to_vec()),
            Node::File("app.svg", svg.to_vec()),
        ];
        if png {
            nodes.push(Node::File(small, fixture("ok-48-rgba.png")));
        }
        let (o, pkg) = l.convert(&appimage(nodes), &[]);
        let t = text(&o);
        assert!(o.status.success(), "{t}");
        let said =
            format!("needs the package python3. Install it and try again. In its place: {icon}.");
        assert!(t.contains(&said), "{t}");
        assert_eq!(l.manifest(&pkg).contains("/48.png"), png, "{t}");
    }
}

/// An AppImage can have as many links as it likes to one large or slow picture: a few are tried.
#[test]
fn many_links_to_one_bad_picture_cost_a_few_tries() {
    let l = lab("icon-many-links");
    // The first is taken for an SVG and fails when it is drawn; the second is seen to be no picture as soon as it is read.
    for (data, said, times) in [
        ("<svg", "could not be prepared", 3),
        ("no picture", "neither a PNG nor an SVG", 63),
    ] {
        let mut nodes = vec![
            Node::File("app.desktop", desktop_file()),
            Node::File("bin/app", b"#!/bin/sh\nexit 0\n".to_vec()),
            Node::File("bad.svg", data.into()),
        ];
        let names: Vec<String> = (0..300)
            .map(|n| format!("usr/share/icons/hicolor/{n}/apps/app.svg"))
            .collect();
        nodes.extend(
            names
                .iter()
                .map(|n| Node::Link(n, "../../../../../../bad.svg")),
        );
        let (o, pkg) = l.convert(&appimage(nodes), &[]);
        let t = text(&o);
        assert!(
            o.status.success() && !l.manifest(&pkg).contains("icons"),
            "{t}"
        );
        assert_eq!(t.matches(said).count(), times, "{t}");
    }
}

fn with_icon(named: &str, file: &str, data: Vec<u8>) -> Vec<u8> {
    let entry = String::from_utf8(desktop_file()).unwrap();
    let entry = entry.replace("Icon=app", &format!("Icon={named}"));
    appimage(vec![
        Node::File("app.desktop", entry.into()),
        Node::File("bin/app", b"#!/bin/sh\nexit 0\n".to_vec()),
        Node::File(file, data),
    ])
}

#[test]
fn a_bin_link_to_a_folder_outside_the_tree_is_not_taken_and_the_wrapper_is_never_written_through_it(
) {
    let l = lab("bin-outside");
    let outside = l.home.join("outside-bin");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("app"), "#!/bin/sh\nexit 0\n").unwrap();
    let abs = outside.to_str().unwrap().to_string();
    // The start is the AppRun script (so convert writes a wrapper in `bin/`), and `bin` leads out of the tree: the link is not taken, and the
    // wrapper goes into a folder `bin` of the tree.
    let image = appimage(vec![
        Node::File("app.desktop", desktop_file()),
        Node::Link("bin", &abs),
    ]);
    let (o, pkg) = l.convert(&image, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("1 symbolic link(s) point outside the AppImage and were not taken"),
        "{}",
        text(&o)
    );
    assert!(
        l.manifest(&pkg).contains("entry = \"bin/.panpak-run\""),
        "{}",
        l.manifest(&pkg)
    );
    let names: Vec<_> = fs::read_dir(&outside)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["app"],
        "a file was written outside the tree: {names:?}"
    );
}

#[test]
fn an_appimage_with_a_dot_panpak_folder_is_refused() {
    let l = lab("reserved");
    let mut nodes = real_layout();
    nodes.push(Node::File(
        ".panpak/icons/48.png",
        fixture("ok-48-rgba.png"),
    ));
    let (o, _) = l.convert(&appimage(nodes), &[]);
    assert!(
        !o.status.success() && text(&o).contains("reserved"),
        "{}",
        text(&o)
    );
}

#[test]
fn the_icon_option_replaces_what_the_appimage_has_and_is_read_from_outside_the_tree() {
    let l = lab("icon-option");
    let mine = l.home.join("mine.png");
    fs::write(&mine, fixture("bad-icc.png")).unwrap();
    let (o, pkg) = l.convert(
        &appimage(real_layout()),
        &["--icon", mine.to_str().unwrap()],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("removed the chunks iCCP"), "{}", text(&o));
    assert!(
        l.manifest(&pkg)
            .contains("icons = [\".panpak/icons/32.png\"]"),
        "{}",
        l.manifest(&pkg)
    );
    assert!(l.install(&pkg).status.success());
    let icon = l
        .entry()
        .lines()
        .find_map(|x| x.strip_prefix("Icon=").map(PathBuf::from))
        .unwrap();
    assert_eq!(
        icon,
        l.home
            .join(".local/share/panpak/apps")
            .join(ID)
            .join("icon.png"),
        "the entry names the stable link: {}",
        l.entry()
    );
    assert_eq!(
        fs::canonicalize(&icon).unwrap().file_name().unwrap(),
        "32.png",
        "it reaches the 32-pixel icon of the tree"
    );
    assert!(l.icons_installed().is_empty());
    // A file given with --icon that is not a picture leaves the icon of the app; one that is not there stops the conversion.
    fs::write(&mine, "no picture").unwrap();
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--icon", mine.to_str().unwrap()],
    );
    assert!(
        o.status.success() && text(&o).contains("Icon: the PNG of the app, 256 pixels."),
        "{}",
        text(&o)
    );
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--icon", l.home.join("missing.png").to_str().unwrap()],
    );
    assert!(!o.status.success());
}

#[test]
fn the_permissions_option_declares_what_the_converter_gives_the_app_and_reads_nothing_else() {
    let l = lab("perms-option");
    let file = l.home.join("perms.toml");
    fs::write(&file, "[permissions]\nx11 = true\nnetwork = true\naudio = true\n[[permissions.xdg_dirs]]\nname = \"pictures\"\naccess = \"rw\"\n").unwrap();
    let (o, pkg) = l.convert(
        &appimage(real_layout()),
        &["--permissions", file.to_str().unwrap()],
    );
    assert!(o.status.success(), "{}", text(&o));
    let m = l.manifest(&pkg);
    assert!(
        m.contains("network = true")
            && m.contains("audio = true")
            && m.contains("name = \"pictures\""),
        "{m}"
    );
    // The file replaces the default permissions of a converted app: the personal folders that it does not name are not given.
    assert!(
        !m.contains("name = \"music\"") && !m.contains("printing"),
        "{m}"
    );
    // Without the option the manifest has the default permissions (PANPAK-FORMAT.md §7.9): the five personal folders, the internet, sound,
    // notifications, printing and X11, with Wayland first for Qt and SDL.
    let (o, plain) = l.convert(&appimage(real_layout()), &[]);
    assert!(o.status.success(), "{}", text(&o));
    let m = l.manifest(&plain);
    for want in [
        "network = true",
        "audio = true",
        "notifications = true",
        "printing = true",
        "name = \"documents\"",
        "name = \"pictures\"",
        "name = \"music\"",
        "name = \"videos\"",
        "name = \"download\"",
    ] {
        assert!(m.contains(want), "{want} missing:\n{m}");
    }
    assert!(
        !m.contains("home_paths") && !m.contains("inner_sandbox"),
        "{m}"
    );
    assert!(
        m.contains(
            "[launch.env]\nQT_QPA_PLATFORM = \"wayland;xcb\"\nSDL_VIDEODRIVER = \"wayland,x11\"\n"
        ),
        "{m}"
    );
    // Exactly these, and nothing else under [permissions].
    let block: Vec<&str> = m
        .lines()
        .skip_while(|l| *l != "[permissions]")
        .take_while(|l| {
            !l.starts_with('[') || l.starts_with("[permissions]") || l.starts_with("[[permissions.")
        })
        .filter(|l| !l.is_empty())
        .collect();
    let mut want = vec![
        "[permissions]",
        "x11 = true",
        "network = true",
        "audio = true",
        "notifications = true",
        "printing = true",
    ];
    for d in ["documents", "pictures", "music", "videos", "download"] {
        want.push("[[permissions.xdg_dirs]]");
        want.push(Box::leak(format!("name = \"{d}\"").into_boxed_str()));
        want.push("access = \"rw\"");
    }
    assert_eq!(block, want, "{m}");
    // Another section in the file is not read: a converter gives permissions, not another table of the manifest.
    fs::write(
        &file,
        "[permissions]\nnetwork = true\n[update]\nurl = \"https://e.org/x\"\n",
    )
    .unwrap();
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--permissions", file.to_str().unwrap()],
    );
    assert!(
        !o.status.success() && text(&o).contains("only [permissions] tables and [launch.env]"),
        "{}",
        text(&o)
    );
    // The environment of the launch is read (`[launch.env]`), the start arguments are not.
    fs::write(&file, "[permissions]\nnetwork = true\n[launch.env]\nQT_QPA_PLATFORMTHEME = \"xdgdesktopportal\"\n").unwrap();
    let (o, pkg) = l.convert(
        &appimage(real_layout()),
        &["--permissions", file.to_str().unwrap()],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&pkg)
            .contains("QT_QPA_PLATFORMTHEME = \"xdgdesktopportal\""),
        "{}",
        l.manifest(&pkg)
    );
    fs::write(
        &file,
        "[permissions]\nnetwork = true\n[launch]\nargs = [\"--x\"]\n",
    )
    .unwrap();
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--permissions", file.to_str().unwrap()],
    );
    assert!(
        !o.status.success() && text(&o).contains("not start arguments"),
        "{}",
        text(&o)
    );
    // A permission that `pack` refuses is refused, and so is a file that is not there.
    fs::write(&file, "[permissions]\nnetwork = \"yes\"\n").unwrap();
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--permissions", file.to_str().unwrap()],
    );
    assert!(!o.status.success());
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &[
            "--permissions",
            l.home.join("missing.toml").to_str().unwrap(),
        ],
    );
    assert!(!o.status.success());
}

#[test]
fn the_level_option_takes_a_zstd_level_from_1_to_22_and_refuses_other_words() {
    let l = lab("level-option");
    for level in ["1", "19", "22"] {
        let (o, pkg) = l.convert(&appimage(real_layout()), &["--level", level]);
        assert!(o.status.success(), "{level}: {}", text(&o));
        assert!(
            l.manifest(&pkg).contains("compression = \"zstd\""),
            "level {level}"
        );
    }
    for bad in ["0", "23", "fast", "-1"] {
        let (o, _) = l.convert(&appimage(real_layout()), &["--level", bad]);
        assert!(
            !o.status.success() && text(&o).contains("--level must be a number from 1 to 22"),
            "{bad}: {}",
            text(&o)
        );
    }
}

#[test]
fn the_wm_class_option_sets_the_window_class_that_the_desktop_groups_by() {
    let l = lab("wm-class-option");
    // Without the option the class is the one of the desktop file of the AppImage, if it has one.
    let (o, plain) = l.convert(&appimage(real_layout()), &[]);
    assert!(o.status.success(), "{}", text(&o));
    let before = l.manifest(&plain);
    // With it, the class that the converter gives is the one in the manifest, whatever the desktop file says.
    let (o, pkg) = l.convert(
        &appimage(real_layout()),
        &["--wm-class", "org.example.Window"],
    );
    assert!(o.status.success(), "{}", text(&o));
    let m = l.manifest(&pkg);
    assert!(
        m.contains("wm_class = \"org.example.Window\""),
        "{m}\n(without the option:)\n{before}"
    );
    // A class that is not a plain window class is refused.
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--wm-class", "bad class\nwith lines"],
    );
    assert!(
        !o.status.success() && text(&o).contains("not a plain window class"),
        "{}",
        text(&o)
    );
}

#[test]
fn inspect_says_in_one_line_when_a_script_of_a_converted_app_sets_the_library_path() {
    let l = lab("inspect-script");
    let script = b"#!/bin/sh\nHERE=$(dirname \"$(readlink -f \"$0\")\")\nexport LD_LIBRARY_PATH=\"$HERE/lib\":$LD_LIBRARY_PATH\nexec \"$HERE/app\" \"$@\"\n".to_vec();
    let quiet = b"#!/bin/sh\n# export LD_LIBRARY_PATH=$HERE/lib\nexec true\n".to_vec();
    let inspect = |pkg: &Path| text(&cli(&l.home, &["inspect", pkg.to_str().unwrap()]));
    // A script that sets it: one line, with the path of the script.
    let mut layout = real_layout();
    layout.push(Node::File("bin/launcher", script));
    let (o, pkg) = l.convert(&appimage(layout), &[]);
    assert!(o.status.success(), "{}", text(&o));
    let t = inspect(&pkg);
    let lines: Vec<&str> = t
        .lines()
        .filter(|ln| ln.contains("LD_LIBRARY_PATH"))
        .collect();
    assert_eq!(lines.len(), 1, "{t}");
    assert!(
        lines[0].contains("bin/launcher") && lines[0].contains("sets LD_LIBRARY_PATH"),
        "{}",
        lines[0]
    );
    // A script that only mentions it in a comment: nothing.
    let mut layout = real_layout();
    layout.push(Node::File("bin/launcher", quiet));
    let (o, pkg) = l.convert(&appimage(layout), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!inspect(&pkg).contains("LD_LIBRARY_PATH"));
}

#[test]
fn the_append_option_adds_a_setting_at_the_end_of_a_file_of_the_app_and_nothing_else() {
    let l = lab("append-option");
    let mut layout = real_layout();
    layout.push(Node::File(
        "etc/app/rc",
        b"# defaults
# (check yes)
"
        .to_vec(),
    ));
    layout.push(Node::Link("etc/app/rc-link", "rc"));
    layout.push(Node::Link("etc/via", "app"));
    let text_file = l.home.join("append.txt");
    fs::write(
        &text_file,
        "# Updates come from Panpak, not from the program.\n(check no)\n",
    )
    .unwrap();
    let arg = format!("etc/app/rc={}", text_file.display());
    let (o, pkg) = l.convert(&appimage(layout), &["--append", &arg]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains(
            "appended 61 bytes to etc/app/rc (Updates come from Panpak, not from the program.)"
        ),
        "{}",
        text(&o)
    );
    assert!(
        l.manifest(&pkg).contains("[origin]"),
        "{}",
        l.manifest(&pkg)
    );
    // What is refused: a file that is not in the app, a path that leaves the tree, a link (as the last name and on the way), a folder.
    for bad in [
        "etc/app/other",
        "../etc/app/rc",
        "/etc/app/rc",
        "etc/app/rc-link",
        "etc/via/rc",
        "etc/app",
    ] {
        let arg = format!("{bad}={}", text_file.display());
        let mut layout = real_layout();
        layout.push(Node::File("etc/app/rc", b"# defaults\n".to_vec()));
        layout.push(Node::Link("etc/app/rc-link", "rc"));
        layout.push(Node::Link("etc/via", "app"));
        let (o, _) = l.convert(&appimage(layout), &["--append", &arg]);
        assert!(!o.status.success(), "{bad} must be refused: {}", text(&o));
    }
    // The text is at most 4 KiB.
    let big = l.home.join("big.txt");
    fs::write(&big, vec![b'a'; 4097]).unwrap();
    let mut layout = real_layout();
    layout.push(Node::File("etc/app/rc", b"x\n".to_vec()));
    let arg = format!("etc/app/rc={}", big.display());
    let (o, _) = l.convert(&appimage(layout), &["--append", &arg]);
    assert!(
        !o.status.success() && text(&o).contains("larger than 4 KiB"),
        "{}",
        text(&o)
    );
}

#[test]
fn a_conversion_can_name_where_it_is_updated_from_and_follow_an_earlier_one() {
    let l = lab("update-url");
    let (o, v1) = l.convert(
        &appimage(real_layout()),
        &["--update-url", "https://example.org/conversions/app.panpak"],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&v1)
            .contains("url = \"https://example.org/conversions/app.panpak\"")
            && l.manifest(&v1).contains("revision = 1"),
        "{}",
        l.manifest(&v1)
    );
    // The second conversion follows the first one: the revision goes up (the helper writes every conversion to one file, so the first is kept under another name).
    let first = l.home.join("first.panpak");
    fs::copy(&v1, &first).unwrap();
    let (o, v2) = l.convert(
        &appimage(real_layout()),
        &[
            "--update-url",
            "https://example.org/conversions/app.panpak",
            "--previous",
            first.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&v2).contains("revision = 2") && l.manifest(&v2).contains("history = "),
        "{}",
        l.manifest(&v2)
    );
    // An address that is not https is refused.
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--update-url", "http://example.org/app.panpak"],
    );
    assert!(
        !o.status.success() && text(&o).contains("https://"),
        "{}",
        text(&o)
    );
}

/// The AppImage with an ELF64 head in its runtime bytes whose section `.upd_info` holds `info` (as the runtime of an AppImage has it).
fn with_update_section(mut image: Vec<u8>, info: &str) -> Vec<u8> {
    let mut f = vec![0u8; 64];
    f[..6].copy_from_slice(b"\x7fELF\x02\x01");
    let names = b"\0.shstrtab\0.upd_info\0";
    let names_off = f.len();
    f.extend_from_slice(names);
    let upd_off = f.len();
    let mut body = info.as_bytes().to_vec();
    body.resize(info.len() + 64, 0);
    f.extend_from_slice(&body);
    // The table of section headers last, so that it ends where the image starts (PANPAK-FORMAT.md §7.9, "The image of the AppImage").
    f.resize(4096 - 3 * 64, 0);
    let shoff = f.len();
    for (name, off, size) in [
        (0u32, 0usize, 0usize),
        (1, names_off, names.len()),
        (11, upd_off, body.len()),
    ] {
        let mut e = vec![0u8; 64];
        e[..4].copy_from_slice(&name.to_le_bytes());
        e[0x18..0x20].copy_from_slice(&(off as u64).to_le_bytes());
        e[0x20..0x28].copy_from_slice(&(size as u64).to_le_bytes());
        f.extend_from_slice(&e);
    }
    f[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
    f[0x3A..0x3C].copy_from_slice(&64u16.to_le_bytes());
    f[0x3C..0x3E].copy_from_slice(&3u16.to_le_bytes());
    f[0x3E..0x40].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(f.len(), 4096);
    image[..f.len()].copy_from_slice(&f);
    image
}

#[test]
fn a_conversion_keeps_where_the_author_publishes_the_updates_of_the_appimage() {
    let l = lab("update-info");
    // The section of the AppImage, when it follows the rules (PANPAK-FORMAT.md section 3.1.15), goes into the signed [origin], and inspect shows it.
    let info = "gh-releases-zsync|example|app|latest|App-*-x86_64.AppImage.zsync";
    let (o, pkg) = l.convert(&with_update_section(appimage(real_layout()), info), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&pkg)
            .contains(&format!("update_info = \"{info}\"")),
        "{}",
        l.manifest(&pkg)
    );
    let i = cli(&l.home, &["inspect", pkg.to_str().unwrap()]);
    assert!(
        i.status.success()
            && text(&i).contains(&format!(
                "updates of the original file (not followed by this panpak): {info}"
            )),
        "{}",
        text(&i)
    );
    // A text out of the rules is left out, with a note; the conversion goes on.
    let (o, pkg) = l.convert(&with_update_section(appimage(real_layout()), "guess"), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        !l.manifest(&pkg).contains("update_info"),
        "{}",
        l.manifest(&pkg)
    );
    assert!(
        text(&o).contains("update information of the AppImage not kept"),
        "{}",
        text(&o)
    );
    // No section: no field.
    let (o, pkg) = l.convert(&appimage(real_layout()), &[]);
    assert!(
        o.status.success() && !l.manifest(&pkg).contains("update_info"),
        "{}",
        text(&o)
    );
    // --update-info takes the place of the section, and follows the same rules.
    let given = "zsync|https://example.org/App-x86_64.AppImage.zsync";
    let (o, pkg) = l.convert(
        &with_update_section(appimage(real_layout()), "guess"),
        &["--update-info", given],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&pkg)
            .contains(&format!("update_info = \"{given}\"")),
        "{}",
        l.manifest(&pkg)
    );
    let (o, _) = l.convert(
        &appimage(real_layout()),
        &["--update-info", "zsync|http://example.org/A.zsync"],
    );
    assert!(
        !o.status.success() && text(&o).contains("https://"),
        "{}",
        text(&o)
    );
}

/// `convert` makes a number when the AppImage says no version, because a package needs one: nobody is ever shown it, whatever the command.
#[test]
fn an_appimage_that_says_no_version_has_an_unknown_one_everywhere() {
    let l = lab("no-version");
    let path = |p: &Path| p.to_str().unwrap().to_string();
    let mut said: Vec<(String, String)> = Vec::new();
    let mut made: Vec<String> = Vec::new();
    let mut packages: Vec<PathBuf> = Vec::new();
    for n in 1..=2 {
        let src = l.home.join("app.AppImage");
        let app = Node::File("bin/app", format!("#!/bin/sh\nexit {n}\n").into_bytes());
        fs::write(
            &src,
            appimage(vec![Node::File("app.desktop", desktop_file()), app]),
        )
        .unwrap();
        let pkg = l.home.join(format!("{n}.panpak"));
        let mut args = [
            "convert",
            &path(&src),
            "--id",
            ID,
            "--stub",
            &path(&l.stub),
            "--secret-file",
            &path(&l.key),
            "-o",
            &path(&pkg),
        ]
        .map(String::from)
        .to_vec();
        if let Some(first) = packages.first() {
            args.extend(["--previous".to_string(), path(first)]);
        }
        let o = cli(
            &l.home,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        assert!(o.status.success(), "{}", text(&o));
        said.push(("convert".into(), text(&o)));
        let manifest = l.manifest(&pkg);
        made.push(
            manifest
                .split('"')
                .find(|v| panpak_core::made_form(v))
                .expect(&manifest)
                .to_string(),
        );
        packages.push(pkg);
        // The number has the second in it: the next conversion has another one.
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }
    assert_ne!(made[0], made[1]);
    let (first, second) = (path(&packages[0]), path(&packages[1]));
    let looks: &[&[&str]] = &[
        &["list"],
        &["list", "--json"],
        &["inspect", ID],
        &["inspect", "--json", ID],
        &["verify", ID],
        &["verify", "--json", ID],
        &["doctor"],
        &["doctor", "--details", ID],
        &["doctor", "--details", &first],
        &["sbom", "--export", ID],
        &["protected", ID],
        &["protected", "--json", ID],
        &["data", ID],
        &["starts", ID],
    ];
    let mut run = |args: &[&str]| said.push((args.join(" "), text(&cli(&l.home, args))));
    run(&["inspect", &first]);
    run(&["install", "--yes", "--trust-first-key", &first]);
    looks.iter().for_each(|a| run(a));
    run(&["install", "--yes", &first]);
    run(&["install", "--yes", &second]);
    looks.iter().for_each(|a| run(a));
    // Older than the installed one: refused.
    run(&["install", "--yes", &first]);
    for args in [
        &["update", ID][..],
        &["update", "--all"],
        &["apply", ID],
        &["repair", ID],
        &["allow-own-programs", "--yes", ID],
        &["allow-unsafe-versions", "--yes", ID],
        &["rollback", ID],
        &["gc"],
    ] {
        run(args);
    }
    looks.iter().for_each(|a| run(a));
    run(&["remove", "--yes", ID]);
    run(&["data", ID]);
    for (what, t) in &said {
        assert!(
            !made.iter().any(|m| t.contains(m)),
            "{what} shows one of {made:?}:\n{t}"
        );
    }
    for what in [
        "convert",
        "list",
        "list --json",
        "install --yes --trust-first-key",
        "update --all",
    ] {
        let t: Vec<&String> = said
            .iter()
            .filter(|(w, _)| w == what || w.starts_with(&format!("{what} /")))
            .map(|(_, t)| t)
            .collect();
        assert!(
            !t.is_empty()
                && t.iter().all(|t| t.contains(if what == "update --all" {
                    "Converted"
                } else {
                    "Unknown version"
                })),
            "{what}: {t:?}"
        );
    }
}

/// The raw version of a manifest may be the number that `convert` made: the program takes it only where nobody reads it, or after the question whether it is made. A new
/// use fails here until it is one of `version_said`, `version_label`, or is added below with its reason.
#[test]
fn the_raw_version_is_used_only_where_nobody_reads_it() {
    // The file, the line, and how many times it is there.
    let known: &[(&str, &str, usize)] = &[
        // The names of the records in the store, and the identity that a record is checked against.
        ("panpak-stub/src/main.rs", "panpak_core::record::check_identity(&pkg, &man.app.id, &man.app.version, &hex(&ft.root))?;", 1),
        ("panpak/src/main.rs", "&man.app.version,", 2),
        ("panpak/src/main.rs", "&pman_for_floor.app.version,", 1),
        ("panpak/src/main.rs", "panpak_core::record::place(&packages, app_id, &man.app.version, &root_hex, &record)?;", 1),
        // Said only when both versions are known (`known`, `for_version`).
        ("panpak/src/main.rs", "(\"new\", clean(&now.app.version)),", 1),
        ("panpak/src/main.rs", "(\"now\", clean(&now.app.version)),", 1),
        ("panpak/src/main.rs", "(\"old\", clean(&before.app.version)),", 1),
        ("panpak/src/main.rs", "(\"old\", clean(&pman_for_floor.app.version)),", 1),
        // Behind `version_is_made`, or `made_form` where the text is used.
        ("panpak-core/src/lib.rs", "&man.app.version", 1),
        ("panpak-core/src/lib.rs", "man.app.version.clone()", 1),
        ("panpak-core/src/lib.rs", "man.origin.is_some() && made_form(&man.app.version)", 1),
        ("panpak-core/src/lib.rs", "version: man.app.version.clone(),", 1),
        ("panpak-core/src/owners.rs", ".then(|| man.app.version.clone());", 2),
        ("panpak-core/src/sbom.rs", "app.push((\"version\", js(&manifest.app.version)));", 1),
        ("panpak/src/main.rs", ".then(|| remove::clean(&man.app.version));", 1),
        ("panpak/src/main.rs", "json::third_party(&man.app.version)", 1),
        ("panpak/src/protected.rs", "version: new.manifest.app.version.clone(),", 1),
        // The check of the manifest, a version that is given, and the recipe of `panpak build`, which is not a conversion.
        ("panpak-core/src/validate.rs", "version(\"app.version\", &man.app.version)?;", 1),
        ("panpak/src/main.rs", "man.app.version = v.clone();", 1),
        ("panpak/src/source/build.rs", "super::say(&format!(\"{} {} ({})\", r.app.name, r.app.version, r.app.id));", 1),
        ("panpak/src/source/recipe.rs", "!self.app.name.is_empty() && !self.app.version.is_empty() && !self.app.entry.is_empty(),", 1),
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut todo: Vec<PathBuf> = ["panpak/src", "panpak-core/src", "panpak-stub/src"]
        .iter()
        .map(|d| root.join(d))
        .collect();
    let mut found: std::collections::BTreeMap<(String, String), usize> = Default::default();
    while let Some(p) = todo.pop() {
        if p.is_dir() {
            todo.extend(fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let t = fs::read_to_string(&p).unwrap();
        let file = p.strip_prefix(root).unwrap().to_str().unwrap().to_string();
        // The tests of a file are at its end.
        let program = t.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        for line in program
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("//") && l.contains(".app.version"))
        {
            *found.entry((file.clone(), line.to_string())).or_default() += 1;
        }
    }
    let listed: std::collections::BTreeMap<(String, String), usize> = known
        .iter()
        .map(|(f, l, n)| ((f.to_string(), l.to_string()), *n))
        .collect();
    assert_eq!(found, listed, "a new use of the raw version: take version_said or version_label, or add it here with its reason");
}

#[test]
fn only_a_dir_icon_link_is_enough() {
    let l = lab("dir-icon");
    let image = appimage(vec![
        Node::File("app.desktop", desktop_file()),
        Node::File("bin/app", b"#!/bin/sh\nexit 0\n".to_vec()),
        Node::File("real/icon.png", fixture("bad-text.png")),
        Node::Link(".DirIcon", "real/icon.png"),
    ]);
    let (o, pkg) = l.convert(&image, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&pkg)
            .contains("icons = [\".panpak/icons/32.png\"]"),
        "{}",
        l.manifest(&pkg)
    );
    assert!(l.install(&pkg).status.success());
    let icon = l
        .entry()
        .lines()
        .find_map(|x| x.strip_prefix("Icon=").map(PathBuf::from))
        .unwrap();
    assert_eq!(
        icon,
        l.home
            .join(".local/share/panpak/apps")
            .join(ID)
            .join("icon.png"),
        "the entry names the stable link: {}",
        l.entry()
    );
    assert_eq!(
        fs::canonicalize(&icon).unwrap().file_name().unwrap(),
        "32.png",
        "it reaches the 32-pixel icon of the tree"
    );
    assert!(l.icons_installed().is_empty());
}

#[test]
fn a_link_that_points_outside_the_appimage_is_left_out_and_listed() {
    let l = lab("link-dropped");
    let mut nodes = real_layout();
    // Like the man page of MuseScore (a path of the build machine) and the sitecustomize.py of the Python of GIMP (a file of /etc).
    nodes.push(Node::Link(
        "share/man/man1/app.1.gz",
        "/home/runner/work/App/App/build/app.1.gz",
    ));
    nodes.push(Node::Link(
        "lib/python3/sitecustomize.py",
        "/etc/python3/sitecustomize.py",
    ));
    nodes.push(Node::Link("lib/up.so", "../../../elsewhere/up.so"));
    let (o, pkg) = l.convert(&appimage(nodes), &[]);
    let t = text(&o);
    assert!(o.status.success(), "{t}");
    assert!(
        t.contains("3 symbolic link(s) point outside the AppImage and were not taken"),
        "{t}"
    );
    assert!(
        t.contains("share/man/man1/app.1.gz -> /home/runner/work/App/App/build/app.1.gz"),
        "{t}"
    );
    // The package installs, and the links are not in it (the index holds the path of every entry).
    let o = l.install(&pkg);
    assert!(o.status.success(), "{}", text(&o));
    let idx = l.home.join("index.raw");
    let o = cli(
        &l.home,
        &["dump-index", pkg.to_str().unwrap(), idx.to_str().unwrap()],
    );
    assert!(o.status.success(), "{}", text(&o));
    let raw = fs::read(idx).unwrap();
    let has = |needle: &str| raw.windows(needle.len()).any(|w| w == needle.as_bytes());
    assert!(has("bin/app"), "the program is in the package");
    assert!(
        !has("app.1.gz") && !has("sitecustomize.py") && !has("up.so"),
        "a link that points outside is in the package"
    );
}

#[test]
fn an_entry_that_is_a_link_outside_the_appimage_stops_the_conversion_with_a_clear_error() {
    let l = lab("entry-link");
    let image = appimage(vec![
        Node::File("app.desktop", desktop_file()),
        Node::Link("usr/bin/app", "/opt/app/bin/app"),
    ]);
    let (o, _) = l.convert(&image, &["--entry", "usr/bin/app"]);
    let t = text(&o);
    assert!(!o.status.success(), "{t}");
    assert!(
        t.contains("usr/bin/app") && t.contains("outside the AppImage") && t.contains("--entry"),
        "{t}"
    );
}

#[test]
fn a_library_that_is_a_link_outside_the_appimage_and_is_asked_for_stops_the_conversion() {
    let l = lab("lib-link");
    // A program that asks for libgone.so.1 (a minimal ELF64 with DT_NEEDED), and the library only as a link out of the tree.
    let elf = elf_needing("libgone.so.1");
    let image = appimage(vec![
        Node::File("app.desktop", desktop_file()),
        Node::File("bin/app", elf),
        Node::Link("lib/libgone.so.1", "/usr/lib/x86_64-linux-gnu/libgone.so.1"),
    ]);
    let (o, _) = l.convert(&image, &[]);
    let t = text(&o);
    assert!(!o.status.success(), "{t}");
    assert!(
        t.contains("libgone.so.1")
            && t.contains("outside the AppImage")
            && t.contains("asks for it"),
        "{t}"
    );
}

/// A minimal little-endian ELF64 shared object whose only dynamic entry is DT_NEEDED `name` (enough for the DT_NEEDED reader).
fn elf_needing(name: &str) -> Vec<u8> {
    let mut strtab = vec![0u8];
    let off = strtab.len() as u64;
    strtab.extend_from_slice(name.as_bytes());
    strtab.push(0);
    // Layout: ELF header (64), one PT_LOAD and one PT_DYNAMIC program header (2 * 56), then the dynamic section and the strings.
    let ph_off = 64u64;
    let dyn_off = ph_off + 2 * 56;
    let dyn_size = 4 * 16u64; // NEEDED, STRTAB, STRSZ, NULL
    let str_off = dyn_off + dyn_size;
    let total = str_off + strtab.len() as u64;
    let mut b = Vec::new();
    b.extend_from_slice(b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0");
    b.extend_from_slice(&3u16.to_le_bytes()); // ET_DYN
    b.extend_from_slice(&62u16.to_le_bytes()); // x86-64
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes()); // entry
    b.extend_from_slice(&ph_off.to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes()); // no section headers
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&64u16.to_le_bytes());
    b.extend_from_slice(&56u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&64u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    let ph = |b: &mut Vec<u8>, ty: u32, off: u64, size: u64| {
        b.extend_from_slice(&ty.to_le_bytes());
        b.extend_from_slice(&5u32.to_le_bytes());
        for v in [off, off, off, size, size, 8u64] {
            b.extend_from_slice(&v.to_le_bytes());
        }
    };
    ph(&mut b, 1, 0, total); // PT_LOAD
    ph(&mut b, 2, dyn_off, dyn_size); // PT_DYNAMIC
    for (tag, val) in [(1u64, off), (5, str_off), (10, strtab.len() as u64), (0, 0)] {
        b.extend_from_slice(&tag.to_le_bytes());
        b.extend_from_slice(&val.to_le_bytes());
    }
    b.extend_from_slice(&strtab);
    b
}

#[test]
fn convert_without_a_key_makes_none_and_says_which_command_makes_one() {
    let l = lab("own-key");
    let src = l.home.join("app.AppImage");
    fs::write(&src, appimage(real_layout())).unwrap();
    let out = l.home.join("converted.panpak");
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_panpak"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/panpak-test-no-bus",
            )
            .args([
                "convert",
                src.to_str().unwrap(),
                "--version",
                "1.0",
                "--id",
                ID,
                "--stub",
                l.stub.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
            ])
            .args(extra)
            .current_dir(&l.home)
            .env("HOME", &l.home)
            .env("XDG_CACHE_HOME", l.home.join(".cache"))
            .env("PANPAK_TEST_LINK_STORE", "1")
            .env("XDG_CONFIG_HOME", l.home.join(".config"))
            .env("XDG_DATA_HOME", l.home.join(".local/share"))
            .env("XDG_RUNTIME_DIR", runtime_of(&l.home))
            .env_remove("PANPAK_SECRET_FILE")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let key = l.home.join(".config/panpak/secret.key");
    // No key: an error that names the command. A key is never made by itself, and nothing is written.
    let o = run(&[]);
    let t = text(&o);
    assert!(
        !o.status.success() && t.contains("PANPAK-E1000") && t.contains("panpak key new"),
        "{t}"
    );
    assert!(
        !key.exists() && !l.home.join(".config/panpak").exists() && !out.exists(),
        "a key or a package was made without being asked for"
    );
    // `key new` makes the key, the recovery commitment beside it and the words of the recovery key (shown once).
    let o = Command::new(env!("CARGO_BIN_EXE_panpak"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/panpak-test-no-bus",
        )
        .args(["key", "new"])
        .env("HOME", &l.home)
        .env("XDG_CACHE_HOME", l.home.join(".cache"))
        .env("XDG_CONFIG_HOME", l.home.join(".config"))
        .env("XDG_DATA_HOME", l.home.join(".local/share"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let t = text(&o);
    assert!(
        o.status.success() && t.contains("RECOVERY PHRASE") && t.contains("key:    ed25519:"),
        "{t}"
    );
    assert_eq!(
        fs::metadata(&key).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(key.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(
        fs::read_to_string(l.home.join(".config/panpak/secret.key.recovery"))
            .unwrap()
            .starts_with("blake3:")
    );
    // The words are not kept anywhere on the machine, and a second `key new` does not overwrite.
    let words: Vec<&str> = t
        .lines()
        .skip_while(|l| !l.contains("RECOVERY PHRASE"))
        .filter(|l| l.starts_with("    "))
        .flat_map(|l| l.split_whitespace())
        .collect();
    assert_eq!(words.len(), 24, "{t}");
    assert!(!fs::read_to_string(&key).unwrap().contains(words[0]));
    let again = Command::new(env!("CARGO_BIN_EXE_panpak"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/panpak-test-no-bus",
        )
        .args(["key", "new"])
        .env("HOME", &l.home)
        .env("XDG_CACHE_HOME", l.home.join(".cache"))
        .env("XDG_CONFIG_HOME", l.home.join(".config"))
        .env("XDG_DATA_HOME", l.home.join(".local/share"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        !again.status.success() && text(&again).contains("must not exist"),
        "{}",
        text(&again)
    );
    // With the key, convert works, and says nothing about a key.
    let first = fs::read_to_string(&key).unwrap();
    let o = run(&[]);
    assert!(
        o.status.success() && !text(&o).contains("made your key"),
        "{}",
        text(&o)
    );
    assert_eq!(fs::read_to_string(&key).unwrap(), first);
}

/// The start of a conversion is always its `AppRun`, as the runtime of the AppImage starts it (PANPAK-FORMAT.md §7.9): also when it forces X11
/// in a hook or runs the app through `systemd-run --user` (the view gives a `systemd-run` of its own), and every conversion gets `x11`. The arguments
/// of `Exec=` are kept only when `Exec=` names the `AppRun`; an AppImage without an `AppRun` needs `--entry`.
#[test]
fn the_start_is_the_apprun_whatever_it_does_and_every_conversion_gets_x11() {
    let l = lab("apprun-start");
    let with = |apprun: &'static [u8], exec: &str| {
        let mut nodes = real_layout();
        nodes[0] = Node::File("AppRun", apprun.to_vec());
        nodes[1] = Node::File(
            "app.desktop",
            format!("[Desktop Entry]\nType=Application\nName=Converted\nExec={exec}\nIcon=app\n")
                .into_bytes(),
        );
        appimage(nodes)
    };
    for apprun in [
        &b"#!/bin/sh\nexport GDK_BACKEND=x11\nexec \"$APPDIR/bin/app\" \"$@\"\n"[..],
        &b"#!/bin/bash\nexec systemd-run --user --scope --unit=app-x.scope \"$APPDIR/bin/app\" \"$@\"\n"[..],
    ] {
        let (o, pkg) = l.convert(&with(apprun, "app --flag %U"), &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert!(
            !text(&o).contains("convert: entry "),
            "{}",
            text(&o)
        );
        let m = l.manifest(&pkg);
        // `Exec=` names another program: its arguments are not the AppRun's.
        assert!(m.contains("entry = \"bin/.panpak-run\"") && m.contains("x11 = true"), "{m}");
    }
    // `Exec=` names the AppRun with a fixed argument: the wrapper passes it (no web engine here, so `--no-sandbox` is as any other).
    let (o, pkg) = l.convert(
        &with(
            b"#!/bin/sh\nexec \"$APPDIR/bin/app\" \"$@\"\n",
            "AppRun --no-sandbox %U",
        ),
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&pkg).contains("entry = \"bin/.panpak-exec\""),
        "{}",
        l.manifest(&pkg)
    );
    // No AppRun at the root: refused, and `--entry` names the program.
    let image = appimage_without_apprun(vec![
        Node::File("app.desktop", desktop_file()),
        Node::File("bin/app", b"#!/bin/sh\nexit 0\n".to_vec()),
    ]);
    let (o, _) = l.convert(&image, &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("the AppImage has no AppRun at its root (use --entry)"),
        "{}",
        text(&o)
    );
    let (o, pkg) = l.convert(&image, &["--entry", "bin/app"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        l.manifest(&pkg).contains("x11 = true"),
        "{}",
        l.manifest(&pkg)
    );
}

/// The web engine of an AppImage and what its app does with it decide whether a conversion keeps the app's own sandbox (PANPAK-FORMAT.md §7.9).
#[test]
fn a_conversion_keeps_the_sandbox_of_the_apps_that_use_it() {
    let l = lab("web-engine");
    let engine = |more: &[(&'static str, &[u8])], desktop: &str| {
        let mut nodes = real_layout();
        nodes[0] = Node::File(
            "AppRun",
            b"#!/bin/sh\nexec \"$APPDIR/bin/app\" \"$@\"\n".to_vec(),
        );
        nodes[1] = Node::File(
            "app.desktop",
            format!("[Desktop Entry]\nType=Application\nName=Web\nExec=AppRun --no-sandbox -no-sandbox=1 %U\nIcon=app\n{desktop}").into_bytes(),
        );
        for (p, content) in more {
            nodes.push(Node::File(p, content.to_vec()));
        }
        appimage(nodes)
    };
    let chromium: [(&'static str, &[u8]); 3] = [
        ("opt/web/icudtl.dat", b"x"),
        ("opt/web/v8_context_snapshot.bin", b"x"),
        ("opt/web/chrome_100_percent.pak", b"x"),
    ];
    let with = |p: &'static str, content: &'static [u8]| [&chromium[..], &[(p, content)]].concat();
    let browser = "Categories=Network;WebBrowser;\n";
    let sign = &b"webPreferences:{sandbox:!0}"[..];
    let cases = [
        ("browser", engine(&chromium, browser), Some("ask")),
        (
            "Electron with a sign",
            engine(&with("opt/web/resources/app.asar", sign), ""),
            Some("no-sandbox"),
        ),
        (
            "Electron with scripts outside an archive",
            engine(&with("opt/web/resources/app/out/main.js", sign), ""),
            Some("no-sandbox"),
        ),
        (
            "Electron with no sign",
            engine(&with("opt/web/resources/app.asar", b"sandbox:!1"), ""),
            None,
        ),
        (
            "an engine inside another program",
            engine(&with("opt/web/libcef.so", b"x"), ""),
            None,
        ),
        (
            "a browser that does not say so",
            engine(&with("opt/web/chrome-sandbox", b"x"), ""),
            Some("no-sandbox"),
        ),
        (
            "a browser made with Electron",
            engine(&with("opt/web/resources/app.asar", b"x"), browser),
            Some("ask"),
        ),
        (
            "Qt",
            engine(&[("libexec/QtWebEngineProcess", b"x")], ""),
            Some("no-sandbox"),
        ),
    ];
    // With a file of permissions the file decides, and only a browser loses `--no-sandbox`: it never starts with its pages unprotected and nothing said.
    let perms = l.home.join("perms.toml");
    fs::write(&perms, "[permissions]\nx11 = true\n").unwrap();
    for (i, dropped) in [(0, true), (1, false)] {
        let (what, image, _) = &cases[i];
        let (o, pkg) = l.convert(image, &["--permissions", perms.to_str().unwrap()]);
        assert!(o.status.success(), "{what}: {}", text(&o));
        assert!(!l.manifest(&pkg).contains("inner_sandbox"), "{what}");
        for note in [
            "dropped --no-sandbox from Exec=",
            "does not declare inner_sandbox",
        ] {
            assert_eq!(text(&o).contains(note), dropped, "{what}: {}", text(&o));
        }
    }
    for (what, image, otherwise) in cases {
        let (o, pkg) = l.convert(&image, &[]);
        assert!(o.status.success(), "{what}: {}", text(&o));
        let m = l.manifest(&pkg);
        let dropped = text(&o).contains("convert: NOTE: dropped --no-sandbox from Exec=");
        assert_eq!(dropped, otherwise.is_some(), "{what}: {}", text(&o));
        // With the arguments gone the start needs no wrapper for them.
        assert_eq!(
            m.contains("entry = \"bin/.panpak-run\""),
            otherwise.is_some(),
            "{what}: {m}"
        );
        match otherwise {
            Some(v) => assert!(
                m.contains("inner_sandbox = \"chromium\"")
                    && m.contains(&format!("inner_sandbox_else = \"{v}\"")),
                "{what}: {m}"
            ),
            None => {
                assert!(!m.contains("inner_sandbox"), "{what}: {m}");
                assert!(
                    text(&o).contains("its web pages have only the protection of Panpak"),
                    "{what}: {}",
                    text(&o)
                );
            }
        }
    }
}

/// What uruntime 0.8 puts in front of the real image, alone in a file: a script that says so, and what describes the app.
#[test]
fn an_appimage_with_nothing_to_start_makes_no_package() {
    let l = lab("nothing");
    let img = appimage(vec![
        Node::File(
            "AppRun",
            b"#!/bin/sh\necho 'not the real one' >&2\nexit 1\n".to_vec(),
        ),
        Node::File("app.desktop", desktop_file()),
        Node::File("app.png", fixture("ok-48-rgba.png")),
    ]);
    let (o, pkg) = l.convert(&img, &[]);
    let t = text(&o);
    assert!(!o.status.success() && !pkg.exists(), "{t}");
    assert!(t.contains("has no program to start"), "{t}");
    // An app that is one script can say so.
    let (o, pkg) = l.convert(&img, &["--entry", "AppRun"]);
    assert!(o.status.success() && pkg.exists(), "{}", text(&o));
    // With the AppStream file it is the same; one more file of any other kind, or an AppRun that is a program, is an app.
    let script = b"#!/bin/sh\nexit 1\n".to_vec();
    let mut elf = b"\x7fELF\x02\x01\x01".to_vec();
    elf.resize(64, 0);
    for (start, more, made) in [
        (&script, Some("usr/share/metainfo/app.xml"), false),
        (&script, Some("app.py"), true),
        (&elf, None, true),
    ] {
        let mut n = vec![
            Node::File("AppRun", start.clone()),
            Node::File("app.desktop", desktop_file()),
        ];
        n.extend(more.map(|m| Node::File(m, b"x".to_vec())));
        let (o, _) = l.convert(&appimage(n), &[]);
        let refused = text(&o).contains("has no program to start");
        assert_eq!(refused, !made, "{more:?}: {}", text(&o));
    }
}
