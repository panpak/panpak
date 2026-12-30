// SPDX-License-Identifier: MIT OR Apache-2.0
//! What goes into the package besides the program: the libraries it needs, the plugins its toolkit loads with `dlopen`, the data folders,
//! the icons and the license files.
//!
//! The libraries come from the ELF files themselves (`DT_NEEDED`, read with the reader of `panpak_core`, never with `ldd`, which runs the
//! loader), found in the folders of the build image, and the ones the host must provide (glibc, the graphics stack, `libwayland-*`, the list
//! of PANPAK-FORMAT.md section 7) are left out. The toolkits are tables of data: which plugin folders to take, which data, which variables
//! of the `[env]` table to set, and which plugins a linked module needs (a missing one stops the build: a tray icon or a dark mode that
//! silently does not work is worse than an error).
use super::{recipe::Recipe, sandbox};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A toolkit, as data.
pub struct Toolkit {
    pub name: &'static str,
    /// `(folder of the image, folder of the tree, file name patterns)`: plugins loaded with `dlopen`.
    pub plugins: &'static [(&'static str, &'static str, &'static [&'static str])],
    /// `(folder of the image's /usr/share, folder of the tree's share)`.
    pub data: &'static [(&'static str, &'static str)],
    /// The `[env]` table this toolkit needs.
    pub env: &'static [(&'static str, &'static str)],
    /// `(library prefix linked, file that must be in the tree, the image package that has it)`: a plugin that a linked module needs.
    pub requires: &'static [(&'static str, &'static str, &'static str)],
}

macro_rules! qt {
    ($cat:literal) => {
        concat!("usr/lib/x86_64-linux-gnu/qt6/plugins/", $cat)
    };
}
const IMG_PIXBUF: &str = "usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0/2.10.0/loaders";

pub const TOOLKITS: &[Toolkit] = &[
    Toolkit {
        name: "gtk4",
        plugins: &[(IMG_PIXBUF, "lib/gdk-pixbuf/loaders", &["*.so"])],
        data: &[
            ("glib-2.0/schemas", "share/glib-2.0/schemas"),
            ("icons/Adwaita", "share/icons/Adwaita"),
            ("icons/hicolor", "share/icons/hicolor"),
            ("mime", "share/mime"),
        ],
        env: &[
            ("XDG_DATA_DIRS", "${PANPAK_ROOT}/share"),
            (
                "GSETTINGS_SCHEMA_DIR",
                "${PANPAK_ROOT}/share/glib-2.0/schemas",
            ),
            ("GSETTINGS_BACKEND", "keyfile"),
            (
                "GDK_PIXBUF_MODULE_FILE",
                "${PANPAK_ROOT}/lib/gdk-pixbuf/loaders.cache",
            ),
        ],
        requires: &[],
    },
    Toolkit {
        name: "qt6",
        plugins: &[
            (qt!("platforms"), "plugins/platforms", &["libqwayland*.so"]),
            (
                qt!("wayland-shell-integration"),
                "plugins/wayland-shell-integration",
                &["*.so"],
            ),
            (
                qt!("wayland-decoration-client"),
                "plugins/wayland-decoration-client",
                &["*.so"],
            ),
            (
                qt!("wayland-graphics-integration-client"),
                "plugins/wayland-graphics-integration-client",
                &["*.so"],
            ),
            (
                qt!("platformthemes"),
                "plugins/platformthemes",
                &["libqxdgdesktopportal*.so"],
            ),
            (qt!("imageformats"), "plugins/imageformats", &["*.so"]),
            (qt!("iconengines"), "plugins/iconengines", &["*.so"]),
            (qt!("tls"), "plugins/tls", &["*.so"]),
            (
                qt!("networkinformation"),
                "plugins/networkinformation",
                &["*.so"],
            ),
        ],
        data: &[],
        env: &[
            ("QT_PLUGIN_PATH", "${PANPAK_ROOT}/plugins"),
            ("QT_QPA_PLATFORM", "wayland"),
            ("XDG_DATA_DIRS", "${PANPAK_ROOT}/share"),
        ],
        requires: &[
            (
                "libQt6Core.so",
                "plugins/platformthemes/libqxdgdesktopportal.so",
                "qt6-xdgdesktopportal-platformtheme",
            ),
            (
                "libQt6Core.so",
                "plugins/platforms/libqwayland-generic.so",
                "qt6-wayland",
            ),
            (
                "libQt6Svg.so",
                "plugins/imageformats/libqsvg.so",
                "qt6-svg-plugins",
            ),
            (
                "libQt6Svg.so",
                "plugins/iconengines/libqsvgicon.so",
                "qt6-svg-plugins",
            ),
        ],
    },
    Toolkit {
        name: "none",
        plugins: &[],
        data: &[],
        env: &[],
        requires: &[],
    },
];

/// The X11 platform plugin of Qt. A Qt app with the `x11` permission gets it next to the Wayland plugins, and `QT_QPA_PLATFORM` tries Wayland
/// first and X11 after, as for converted apps (docs/SOURCE-BUILD.md); without `x11` the app has only the Wayland plugins.
const QT_X11_PLUGIN: &str = "libqxcb.so";

/// The OpenGL integrations of the X11 plugin (GLX and EGL): without them an app that draws with OpenGL on X11 (Qt Quick, `QOpenGLWidget`) has no
/// GL context. Collected with the X11 plugin, never without it.
const QT_X11_GL: (&str, &str, &[&str]) = (
    qt!("xcbglintegrations"),
    "plugins/xcbglintegrations",
    &["*.so"],
);

/// The plugin categories that only an app with `x11` gets, after those of the toolkit.
fn x11_categories(
    tk: &Toolkit,
    x11: bool,
) -> Vec<(&'static str, &'static str, &'static [&'static str])> {
    if x11 && tk.name == "qt6" {
        vec![QT_X11_GL]
    } else {
        Vec::new()
    }
}

/// True when the recipe gives the app the `x11` permission.
fn wants_x11(r: &Recipe) -> bool {
    let x11 = |p: &panpak_core::Permissions| p.has_x11() || p.x11_fallback();
    r.permissions.as_ref().is_some_and(x11)
}

/// The plugin patterns of one category of the toolkit (`to`: its folder in the tree) for an app with or without `x11`.
fn plugin_patterns(tk: &Toolkit, to: &str, pats: &[&'static str], x11: bool) -> Vec<&'static str> {
    let mut v = pats.to_vec();
    if x11 && tk.name == "qt6" && to == "plugins/platforms" {
        v.push(QT_X11_PLUGIN);
    }
    v
}

/// The `[env]` of the toolkit for an app with or without `x11`.
fn toolkit_env(tk: &Toolkit, x11: bool) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = tk
        .env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if x11 && tk.name == "qt6" {
        env.insert("QT_QPA_PLATFORM".into(), "wayland;xcb".into());
    }
    env
}

pub fn toolkit(name: &str) -> Result<&'static Toolkit> {
    TOOLKITS
        .iter()
        .find(|t| t.name == name)
        .with_context(|| format!("unknown toolkit {name:?}"))
}

pub struct Collected {
    pub env: BTreeMap<String, String>,
    /// Extra `abi.needs` (plugins that the loader opens by name: the farm of the runtime must link them).
    pub needs: Vec<String>,
    pub icons: Vec<String>,
    /// The MIME types of the menu entry (`desktop.mime_types`).
    pub mime_types: Vec<String>,
    pub libs: usize,
    pub bytes: u64,
    pub notes: Vec<String>,
}

pub struct Inputs<'a> {
    pub recipe: &'a Recipe,
    /// The root file system of the build image.
    pub root: &'a Path,
    /// The files the build installed (`DESTDIR`): everything is under `usr/`.
    pub destdir: &'a Path,
    pub source: &'a Path,
    pub tree: &'a Path,
    pub shim: &'a Path,
    pub log: &'a Path,
    /// `image::Known::own_glibc`.
    pub own_glibc: bool,
}

/// A glob with `*` anywhere (it matches any run of characters, `/` included).
pub fn glob(pat: &str, name: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return pat == name;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !name.starts_with(first) || name.len() < first.len() + last.len() || !name.ends_with(last) {
        return false;
    }
    let mut pos = first.len();
    let end = name.len() - last.len();
    for mid in &parts[1..parts.len() - 1] {
        match name[pos..end].find(mid) {
            Some(i) => pos += i + mid.len(),
            None => return false,
        }
    }
    true
}

/// Make the folders of `d`, which is below `base` (that exists), one at a time, and refuse a link or a file on the way. Everything that `collect`
/// writes goes into a tree that the build has already put its own files in (links among them), and `create_dir_all`, `fs::copy` and `fs::write` follow links.
pub fn ensure_dirs(base: &Path, d: &Path) -> Result<()> {
    let rel = d
        .strip_prefix(base)
        .with_context(|| format!("{} is not below {}", d.display(), base.display()))?;
    let mut cur = base.to_path_buf();
    for c in rel.components() {
        let std::path::Component::Normal(n) = c else {
            bail!(
                "{} is not a plain path below {}",
                d.display(),
                base.display()
            )
        };
        cur.push(n);
        ensure_dir(&cur)?;
    }
    Ok(())
}

/// One folder: made if it is not there, and it must be a folder, not a link to one.
fn ensure_dir(d: &Path) -> Result<()> {
    match d.symlink_metadata() {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => bail!("{} is a link or a file where a folder goes (the build left it in the installed files): refused", d.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir(d).with_context(|| format!("create {}", d.display())),
        Err(e) => Err(e).with_context(|| format!("look at {}", d.display())),
    }
}

/// Copy into `dst` (a folder of the tree `tree`) the plugins of the image folder `from` whose names match `pats`: each read through the image, so
/// a link of the image is followed inside it and never to a file of the machine that builds. Returns the copies.
fn copy_plugins(
    image: &panpak_core::treefs::Tree,
    from: &str,
    pats: &[&str],
    tree: &Path,
    dst: &Path,
) -> Result<Vec<PathBuf>> {
    let folder = Path::new("/").join(from.trim_start_matches('/'));
    let Ok(names) = image.read_dir(&folder) else {
        return Ok(Vec::new());
    };
    let mut files: Vec<PathBuf> = names
        .into_iter()
        .filter(|n| n.to_str().is_some_and(|n| pats.iter().any(|g| glob(g, n))))
        .map(|n| folder.join(n))
        .filter(|p| image.is_file(p))
        .collect();
    files.sort();
    let mut copies = Vec::new();
    for f in files {
        ensure_dirs(tree, dst)?;
        let d = dst.join(f.file_name().unwrap());
        let mut from_image = image
            .open_regular(&f)
            .with_context(|| format!("read {} of the build image", f.display()))?;
        clear_link(&d)?;
        std::io::copy(&mut from_image, &mut std::fs::File::create(&d)?)?;
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755))?;
        copies.push(d);
    }
    Ok(copies)
}

/// The real folder `/usr/share/<from>` of the image, its links followed inside the image (`None` when the image has no such folder). It is copied as
/// it is, and its own links stay links.
fn image_data_folder(image: &panpak_core::treefs::Tree, from: &str) -> Option<PathBuf> {
    panpak_core::abi::in_root_of(image, &Path::new("/usr/share").join(from)).filter(|p| p.is_dir())
}

/// Where a file is going to be written: a link that is there is taken away (the link itself, never what it points to).
fn clear_link(to: &Path) -> Result<()> {
    if to
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        std::fs::remove_file(to).with_context(|| format!("replace the link {}", to.display()))?;
    }
    Ok(())
}

/// `fs::copy` that does not write through a link at the destination.
pub fn copy_file(from: &Path, to: &Path) -> Result<()> {
    clear_link(to)?;
    std::fs::copy(from, to).with_context(|| format!("copy {}", from.display()))?;
    Ok(())
}

/// `fs::write` into the tree `base`, through no link.
pub fn write_file(base: &Path, f: &Path, data: &[u8]) -> Result<()> {
    if let Some(p) = f.parent() {
        ensure_dirs(base, p)?;
    }
    clear_link(f)?;
    std::fs::write(f, data).with_context(|| format!("write {}", f.display()))
}

/// Copy a folder: files with their mode, links as links. Nothing is written through a link that is already in `dst` (its parent must exist).
pub fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    ensure_dir(dst)?;
    for e in std::fs::read_dir(src).with_context(|| format!("read {}", src.display()))? {
        let e = e?;
        let (from, to) = (e.path(), dst.join(e.file_name()));
        let m = from.symlink_metadata()?;
        if m.file_type().is_symlink() {
            clear_link(&to)?;
            if to.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                bail!(
                    "{} is a folder where a link of the source goes",
                    to.display()
                );
            }
            let _ = std::fs::remove_file(&to);
            std::os::unix::fs::symlink(std::fs::read_link(&from)?, &to)?;
        } else if m.is_dir() {
            copy_tree(&from, &to)?;
        } else if m.is_file() {
            copy_file(&from, &to)?;
            std::fs::set_permissions(
                &to,
                std::fs::Permissions::from_mode(m.permissions().mode() & 0o755 | 0o600),
            )?;
        }
    }
    Ok(())
}

fn is_elf(p: &Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 4];
    std::fs::File::open(p)
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok()
        && &b == b"\x7fELF"
}

fn walk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        match p.symlink_metadata() {
            Ok(m) if m.is_dir() => walk_files(&p, out),
            Ok(m) if m.is_file() => out.push(p),
            _ => {}
        }
    }
}

/// The folders where the image's loader looks for libraries: `ld.so.conf` and what it includes, then the standard ones.
/// `collect` opens the image with `open_in_root` before it calls this, so a refused openat2 is PANPAK-E2010 there; any other failure here (a file that is not there, or that cannot be read) is taken as a missing file.
pub fn lib_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    // The files of the image are read through it (`treefs`, `RESOLVE_IN_ROOT`): an absolute link or an `include` stays in the image.
    fn read(image: &panpak_core::treefs::Tree, file: &Path, dirs: &mut Vec<PathBuf>, depth: u8) {
        let Ok(t) = image.read(file) else {
            return;
        };
        let t = String::from_utf8_lossy(&t);
        for l in t.lines().map(|l| l.split('#').next().unwrap_or("").trim()) {
            if let Some(g) = l.strip_prefix("include ") {
                if depth < 3 {
                    let g = g.trim().trim_start_matches('/');
                    let (d, pat) = g.rsplit_once('/').unwrap_or((".", g));
                    let d = Path::new("/").join(d);
                    let mut files: Vec<PathBuf> = image
                        .read_dir(&d)
                        .into_iter()
                        .flatten()
                        .filter(|n| n.to_str().is_some_and(|n| glob(pat, n)))
                        .map(|n| d.join(n))
                        .collect();
                    files.sort();
                    for f in files {
                        read(image, &f, dirs, depth + 1);
                    }
                }
            } else if l.starts_with('/') {
                dirs.push(PathBuf::from(l));
            }
        }
    }
    if let Ok(image) = panpak_core::treefs::Tree::open_in_root(root) {
        read(&image, Path::new("/etc/ld.so.conf"), &mut dirs, 0);
    }
    for d in [
        "/lib/x86_64-linux-gnu",
        "/usr/lib/x86_64-linux-gnu",
        "/lib",
        "/usr/lib",
    ] {
        dirs.push(PathBuf::from(d));
    }
    let mut seen = BTreeSet::new();
    dirs.into_iter()
        .filter(|d| seen.insert(d.clone()))
        .collect()
}

/// The libraries a file of the tree makes the build look for: the ones it asks for, and, the first time a file asks for a dispatcher of libglvnd, the
/// whole family (each of its names must be in the image). A library internal to Mesa (`MESA_INTERNAL`) is on neither list of §7: an app must not ask
/// for it, and no system can be relied on to have it, so the build stops. A name in `collect.prefer_host` is the author's choice and is not changed.
fn wanted_libraries(
    by: &Path,
    mut wanted: Vec<String>,
    glvnd_added: &mut bool,
    have: &BTreeSet<String>,
    preferred: &dyn Fn(&str) -> bool,
    in_image: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    if let Some(m) = wanted
        .iter()
        .find(|n| panpak_core::abi::MESA_INTERNAL.contains(&n.as_str()) && !preferred(n))
    {
        bail!("{} needs {m}, a library internal to Mesa that the systems do not all have (Ubuntu 26.04 has neither libglapi.so.0 nor libxcb-dri2.so.0) and that a package must not carry: build the program without it (PANPAK-FORMAT.md section 7, addition 1)", by.display());
    }
    // The family moves whole: `prefer_host` names all of it or none of it, otherwise the package would carry a part and never start.
    let pref: Vec<&str> = panpak_core::abi::GLVND_FAMILY
        .iter()
        .copied()
        .filter(|g| preferred(g))
        .collect();
    if !pref.is_empty()
        && pref.len() < panpak_core::abi::GLVND_FAMILY.len()
        && wanted.iter().any(|n| panpak_core::abi::is_glvnd(n))
    {
        bail!("collect.prefer_host names a part of the libglvnd family ({}): the family moves whole, so name all seven (for example \"libGL*\", \"libOpenGL*\", \"libEGL*\") or none (PANPAK-FORMAT.md section 7, addition 1b)", pref.join(", "));
    }
    if !*glvnd_added
        && wanted
            .iter()
            .any(|n| panpak_core::abi::is_glvnd(n) && !preferred(n))
    {
        *glvnd_added = true;
        for g in panpak_core::abi::GLVND_FAMILY {
            if have.contains(*g) {
                continue;
            }
            if !in_image(g) {
                bail!("{} needs a library of libglvnd, and the package carries the whole family, but {g} is not in the build image: install the package {} in the image (the official images have the whole family; for another image, add it to build.packages)", by.display(), glvnd_package(g));
            }
            if !wanted.iter().any(|w| w == g) {
                wanted.push(g.to_string());
            }
        }
    }
    Ok(wanted)
}

/// The Debian package that has a library of the libglvnd family (the same names in Debian 13 and 14).
fn glvnd_package(soname: &str) -> &'static str {
    match soname {
        "libGLdispatch.so.0" => "libglvnd0",
        "libGL.so.1" => "libgl1",
        "libGLX.so.0" => "libglx0",
        "libOpenGL.so.0" => "libopengl0",
        "libEGL.so.1" => "libegl1",
        "libGLESv1_CM.so.1" => "libgles1",
        "libGLESv2.so.2" => "libgles2",
        _ => "of libglvnd",
    }
}

/// Find a library by SONAME in the folders of the image: the real file, with its links followed inside the image by the kernel (`treefs`,
/// `RESOLVE_IN_ROOT`: an absolute link starts again at the root of the image, a `..` stops at it), so the path found has no link and is in the image.
/// `collect` opens the image with `open_in_root` before it calls this, so a refused openat2 is PANPAK-E2010 there; any other failure here (a file that is not there, or that cannot be read) is taken as a missing file.
pub fn find_lib(root: &Path, dirs: &[PathBuf], soname: &str) -> Option<PathBuf> {
    let image = panpak_core::treefs::Tree::open_in_root(root).ok()?;
    dirs.iter().find_map(|d| {
        let p = Path::new("/")
            .join(d.strip_prefix("/").unwrap_or(d))
            .join(soname);
        image
            .is_file(&p)
            .then(|| panpak_core::abi::in_root_of(&image, &p))
            .flatten()
    })
}

/// Copy `libwayland-client.so.0` and the other members of the Wayland family that the image has into `.panpak/wayland/`, as regular files with
/// their names (`pack` refuses anything else there). Returns how many. An image without `libwayland-client.so.0` gives none: the package then
/// takes the system's, as before the family.
fn copy_wayland(
    root: &Path,
    dirs: &[PathBuf],
    tree: &Path,
    origin: &mut BTreeMap<String, PathBuf>,
) -> Result<usize> {
    use panpak_core::abi::{WAYLAND_DIR, WAYLAND_FAMILY};
    if find_lib(root, dirs, WAYLAND_FAMILY[0]).is_none() {
        return Ok(0);
    }
    let dir = tree.join(WAYLAND_DIR);
    ensure_dirs(tree, &dir)?;
    let mut n = 0;
    for name in WAYLAND_FAMILY {
        let Some(real) = find_lib(root, dirs, name) else {
            continue;
        };
        let dst = dir.join(name);
        copy_file(&real, &dst)?;
        std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o644))?;
        // Its copyright file goes with the others (step 8).
        origin.insert(name.to_string(), real);
        n += 1;
    }
    Ok(n)
}

/// The largest `libc.so.6` of an image that `build` reads to rewrite (the one of debian-14 has 2 MB). The image is written by the build steps of the
/// recipe, so the file is read only within this bound.
const MAX_LIBC: u64 = 16 << 20;

/// Rewrite in `libc`, the bytes of the family's `libc.so.6`, the gconv folder compiled into it (`folder`) and the path of its cache to the entry
/// `gconv` of the farm, in place, filled with NUL bytes (PANPAK-FORMAT.md §7.7). Each path, as a string that ends with a NUL byte, must be found
/// exactly once; otherwise the error names the file, the path and the number of times.
fn gconv_to_farm(libc: &mut [u8], file: &str, folder: &str) -> Result<()> {
    use panpak_core::abi::FARM_GCONV;
    for (from, to) in [
        (folder.to_string(), FARM_GCONV.to_string()),
        (
            format!("{folder}/gconv-modules.cache"),
            format!("{FARM_GCONV}/gconv-modules.cache"),
        ),
    ] {
        let needle = [from.as_bytes(), b"\0"].concat();
        let at: Vec<usize> = libc
            .windows(needle.len())
            .enumerate()
            .filter(|(_, w)| *w == needle.as_slice())
            .map(|(i, _)| i)
            .collect();
        ensure!(
            at.len() == 1,
            "{file}: the path {from} is found {} times, not once: the build cannot point it at {to}",
            at.len()
        );
        ensure!(
            to.len() <= from.len(),
            "{file}: the path {from} is shorter than {to}"
        );
        let seg = &mut libc[at[0]..at[0] + from.len()];
        seg.fill(0);
        seg[..to.len()].copy_from_slice(to.as_bytes());
    }
    Ok(())
}

/// Copy the glibc family of the image into `.panpak/glibc/` (the names of `GLIBC_CARRIED_NAMES` that the image has, as regular files with their
/// names; not the gconv modules nor the locales), point the gconv paths of its `libc.so.6` at the farm, and rewrite the interpreter of every
/// program of the tree to the entry `loader` of the farm (PANPAK-FORMAT.md §7.4, §7.7). Returns how many files were copied and how many programs
/// were rewritten; an image without `libc.so.6` gives none.
fn copy_glibc(
    root: &Path,
    dirs: &[PathBuf],
    tree: &Path,
    origin: &mut BTreeMap<String, PathBuf>,
) -> Result<(usize, usize)> {
    use panpak_core::abi::{
        loader_name, FARM_LOADER, GLIBC_CARRIED_NAMES, GLIBC_DIR, SYSTEM_LOADER,
    };
    let Some(libc) = find_lib(root, dirs, "libc.so.6") else {
        return Ok((0, 0));
    };
    let size = libc
        .metadata()
        .with_context(|| format!("read {}", libc.display()))?
        .len();
    ensure!(
        size <= MAX_LIBC,
        "the libc.so.6 of the build image has {size} bytes, more than {MAX_LIBC}: refused"
    );
    ensure!(
        find_lib(root, dirs, loader_name()).is_some(),
        "the build image has libc.so.6 and no {}",
        loader_name()
    );
    let dir = tree.join(GLIBC_DIR);
    ensure_dirs(tree, &dir)?;
    let mut n = 0;
    for name in GLIBC_CARRIED_NAMES {
        // The loader of another architecture (the 32-bit one of a multiarch image) is not part of the family of this one.
        if name.starts_with("ld-") && *name != loader_name() {
            continue;
        }
        let Some(real) = find_lib(root, dirs, name) else {
            continue;
        };
        let dst = dir.join(name);
        copy_file(&real, &dst)?;
        std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755))?;
        // Its copyright file goes with the others (step 8).
        origin.insert(name.to_string(), real);
        n += 1;
    }
    // The gconv folder of the image is the one next to its `libc.so.6`, as the runtime takes the system's (`<dir of libc.so.6>/gconv`).
    let folder = Path::new("/")
        .join(
            libc.parent()
                .and_then(|d| d.strip_prefix(root).ok())
                .unwrap_or(Path::new("")),
        )
        .join("gconv");
    let dst = dir.join("libc.so.6");
    let mut bytes = std::fs::read(&dst).with_context(|| format!("read {}", dst.display()))?;
    gconv_to_farm(
        &mut bytes,
        &format!("{GLIBC_DIR}/libc.so.6"),
        &folder.display().to_string(),
    )?;
    std::fs::write(&dst, &bytes).with_context(|| format!("write {}", dst.display()))?;
    let mut files = Vec::new();
    walk_files(tree, &mut files);
    files.sort();
    let mut programs = 0;
    for f in files.iter().filter(|f| is_elf(f)) {
        let rel = f.strip_prefix(tree).unwrap_or(f);
        if panpak_core::abi::in_reserved(rel) {
            continue;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(f)
            .with_context(|| format!("open {}", f.display()))?;
        match panpak_core::interp::to_farm(&file, SYSTEM_LOADER, FARM_LOADER)
            .with_context(|| format!("rewrite the interpreter of {}", rel.display()))?
        {
            panpak_core::interp::ToFarm::Rewritten => programs += 1,
            panpak_core::interp::ToFarm::Other(other) => bail!(
                "{}: its interpreter is {other}, not the loader of the build image ({SYSTEM_LOADER}): the build cannot point it at {FARM_LOADER}",
                rel.display()
            ),
            _ => {}
        }
    }
    Ok((n, programs))
}

/// Write in every program and library of the tree where its own libraries are (`run_path`), with the `patchelf` of the image. In the view the library path of the runtime is
/// looked at first, so nothing changes there; the families that the start takes from one side (`.panpak/`) are left to it, and to the system outside.
fn run_paths(i: &Inputs) -> Result<()> {
    for (path, files) in run_path_groups(i.tree)? {
        for chunk in files.chunks(200) {
            let mut argv = vec!["patchelf", "--set-rpath", &path];
            argv.extend(chunk.iter().map(String::as_str));
            sandbox_run(i, &argv, "patchelf")?;
        }
    }
    Ok(())
}

/// The files of the tree by the library path that each one gets. A file that cannot be read, or that starts with another loader than the system's, stops the build.
fn run_path_groups(tree: &Path) -> Result<BTreeMap<String, Vec<String>>> {
    use panpak_core::abi::SYSTEM_LOADER;
    let mut files = Vec::new();
    walk_files(tree, &mut files);
    files.sort();
    let mut folders: BTreeMap<String, BTreeSet<PathBuf>> = BTreeMap::new();
    let mut moved = BTreeSet::new();
    library_names(tree, Path::new(""), &mut folders, &mut moved)?;
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in files.iter().filter(|f| is_elf(f)) {
        let rel = f.strip_prefix(tree).unwrap_or(f);
        if panpak_core::abi::in_reserved(rel) {
            continue;
        }
        if let Some(l) = panpak_core::interp::read(&std::fs::File::open(f)?)? {
            let l = String::from_utf8_lossy(&l.path).into_owned();
            ensure!(l == SYSTEM_LOADER, "{}: its interpreter is {l}, not the loader of the system ({SYSTEM_LOADER}): it would not start outside the isolated view", rel.display());
        }
        let src = panpak_core::elfsym::FileSource::open(f)?;
        let Some(links) = panpak_core::elfsym::dynamic_links_of(src) else {
            // A static program, or a file without section headers, which is read whole.
            ensure!(
                f.metadata()?.len() <= 1 << 30,
                "{}: too large to be read",
                rel.display()
            );
            let needs =
                panpak_core::elf_needs(f).with_context(|| format!("read {}", rel.display()))?;
            ensure!(
                needs.is_empty(),
                "{}: its library path cannot be written (no section headers)",
                rel.display()
            );
            continue;
        };
        let old = if links.runpath.is_empty() {
            &links.rpath
        } else {
            &links.runpath
        };
        // A static program that can be loaded anywhere has a dynamic section too, and nothing to find.
        if links.needs.is_empty() && old.is_empty() {
            continue;
        }
        for n in &links.needs {
            // The loader takes a name with a slash as a path, from the folder where the person starts the app.
            ensure!(!n.contains('/'), "{}: it needs the library {n} by its path: link it with a library that has a name (SONAME)", rel.display());
            ensure!(!moved.contains(n), "{}: it needs {n}, which is a link to a file of another folder: outside the isolated view that file would not find its own libraries. Install the file itself there", rel.display());
        }
        let path = run_path(tree, rel, old, &links.needs, &folders);
        groups
            .entry(path)
            .or_default()
            .push(format!("/tree/{}", rel.display()));
    }
    Ok(groups)
}

/// The folders of the tree that have each file name. The names of links that lead to another folder go to `moved`: the loader takes `$ORIGIN` from the path that it opened, not
/// from where the file is. A folder whose name cannot stand in a library path is left out.
fn library_names(
    tree: &Path,
    rel: &Path,
    out: &mut BTreeMap<String, BTreeSet<PathBuf>>,
    moved: &mut BTreeSet<String>,
) -> Result<()> {
    for e in std::fs::read_dir(tree.join(rel))? {
        let e = e?;
        let at = rel.join(e.file_name());
        let name = e.file_name().to_string_lossy().into_owned();
        let kind = e.file_type()?;
        if kind.is_dir() {
            if !panpak_core::abi::in_reserved(&at) && in_a_library_path(&at) {
                library_names(tree, &at, out, moved)?;
            }
            continue;
        }
        if kind.is_symlink() {
            let Some(to) = std::fs::canonicalize(e.path()).ok().filter(|t| t.is_file()) else {
                continue;
            };
            if to.parent() != Some(&*std::fs::canonicalize(tree.join(rel))?) {
                moved.insert(name);
                continue;
            }
        }
        out.entry(name).or_default().insert(rel.to_path_buf());
    }
    Ok(())
}

/// `:` ends a folder of a library path and `$` starts a name that the loader replaces.
fn in_a_library_path(p: &Path) -> bool {
    !p.to_string_lossy().contains([':', '$'])
}

/// The library path of the file `rel`, each folder relative to its own (`$ORIGIN`): the folders of the tree that its build wrote in it (`/usr` is the root of the tree), those that
/// have a library it needs, and `lib/`. Every other folder of the old path is dropped: one of the build, of the system, or of where the person starts the app.
fn run_path(
    tree: &Path,
    rel: &Path,
    old: &[String],
    needs: &[String],
    folders: &BTreeMap<String, BTreeSet<PathBuf>>,
) -> String {
    let from = rel.parent().unwrap_or(Path::new(""));
    let mut dirs: Vec<PathBuf> = Vec::new();
    for o in old {
        let at = match (
            o.strip_prefix("$ORIGIN")
                .or_else(|| o.strip_prefix("${ORIGIN}")),
            o.strip_prefix("/usr/"),
        ) {
            (Some(r), _) if r.is_empty() || r.starts_with('/') => {
                inside(&from.join(r.trim_start_matches('/')))
            }
            (None, Some(r)) => inside(Path::new(r)),
            _ => None,
        };
        if let Some(d) = at.filter(|d| {
            in_a_library_path(d) && tree.join(d).is_dir() && !panpak_core::abi::in_reserved(d)
        }) {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    let lib = PathBuf::from("lib");
    for has in needs.iter().filter_map(|n| folders.get(n)) {
        if !dirs.iter().any(|d| has.contains(d)) {
            let own = has
                .get(from)
                .or_else(|| has.get(&lib))
                .or_else(|| has.first());
            dirs.extend(own.cloned());
        }
    }
    if !dirs.contains(&lib) {
        dirs.push(lib);
    }
    let up = "../".repeat(from.components().count());
    let one = |d: &PathBuf| match d == from {
        true => "$ORIGIN".to_string(),
        false => format!("$ORIGIN/{up}{}", d.display()),
    };
    dirs.iter().map(one).collect::<Vec<_>>().join(":")
}

/// `p`, a path from the root of the tree, without `.` and `..`: `None` when it leaves the tree.
fn inside(p: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::Normal(n) => out.push(n),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The folder of the translations that a program or a library of the build image has compiled into it (`bindtextdomain`), and the same folder
/// in the tree, as `/t` shows it in the view (PANPAK-FORMAT.md §7.4): the same length, so the rest of the file stays where it is.
const LOCALEDIR: &str = "/usr/share/locale";
const TREE_LOCALEDIR: &str = "/t/./share/locale";

/// The translation domains named by `bytes` among `domains`: a string that is a domain, or that ends with one after `:` or `/` (the linker may
/// keep one string for `gnome-text-editor` and `help:gnome-text-editor`). Names of fewer than 4 bytes are not taken: `ld` or `xz` end many
/// strings that are not domains. A domain named by chance only adds its `.mo` files to the tree; a file that names none is left as it is.
fn domains_named(bytes: &[u8], domains: &BTreeSet<String>) -> BTreeSet<String> {
    let strings: BTreeSet<&[u8]> = bytes.split(|b| *b == 0).filter(|s| !s.is_empty()).collect();
    domains
        .iter()
        .filter(|d| d.len() >= 4)
        .filter(|d| {
            let d = d.as_bytes();
            strings.iter().any(|s| {
                s.ends_with(d)
                    && (s.len() == d.len() || matches!(s[s.len() - d.len() - 1], b':' | b'/'))
            })
        })
        .cloned()
        .collect()
}

/// The translations of the programs and libraries of the tree (PANPAK-FORMAT.md §7.4). gettext looks for them only in the folder compiled into
/// the file, `/usr/share/locale`, which in the view is the system's. For every ELF file of the tree (not the reserved folders) that names a
/// translation domain of the tree or of the image: its `.mo` files of the image are copied to the tree's `share/locale`, and its folder is
/// rewritten to `/t/./share/locale`, in place. A file that has the path, as a string that ends with a NUL byte, must have it exactly once;
/// otherwise the error names the file and the number of times. A file without the path, or that names no domain with a `.mo`, is left as it
/// is (it finds the system's, as before). One `.mo` file of each domain copied goes in `origin`, for the copyright file of its package
/// (step 8). Returns the files rewritten, and the `.mo` files copied with their bytes.
fn translations_to_tree(
    root: &Path,
    tree: &Path,
    origin: &mut BTreeMap<String, PathBuf>,
) -> Result<(usize, usize, u64)> {
    let mo_in = |dir: &Path| -> BTreeMap<String, Vec<PathBuf>> {
        let mut out: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        let Ok(langs) = std::fs::read_dir(dir) else {
            return out;
        };
        for l in langs.flatten() {
            let Ok(rd) = std::fs::read_dir(l.path().join("LC_MESSAGES")) else {
                continue;
            };
            for f in rd.flatten() {
                let p = f.path();
                if let Some(d) = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".mo"))
                {
                    out.entry(d.to_string()).or_default().push(p);
                }
            }
        }
        out
    };
    let image = mo_in(&root.join(LOCALEDIR.trim_start_matches('/')));
    let own = mo_in(&tree.join("share/locale"));
    let domains: BTreeSet<String> = image.keys().chain(own.keys()).cloned().collect();
    let needle = [LOCALEDIR.as_bytes(), b"\0"].concat();
    let mut files = Vec::new();
    walk_files(tree, &mut files);
    files.sort();
    let (mut rewritten, mut copied, mut bytes) = (0, 0, 0u64);
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for f in files.iter().filter(|f| is_elf(f)) {
        let rel = f.strip_prefix(tree).unwrap_or(f);
        if panpak_core::abi::in_reserved(rel) {
            continue;
        }
        let mut data = std::fs::read(f).with_context(|| format!("read {}", f.display()))?;
        let at: Vec<usize> = data
            .windows(needle.len())
            .enumerate()
            .filter(|(_, w)| *w == needle.as_slice())
            .map(|(i, _)| i)
            .collect();
        if at.is_empty() {
            continue;
        }
        let named = domains_named(&data, &domains);
        if named.is_empty() {
            continue;
        }
        ensure!(
            at.len() == 1,
            "{}: the path {LOCALEDIR} is found {} times, not once: the build cannot point it at {TREE_LOCALEDIR}",
            rel.display(),
            at.len()
        );
        data[at[0]..at[0] + LOCALEDIR.len()].copy_from_slice(TREE_LOCALEDIR.as_bytes());
        std::fs::write(f, &data).with_context(|| format!("write {}", f.display()))?;
        rewritten += 1;
        wanted.extend(named);
    }
    let src = root.join(LOCALEDIR.trim_start_matches('/'));
    for d in &wanted {
        for p in image.get(d).into_iter().flatten() {
            let rel = p.strip_prefix(&src).unwrap_or(p);
            let dst = tree.join("share/locale").join(rel);
            if dst.exists() {
                continue;
            }
            ensure_dirs(tree, dst.parent().unwrap_or(tree))?;
            copy_file(p, &dst)?;
            std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o644))?;
            copied += 1;
            bytes += dst.metadata().map(|m| m.len()).unwrap_or(0);
            origin.entry(format!("{d}.mo")).or_insert_with(|| p.clone());
        }
    }
    Ok((rewritten, copied, bytes))
}

fn sandbox_run(i: &Inputs, argv: &[&str], what: &str) -> Result<()> {
    sandbox::Run::new(i.root, i.shim, argv)
        .bind(i.tree, "/tree", true)
        .run_logged(i.log, what)
}

pub fn collect(i: &Inputs) -> Result<Collected> {
    let r = i.recipe;
    let tk = toolkit(
        r.collect
            .as_ref()
            .and_then(|c| c.toolkit.as_deref())
            .unwrap_or("none"),
    )?;
    let mut notes = Vec::new();
    // 1. What the build installed: /usr becomes the root of the tree (the program in bin/, its data in share/).
    let usr = i.destdir.join("usr");
    ensure!(
        usr.is_dir(),
        "the build installed nothing under /usr (DESTDIR={}): make the prefix /usr",
        i.destdir.display()
    );
    for e in std::fs::read_dir(i.destdir)?.flatten() {
        if e.file_name() != "usr" {
            notes.push(format!(
                "ignored {} of the installed files (only /usr goes into the package)",
                Path::new("/").join(e.file_name()).display()
            ));
        }
    }
    let _ = std::fs::remove_dir_all(i.tree);
    copy_tree(&usr, i.tree)?;
    let entry = i.tree.join(&r.app.entry);
    ensure!(
        entry.is_file() && is_elf(&entry),
        "the entry {} is not in the installed files, or is not a program (an ELF file)",
        r.app.entry
    );
    // What the recipe leaves out (globs of paths of the tree, `*` crosses folders).
    if let Some(c) = &r.collect {
        if !c.exclude.is_empty() {
            let mut all = Vec::new();
            walk_files(i.tree, &mut all);
            for f in all {
                let rel = f
                    .strip_prefix(i.tree)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                if c.exclude.iter().any(|g| glob(g, &rel)) {
                    std::fs::remove_file(&f)?;
                }
            }
        }
    }
    // 2. The toolkit: plugins and data from the image, read through it (`treefs`, `RESOLVE_IN_ROOT`): an absolute link of the image starts again
    // at its root and a `..` stops there, so no file of the machine that builds goes into the package. The image is opened here once: a system
    // call filter that refuses openat2 is PANPAK-E2010 now, not "missing" in the later steps (`lib_dirs`, `find_lib`), which take any failure as a missing file.
    let image = panpak_core::treefs::Tree::open_in_root(i.root)?;
    let mut seeds_extra: Vec<PathBuf> = Vec::new();
    let x11 = wants_x11(r);
    for (from, to, pats) in tk.plugins.iter().copied().chain(x11_categories(tk, x11)) {
        let pats = plugin_patterns(tk, to, pats, x11);
        seeds_extra.extend(copy_plugins(&image, from, &pats, i.tree, &i.tree.join(to))?);
    }
    let collect_data = r
        .collect
        .as_ref()
        .map(|c| c.data.clone())
        .unwrap_or_default();
    for (from, to) in tk
        .data
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .chain(
            collect_data
                .iter()
                .map(|d| (d.trim_start_matches("share/").to_string(), d.clone())),
        )
    {
        if let Some(src) = image_data_folder(&image, &from) {
            let dst = i.tree.join(&to);
            ensure_dirs(i.tree, dst.parent().unwrap_or(i.tree))?;
            copy_tree(&src, &dst)?;
        } else if collect_data.contains(&to) {
            bail!("collect.data {to}: /usr/share/{from} is not in the build image (add its package to build.packages)");
        }
    }
    // 3. The libraries: the closure of DT_NEEDED over every ELF file of the tree.
    let dirs = lib_dirs(i.root);
    let prefer = r
        .collect
        .as_ref()
        .map(|c| c.prefer_host.clone())
        .unwrap_or_default();
    let preferred = |n: &str| prefer.iter().any(|g| panpak_core::abi::glob_match(g, n));
    // Only the libraries that every supported system has by default are left to it (list 1a, `system_only`). The libglvnd dispatchers are not: the launch takes
    // them all from the system when it has all of them, otherwise all from the package, so the package carries the whole family when the tree asks
    // for one of them (PANPAK-FORMAT.md §7, addition 1b).
    let host_wins = |n: &str| panpak_core::abi::system_only(n) || preferred(n);
    let mut glvnd_added = false;
    let libdir = i.tree.join("lib");
    ensure_dirs(i.tree, &libdir)?;
    let mut have: BTreeSet<String> =
        panpak_core::abi::bundled_libs(&panpak_core::treefs::Tree::open(i.tree)?)
            .keys()
            .cloned()
            .collect();
    let mut origin: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut files = Vec::new();
    walk_files(i.tree, &mut files);
    let mut todo: Vec<PathBuf> = files.into_iter().filter(|p| is_elf(p)).collect();
    let (mut libs, mut bytes) = (0usize, 0u64);
    let mut unfound: Vec<(String, PathBuf)> = Vec::new();
    let mut wayland_asked = false;
    while let Some(f) = todo.pop() {
        let info =
            panpak_core::read_elf_info(&f).with_context(|| format!("read {}", f.display()))?;
        // Where the loader of the image would have looked first: the RUNPATH of the file, `$ORIGIN` being the folder the file came from in the image.
        let from_dir = f
            .file_name()
            .and_then(|n| origin.get(n.to_string_lossy().as_ref()))
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| f.parent().unwrap_or(i.tree).to_path_buf());
        let mut search: Vec<PathBuf> = info
            .runpath
            .iter()
            .map(|r| {
                let r = r.replace("${ORIGIN}", "$ORIGIN");
                match r.strip_prefix("$ORIGIN") {
                    Some(rest) => from_dir
                        .join(rest.trim_start_matches('/'))
                        .strip_prefix(i.root)
                        .map(|p| Path::new("/").join(p))
                        .unwrap_or_default(),
                    None => PathBuf::from(r),
                }
            })
            .filter(|p| p.is_absolute())
            .collect();
        search.extend(dirs.iter().cloned());
        let by = f.strip_prefix(i.tree).unwrap_or(&f).to_path_buf();
        let wanted = wanted_libraries(&by, info.needs, &mut glvnd_added, &have, &preferred, |g| {
            find_lib(i.root, &dirs, g).is_some()
        })?;
        for n in wanted {
            wayland_asked |= panpak_core::abi::WAYLAND_FAMILY.contains(&n.as_str());
            if have.contains(&n) || host_wins(&n) {
                continue;
            }
            let Some(real) = find_lib(i.root, &search, &n) else {
                // Said after the loop: it is an error only if a program of the tree needs it; a module that asks for a library that the image does not have is
                // "not available" (the report of the modules, made by `pack`).
                unfound.push((n, f.strip_prefix(i.tree).unwrap_or(&f).to_path_buf()));
                continue;
            };
            let dst = libdir.join(&n);
            copy_file(&real, &dst)?;
            std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755))?;
            bytes += dst.metadata().map(|m| m.len()).unwrap_or(0);
            libs += 1;
            have.insert(n.clone());
            origin.insert(n, real);
            todo.push(dst);
        }
    }
    // The Wayland family of the image, when a file of the tree asks for a member: the start takes it from one side, the package's or the system's
    // (PANPAK-FORMAT.md §7.7).
    // Not when `collect.prefer_host` names a member: the whole family then comes from the system.
    if wayland_asked
        && !panpak_core::abi::WAYLAND_FAMILY
            .iter()
            .any(|n| preferred(n))
    {
        let n = copy_wayland(i.root, &dirs, i.tree, &mut origin)?;
        libs += n;
    }
    if !unfound.is_empty() {
        let mut files = Vec::new();
        walk_files(i.tree, &mut files);
        let mut elfs = Vec::new();
        for p in files.iter().filter(|p| is_elf(p)) {
            let Ok(rel) = p.strip_prefix(i.tree) else {
                continue;
            };
            elfs.push(panpak_core::modules::ElfFile {
                path: rel.display().to_string(),
                is_program: panpak_core::libpath::is_program(p),
                needs: panpak_core::elf_needs(p).unwrap_or_default(),
            });
        }
        // Every program counts as main here: a library that the build image lacks is added to it (build.packages), whichever program asks for it.
        let report = panpak_core::modules::make(
            &elfs,
            &panpak_core::abi::bundled_libs(&panpak_core::treefs::Tree::open(i.tree)?),
            &[],
        );
        for (n, by) in &unfound {
            if report.required.contains(n) {
                bail!("{} needs {n}, which is not in the build image: add the package that has it to build.packages, or list it in collect.prefer_host", by.display());
            }
        }
        let mut names: Vec<&str> = unfound.iter().map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        notes.push(format!("{} libraries that only modules ask for are not in the build image and are not in the package (the modules that ask for them will not load): {}", names.len(), names.join(", ")));
    }
    // 4. A plugin that a linked module needs must be there.
    let x11_requires: &[(&str, &str, &str)] = if x11 && tk.name == "qt6" {
        &[(
            "libQt6Core.so",
            "plugins/platforms/libqxcb.so",
            "libqt6gui6",
        )]
    } else {
        &[]
    };
    for (lib, plugin, package) in tk.requires.iter().chain(x11_requires) {
        if have.iter().any(|n| n.starts_with(lib)) && !i.tree.join(plugin).exists() {
            bail!("the app links {lib} but {plugin} is not in the package: install {package} in the build image (build.packages) and build again");
        }
    }
    // 5. The loader modules that GDK-Pixbuf opens by name.
    let mut needs = Vec::new();
    if tk.name == "gtk4" {
        let ldir = i.tree.join("lib/gdk-pixbuf/loaders");
        let mut mods: Vec<String> = std::fs::read_dir(&ldir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".so"))
            .collect();
        mods.sort();
        if !mods.is_empty() {
            let q = "/usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders";
            let mut argv = vec![q.to_string()];
            argv.extend(
                mods.iter()
                    .map(|m| format!("/tree/lib/gdk-pixbuf/loaders/{m}")),
            );
            let a: Vec<&str> = argv.iter().map(String::as_str).collect();
            let o = sandbox::Run::new(i.root, i.shim, &a)
                .bind(i.tree, "/tree", false)
                .output()?;
            ensure!(
                o.status.success(),
                "gdk-pixbuf-query-loaders failed: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            // The modules are named by file name only: the loader finds them through the library path of the runtime (they are in `abi.needs`).
            let text =
                String::from_utf8_lossy(&o.stdout).replace("/tree/lib/gdk-pixbuf/loaders/", "");
            write_file(
                i.tree,
                &i.tree.join("lib/gdk-pixbuf/loaders.cache"),
                text.as_bytes(),
            )?;
            needs.extend(mods);
        }
        if i.tree.join("share/glib-2.0/schemas").is_dir() {
            sandbox_run(
                i,
                &["glib-compile-schemas", "/tree/share/glib-2.0/schemas"],
                "glib-compile-schemas",
            )?;
        }
    }
    // 6. Strip the ELF files.
    let mut elfs = Vec::new();
    walk_files(i.tree, &mut elfs);
    let elfs: Vec<String> = elfs
        .into_iter()
        .filter(|p| is_elf(p))
        .filter_map(|p| {
            p.strip_prefix(i.tree)
                .ok()
                .map(|r| format!("/tree/{}", r.display()))
        })
        .collect();
    for chunk in elfs.chunks(200) {
        let mut argv = vec!["strip", "--strip-unneeded", "--"];
        argv.extend(chunk.iter().map(String::as_str));
        if let Err(e) = sandbox_run(i, &argv, "strip") {
            notes.push(format!(
                "strip failed for some files (kept as they are): {}",
                e.to_string().lines().next().unwrap_or("")
            ));
        }
    }
    // 6b. The glibc family of the image and the interpreters of the programs, after the strip so that the files of the family are those of the
    // image (but for the gconv paths) and the interpreters are written last.
    if i.own_glibc {
        let (n, _) = copy_glibc(i.root, &dirs, i.tree, &mut origin)?;
        libs += n;
        // 6c. The translations: the programs and libraries that name a translation domain look for it in the tree, with the `.mo` files of the image.
        let (files, mo, mo_bytes) = translations_to_tree(i.root, i.tree, &mut origin)?;
        if files > 0 {
            notes.push(format!(
                "translations: {mo} .mo files copied from the image ({mo_bytes} bytes); {files} files now look for them in the tree"
            ));
        }
    } else {
        // Nothing of `/t`, which only the view has. Outside it no variable names the libraries of the package either, so each file says where they are.
        run_paths(i)?;
    }
    // 7. Icons.
    let mut icons = Vec::new();
    if let Some(d) = &r.desktop {
        if let Some(svg) = &d.icon_svg {
            ensure!(
                i.tree.join(svg).is_file(),
                "desktop.icon_svg {svg} is not in the installed files"
            );
            for s in r.sizes() {
                let dir = format!("share/icons/hicolor/{s}x{s}/apps");
                ensure_dirs(i.tree, &i.tree.join(&dir))?;
                let out = format!("/tree/{dir}/{}.png", r.app.id);
                sandbox_run(
                    i,
                    &[
                        "rsvg-convert",
                        "-w",
                        &s.to_string(),
                        "-h",
                        &s.to_string(),
                        "-o",
                        &out,
                        &format!("/tree/{svg}"),
                    ],
                    "rsvg-convert",
                )?;
                icons.push(format!("{dir}/{}.png", r.app.id));
            }
        } else {
            for p in &d.icons_png {
                ensure!(
                    i.tree.join(p).is_file(),
                    "desktop.icons_png {p} is not in the installed files"
                );
                icons.push(p.clone());
            }
        }
    }
    // 7b. The cache of every icon theme (`icon-theme.cache`) is made by `pack`, in Rust, for any package (`panpak_core::iconcache`): nothing to run here.
    // 8. License files of the source, and the copyright files of the image packages the libraries came from.
    let lic_dir = i.tree.join("share/licenses").join(&r.app.id);
    if let Some(l) = &r.license {
        if let Some(spdx) = &l.spdx {
            write_file(
                i.tree,
                &lic_dir.join("SPDX"),
                format!("SPDX-License-Identifier: {spdx}\n").as_bytes(),
            )?;
        }
        for f in &l.files {
            let from = i.source.join(f);
            ensure!(from.is_file(), "license.files: {f} is not in the source");
            ensure_dirs(i.tree, &lic_dir)?;
            copy_file(&from, &lic_dir.join(Path::new(f).file_name().unwrap()))?;
        }
        if l.bundled.as_deref() == Some("auto") && !origin.is_empty() {
            let paths: Vec<String> = origin
                .values()
                .filter_map(|p| p.strip_prefix(i.root).ok())
                .map(|p| format!("/{}", p.display()))
                .collect();
            let mut argv = vec!["dpkg", "-S"];
            argv.extend(paths.iter().map(String::as_str));
            let o = sandbox::Run::new(i.root, i.shim, &argv).output()?;
            let mut pkgs: BTreeSet<String> = BTreeSet::new();
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                if let Some((p, _)) = line.split_once(": ") {
                    pkgs.insert(p.split(':').next().unwrap_or(p).to_string());
                }
            }
            for p in pkgs {
                let c = i.root.join("usr/share/doc").join(&p).join("copyright");
                if c.is_file() {
                    let d = lic_dir.join("bundled");
                    ensure_dirs(i.tree, &d)?;
                    copy_file(&c, &d.join(format!("{p}.copyright")))?;
                }
            }
        }
    }
    // 9. The `[env]` table: the toolkit's, then the recipe's (which wins).
    let mut env = toolkit_env(tk, x11);
    for (k, v) in r.env.iter().flatten() {
        env.insert(k.clone(), v.clone());
    }
    let _ = seeds_extra;
    // 10. The MIME types of the menu entry: the recipe, or the `MimeType` of the app'"'"'s own `.desktop` file.
    let mime_types = match r.desktop.as_ref().and_then(|d| d.mime_types.clone()) {
        Some(list) => list,
        None => {
            let f = i
                .tree
                .join("share/applications")
                .join(format!("{}.desktop", r.app.id));
            let text = match std::fs::symlink_metadata(&f) {
                Ok(m) if m.file_type().is_file() && m.len() <= 1 << 20 => {
                    std::fs::read_to_string(&f).unwrap_or_default()
                }
                _ => String::new(),
            };
            let (keep, left) = panpak_core::mime_types_from_desktop(&desktop_mime_value(&text));
            for l in left {
                notes.push(format!("MimeType of {}.desktop, not copied: {l}", r.app.id));
            }
            keep
        }
    };
    Ok(Collected {
        env,
        needs,
        icons,
        mime_types,
        libs,
        bytes,
        notes,
    })
}

/// The value of `MimeType=` in the group `[Desktop Entry]` of a `.desktop` file; empty when there is none.
pub fn desktop_mime_value(text: &str) -> String {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry {
            if let Some(v) = line.strip_prefix("MimeType=") {
                return v.to_string();
            }
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_translations_are_looked_for_in_the_tree_with_the_mo_files_of_the_image() {
        let base = std::env::temp_dir().join(format!("panpak-locale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, tree) = (base.join("image"), base.join("tree"));
        let elf = |parts: &[&str]| -> Vec<u8> {
            let mut b = b"\x7fELF head\0".to_vec();
            for p in parts {
                b.extend_from_slice(p.as_bytes());
                b.push(0);
            }
            b
        };
        let put = |p: &Path, b: &[u8]| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        };
        // The image has the .mo of GTK in two languages, and one of a domain that nothing of the tree names.
        for (lang, d) in [("it", "gtk40"), ("de", "gtk40"), ("it", "unused")] {
            put(
                &root.join(format!("usr/share/locale/{lang}/LC_MESSAGES/{d}.mo")),
                d.as_bytes(),
            );
        }
        // The app installed its own .mo in the tree.
        put(&tree.join("share/locale/it/LC_MESSAGES/myapp.mo"), b"app");
        let loc = "/usr/share/locale";
        // The linker kept one string for the domain and a longer one that ends with it.
        put(&tree.join("bin/app"), &elf(&[loc, "help:myapp"]));
        put(&tree.join("lib/libgtk-4.so.1"), &elf(&["gtk40", loc]));
        // A library that names no domain with a .mo, a file that is not ELF, a file of a reserved folder: left as they are.
        put(
            &tree.join("lib/libother.so.1"),
            &elf(&[loc, "nodomain", loc]),
        );
        // A domain of the app, without the path (built with another prefix): left as it is.
        put(
            &tree.join("bin/helper"),
            &elf(&["/opt/app/share/locale", "myapp"]),
        );
        // A domain at the end of another word, or a short one, is not a domain: `xz` is in the image, `gst_element_factory_make` ends with `make`.
        put(&root.join("usr/share/locale/it/LC_MESSAGES/xz.mo"), b"xz");
        put(
            &root.join("usr/share/locale/it/LC_MESSAGES/make.mo"),
            b"make",
        );
        put(
            &tree.join("lib/libwords.so.1"),
            &elf(&[loc, "xz", "gst_element_factory_make"]),
        );
        put(
            &tree.join("share/doc/readme"),
            format!("{loc}\0gtk40\0").as_bytes(),
        );
        put(
            &tree.join(".panpak/glibc/libc.so.6"),
            &elf(&[loc, "libc", "gtk40"]),
        );
        let mut origin = BTreeMap::new();
        let (files, mo, bytes) = translations_to_tree(&root, &tree, &mut origin).unwrap();
        assert_eq!((files, mo, bytes), (2, 2, 10));
        assert_eq!(
            std::fs::read(tree.join("bin/helper")).unwrap(),
            elf(&["/opt/app/share/locale", "myapp"])
        );
        // One .mo of each domain copied from the image, for the copyright file of its package; the app's own is not the image's.
        assert_eq!(origin.keys().collect::<Vec<_>>(), ["gtk40.mo"]);
        assert!(origin["gtk40.mo"].starts_with(&root));
        let to = "/t/./share/locale";
        assert_eq!(
            std::fs::read(tree.join("bin/app")).unwrap(),
            elf(&[to, "help:myapp"])
        );
        assert_eq!(
            std::fs::read(tree.join("lib/libgtk-4.so.1")).unwrap(),
            elf(&["gtk40", to])
        );
        assert_eq!(
            std::fs::read(tree.join("lib/libother.so.1")).unwrap(),
            elf(&[loc, "nodomain", loc])
        );
        assert_eq!(
            std::fs::read(tree.join("lib/libwords.so.1")).unwrap(),
            elf(&[loc, "xz", "gst_element_factory_make"])
        );
        assert!(!tree.join("share/locale/it/LC_MESSAGES/xz.mo").exists());
        assert_eq!(
            std::fs::read(tree.join(".panpak/glibc/libc.so.6")).unwrap(),
            elf(&[loc, "libc", "gtk40"])
        );
        assert!(std::fs::read(tree.join("share/doc/readme"))
            .unwrap()
            .starts_with(loc.as_bytes()));
        for lang in ["it", "de"] {
            assert_eq!(
                std::fs::read(tree.join(format!("share/locale/{lang}/LC_MESSAGES/gtk40.mo")))
                    .unwrap(),
                b"gtk40"
            );
        }
        assert!(!tree.join("share/locale/it/LC_MESSAGES/unused.mo").exists());
        assert_eq!(
            std::fs::read(tree.join("share/locale/it/LC_MESSAGES/myapp.mo")).unwrap(),
            b"app"
        );
        // Twice in a file that names a domain: the build stops and says where.
        put(&tree.join("lib/libtwice.so.1"), &elf(&[loc, "gtk40", loc]));
        let e = translations_to_tree(&root, &tree, &mut origin)
            .unwrap_err()
            .to_string();
        assert!(
            e.starts_with(
                "lib/libtwice.so.1: the path /usr/share/locale is found 2 times, not once"
            ),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_gconv_paths_of_the_family_point_at_the_farm_and_stop_the_build_unless_found_once() {
        let dir = "/usr/lib/x86_64-linux-gnu/gconv";
        let cache = "/usr/lib/x86_64-linux-gnu/gconv/gconv-modules.cache";
        let libc = |parts: &[&str]| -> Vec<u8> {
            let mut b = b"\x7fELF head\0".to_vec();
            for p in parts {
                b.extend_from_slice(p.as_bytes());
                b.push(0);
                b.extend_from_slice(b"other\0");
            }
            b
        };
        let mut b = libc(&[dir, cache]);
        let len = b.len();
        gconv_to_farm(&mut b, "libc.so.6", dir).unwrap();
        assert_eq!(b.len(), len);
        let want = libc(&[
            &format!("/t/.farm/gconv{}", "\0".repeat(dir.len() - 14)),
            &format!(
                "/t/.farm/gconv/gconv-modules.cache{}",
                "\0".repeat(cache.len() - 34)
            ),
        ]);
        assert_eq!(b, want);
        // Zero times (the other folder of AlmaLinux), and twice.
        for (parts, path, times) in [
            (vec![cache], dir, 0),
            (vec![dir, dir, cache], dir, 2),
            (vec![dir], cache, 0),
        ] {
            let e = gconv_to_farm(&mut libc(&parts), "libc.so.6", dir)
                .unwrap_err()
                .to_string();
            assert!(
                e.starts_with(&format!(
                    "libc.so.6: the path {path} is found {times} times"
                )),
                "{e}"
            );
        }
    }

    #[test]
    fn the_run_path_leads_to_the_libraries_of_the_tree() {
        let tree = std::env::temp_dir().join(format!("panpak-runpath-{}", std::process::id()));
        for f in [
            "bin/app",
            "lib/liba.so.1",
            "lib/libc.so.6",
            "lib/app/libprivate.so",
            "lib/qt6/plugins/p.so",
            "lib/a:b/libodd.so",
            "lib/app/libreal.so.1.2",
        ] {
            std::fs::create_dir_all(tree.join(f).parent().unwrap()).unwrap();
            std::fs::write(tree.join(f), "x").unwrap();
        }
        std::os::unix::fs::symlink("app/libreal.so.1.2", tree.join("lib/libmoved.so.1")).unwrap();
        std::os::unix::fs::symlink("libreal.so.1.2", tree.join("lib/app/libreal.so.1")).unwrap();
        let (mut folders, mut moved) = (BTreeMap::new(), BTreeSet::new());
        library_names(&tree, Path::new(""), &mut folders, &mut moved).unwrap();
        assert_eq!(moved, BTreeSet::from(["libmoved.so.1".to_string()]));
        let of = |rel: &str, old: &[&str], needs: &[&str]| {
            let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
            run_path(&tree, Path::new(rel), &s(old), &s(needs), &folders)
        };
        assert_eq!(of("bin/app", &[], &["liba.so.1"]), "$ORIGIN/../lib");
        assert_eq!(of("app", &[], &[]), "$ORIGIN/lib");
        assert_eq!(of("lib/liba.so.1", &[], &["libm.so.6"]), "$ORIGIN");
        assert_eq!(
            of("lib/qt6/plugins/p.so", &[], &["liba.so.1"]),
            "$ORIGIN/../../../lib"
        );
        // A private folder, named by the build or not.
        for old in [
            &["$ORIGIN/../lib/app"][..],
            &["/usr/lib/app"],
            &["${ORIGIN}/../lib/./app/"],
            &[],
        ] {
            assert_eq!(
                of("bin/app", old, &["libprivate.so", "liba.so.1"]),
                "$ORIGIN/../lib/app:$ORIGIN/../lib"
            );
        }
        assert_eq!(
            of("bin/app", &[], &["libreal.so.1"]),
            "$ORIGIN/../lib/app:$ORIGIN/../lib"
        );
        assert_eq!(
            of("bin/app", &["/usr/lib/a:b"], &["libodd.so"]),
            "$ORIGIN/../lib"
        );
        // Nothing of the build, of the system, of the folder of the start or out of the tree is kept.
        let bad = [
            "",
            ".",
            "lib",
            "/work/build",
            "/usr/lib/x86_64-linux-gnu",
            "$ORIGIN/../../lib",
            "$ORIGINAL/lib",
            "$LIB",
            "/usr/../lib",
        ];
        assert_eq!(of("bin/app", &bad, &["libc.so.6"]), "$ORIGIN/../lib");
        std::fs::remove_dir_all(&tree).unwrap();
    }

    /// A library that needs `needs`, with the library path `path`.
    fn elf_linking(needs: &[&str], path: &str) -> Vec<u8> {
        let (mut strs, mut dynamic) = (vec![0u8], Vec::new());
        for (tag, s) in needs.iter().map(|n| (1u64, *n)).chain([(29, path)]) {
            dynamic.extend([tag.to_le_bytes(), (strs.len() as u64).to_le_bytes()].concat());
            strs.extend([s.as_bytes(), b"\0"].concat());
        }
        dynamic.extend([0; 16]);
        let mut b = vec![0u8; 64];
        b[..4].copy_from_slice(b"\x7fELF");
        (b[4], b[5], b[6]) = (2, 1, 1);
        let mut heads = vec![0u8; 64];
        for (kind, body, link) in [(6u32, &dynamic, 2u32), (3, &strs, 0)] {
            let mut h = [0u8; 64];
            h[4..8].copy_from_slice(&kind.to_le_bytes());
            h[0x18..0x20].copy_from_slice(&(b.len() as u64).to_le_bytes());
            h[0x20..0x28].copy_from_slice(&(body.len() as u64).to_le_bytes());
            h[0x28..0x2c].copy_from_slice(&link.to_le_bytes());
            heads.extend(h);
            b.extend(body);
        }
        let at = b.len() as u64;
        b.extend(heads);
        b[0x28..0x30].copy_from_slice(&at.to_le_bytes());
        b[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
        b[0x3c..0x3e].copy_from_slice(&3u16.to_le_bytes());
        b
    }

    #[test]
    fn every_program_and_library_gets_a_path_of_the_tree() {
        let tree = std::env::temp_dir().join(format!("panpak-paths-{}", std::process::id()));
        std::fs::create_dir_all(tree.join("bin")).unwrap();
        std::fs::create_dir_all(tree.join("lib/app")).unwrap();
        std::fs::write(
            tree.join("lib/app/libp.so"),
            elf_linking(&["libc.so.6"], ".:/work/lib"),
        )
        .unwrap();
        let program = |needs: &[&str]| {
            std::fs::write(tree.join("bin/app"), elf_linking(needs, "")).unwrap();
            run_path_groups(&tree)
        };
        let want = [
            ("$ORIGIN/../../lib", "/tree/lib/app/libp.so"),
            ("$ORIGIN/../lib/app:$ORIGIN/../lib", "/tree/bin/app"),
        ]
        .map(|(p, f)| (p.to_string(), vec![f.to_string()]));
        assert_eq!(program(&["libp.so"]).unwrap(), BTreeMap::from(want));
        // A library by its path would be looked for where the person starts the app; one behind a link to another folder would not find its own.
        let e = program(&["build/libx.so"]).unwrap_err().to_string();
        assert!(e.contains("build/libx.so"), "{e}");
        std::os::unix::fs::symlink("app/libp.so", tree.join("lib/libq.so")).unwrap();
        let e = program(&["libq.so"]).unwrap_err().to_string();
        assert!(e.contains("libq.so"), "{e}");
        std::fs::remove_dir_all(&tree).unwrap();
    }

    #[test]
    fn a_file_that_must_be_read_whole_has_a_size_limit() {
        let tree = std::env::temp_dir().join(format!("panpak-whole-{}", std::process::id()));
        std::fs::create_dir_all(&tree).unwrap();
        let f = std::fs::File::create(tree.join("app")).unwrap();
        std::io::Write::write_all(&mut &f, b"\x7fELF\x02\x01\x01").unwrap();
        // A sparse file: nothing is written on the disk, and nothing is read.
        f.set_len((1 << 30) + 1).unwrap();
        let e = run_path_groups(&tree).unwrap_err().to_string();
        assert!(e.contains("app: too large"), "{e}");
        std::fs::remove_dir_all(&tree).unwrap();
    }

    #[test]
    fn a_program_with_another_loader_stops_a_build_for_outside_the_view() {
        use panpak_core::abi::SYSTEM_LOADER;
        let tree = std::env::temp_dir().join(format!("panpak-loader-{}", std::process::id()));
        std::fs::create_dir_all(tree.join("bin")).unwrap();
        std::fs::write(tree.join("bin/app"), elf_with_interp(b"/t/.farm/loader\0")).unwrap();
        let e = run_path_groups(&tree).unwrap_err().to_string();
        assert!(
            e.contains("bin/app") && e.contains("/t/.farm/loader"),
            "{e}"
        );
        std::fs::write(
            tree.join("bin/app"),
            elf_with_interp(format!("{SYSTEM_LOADER}\0").as_bytes()),
        )
        .unwrap();
        assert!(run_path_groups(&tree).unwrap().is_empty());
        std::fs::remove_dir_all(&tree).unwrap();
    }

    /// An ELF64 whose interpreter is `interp`, as in panpak-core's tests of `interp`.
    fn elf_with_interp(interp: &[u8]) -> Vec<u8> {
        let at = 200usize;
        let mut b = vec![0u8; at];
        b[0..4].copy_from_slice(b"\x7fELF");
        (b[4], b[5], b[6]) = (2, 1, 1);
        b[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
        b[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
        b[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes());
        b[64..68].copy_from_slice(&3u32.to_le_bytes());
        b[64 + 8..64 + 16].copy_from_slice(&(at as u64).to_le_bytes());
        b[64 + 32..64 + 40].copy_from_slice(&(interp.len() as u64).to_le_bytes());
        b.extend_from_slice(interp);
        b
    }

    #[test]
    fn the_glibc_family_is_copied_and_programs_rewritten_and_links_fifos_and_a_large_libc_are_not_followed(
    ) {
        use panpak_core::abi::{loader_name, FARM_LOADER, GLIBC_DIR, SYSTEM_LOADER};
        let base = d("glibc-family");
        let (root, tree) = (base.join("image"), base.join("tree"));
        let lib = root.join("usr/lib/x86_64-linux-gnu");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(tree.join("bin")).unwrap();
        let folder = "/usr/lib/x86_64-linux-gnu/gconv";
        std::fs::write(
            lib.join("libc.so.6"),
            format!("\0{folder}\0{folder}/gconv-modules.cache\0"),
        )
        .unwrap();
        std::fs::write(lib.join(loader_name()), b"loader").unwrap();
        std::fs::write(lib.join("libthread_db.so.1"), b"debugger only").unwrap();
        std::fs::write(lib.join("ld-linux.so.2"), b"the 32-bit loader").unwrap();
        let interp = [SYSTEM_LOADER.as_bytes(), b"\0"].concat();
        std::fs::write(tree.join("bin/app"), elf_with_interp(&interp)).unwrap();
        // A link to a file outside the tree, with an interpreter that would stop the build, and a FIFO that would block a read: neither is opened.
        let outside = base.join("outside");
        std::fs::write(&outside, elf_with_interp(b"/other/loader\0")).unwrap();
        std::os::unix::fs::symlink(&outside, tree.join("bin/link")).unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(tree.join("bin/fifo"))
            .status()
            .unwrap()
            .success());
        let dirs = vec![PathBuf::from("/usr/lib/x86_64-linux-gnu")];
        let mut origin = BTreeMap::new();
        assert_eq!(
            copy_glibc(&root, &dirs, &tree, &mut origin).unwrap(),
            (2, 1)
        );
        let fam = tree.join(GLIBC_DIR);
        let mut names: Vec<String> = std::fs::read_dir(&fam)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, [loader_name(), "libc.so.6"]);
        let libc = std::fs::read(fam.join("libc.so.6")).unwrap();
        assert!(libc.windows(15).any(|w| w == b"/t/.farm/gconv\0"));
        let f = std::fs::File::open(tree.join("bin/app")).unwrap();
        assert_eq!(
            panpak_core::interp::read(&f).unwrap().unwrap().path,
            FARM_LOADER.as_bytes()
        );
        assert_eq!(
            std::fs::read(&outside).unwrap(),
            elf_with_interp(b"/other/loader\0")
        );
        // A program with another interpreter stops the build, with its name.
        std::fs::write(
            tree.join("bin/other"),
            elf_with_interp(b"/lib/ld-linux.so.2\0"),
        )
        .unwrap();
        let e = copy_glibc(&root, &dirs, &tree, &mut origin)
            .unwrap_err()
            .to_string();
        assert!(
            e.starts_with("bin/other: its interpreter is /lib/ld-linux.so.2"),
            "{e}"
        );
        // A libc.so.6 larger than the bound is not read.
        std::fs::File::create(lib.join("libc.so.6"))
            .unwrap()
            .set_len(MAX_LIBC + 1)
            .unwrap();
        let e = copy_glibc(&root, &dirs, &tree, &mut origin)
            .unwrap_err()
            .to_string();
        assert!(e.contains("more than 16777216: refused"), "{e}");
        let _ = std::fs::remove_dir_all(&base);
    }

    fn d(n: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("panpak-collect-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn toolkits_are_tables_and_the_env_they_set_is_allowed() {
        for t in TOOLKITS {
            let env: BTreeMap<String, String> = t
                .env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            panpak_core::pkgenv::check(&env).unwrap_or_else(|e| panic!("{}: {e}", t.name));
            for (from, to, _) in t.plugins {
                assert!(!to.starts_with('/') && !to.contains(".."));
                // The source is the folder of one plugin category (not the root of all of them), and the destination is named like it.
                if t.name == "qt6" {
                    assert_eq!(
                        from.rsplit('/').next(),
                        to.rsplit('/').next(),
                        "{from} -> {to}"
                    );
                }
            }
        }
        assert!(
            toolkit("gtk4").is_ok()
                && toolkit("qt6").is_ok()
                && toolkit("none").is_ok()
                && toolkit("gtk3").is_err()
        );
        // Qt: the portal theme, Wayland and SVG are required when the module that needs them is linked.
        let q = toolkit("qt6").unwrap();
        assert!(q
            .requires
            .iter()
            .any(|(_, f, p)| f.contains("xdgdesktopportal")
                && *p == "qt6-xdgdesktopportal-platformtheme"));
    }

    #[test]
    fn libraries_are_found_by_soname_in_the_image_folders() {
        let root = d("a");
        std::fs::create_dir_all(root.join("etc/ld.so.conf.d")).unwrap();
        std::fs::create_dir_all(root.join("usr/lib/x86_64-linux-gnu")).unwrap();
        std::fs::create_dir_all(root.join("opt/more")).unwrap();
        std::fs::write(
            root.join("etc/ld.so.conf"),
            "include /etc/ld.so.conf.d/*.conf\n",
        )
        .unwrap();
        std::fs::write(
            root.join("etc/ld.so.conf.d/x.conf"),
            "# a comment\n/opt/more\n",
        )
        .unwrap();
        std::fs::write(root.join("usr/lib/x86_64-linux-gnu/libreal.so.1.2.3"), b"x").unwrap();
        std::os::unix::fs::symlink(
            "libreal.so.1.2.3",
            root.join("usr/lib/x86_64-linux-gnu/libreal.so.1"),
        )
        .unwrap();
        std::fs::write(root.join("opt/more/libmore.so.2"), b"x").unwrap();
        // An absolute link is a path of the image: it leads to the image's file, never to the host's.
        std::os::unix::fs::symlink(
            "/usr/lib/x86_64-linux-gnu/libreal.so.1.2.3",
            root.join("usr/lib/x86_64-linux-gnu/libabs.so.1"),
        )
        .unwrap();
        std::fs::write(root.join("etc/passwd"), b"the image's").unwrap();
        std::os::unix::fs::symlink(
            "/etc/passwd",
            root.join("usr/lib/x86_64-linux-gnu/libevil.so.9"),
        )
        .unwrap();
        // A way up past the top stops at the top of the image; a target the image does not have is not found.
        std::os::unix::fs::symlink(
            "../../../../../../../../etc/hostname",
            root.join("usr/lib/x86_64-linux-gnu/libup.so.3"),
        )
        .unwrap();
        let dirs = lib_dirs(&root);
        assert_eq!(dirs[0], Path::new("/opt/more"));
        assert!(find_lib(&root, &dirs, "libreal.so.1")
            .unwrap()
            .ends_with("libreal.so.1.2.3"));
        assert!(find_lib(&root, &dirs, "libmore.so.2").is_some());
        assert_eq!(
            find_lib(&root, &dirs, "libabs.so.1"),
            Some(root.join("usr/lib/x86_64-linux-gnu/libreal.so.1.2.3"))
        );
        assert_eq!(
            find_lib(&root, &dirs, "libevil.so.9"),
            Some(root.join("etc/passwd"))
        );
        assert!(find_lib(&root, &dirs, "libup.so.3").is_none());
        assert!(find_lib(&root, &dirs, "libnothing.so.0").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_plugins_and_data_of_the_image_are_read_through_it() {
        let base = d("plugins");
        let root = base.join("image");
        let plug = root.join("usr/lib/plugins");
        std::fs::create_dir_all(&plug).unwrap();
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(plug.join("real.so"), b"plugin").unwrap();
        // An absolute link: in the image it is the image's /etc/passwd, never the machine's.
        std::fs::write(root.join("etc/passwd"), b"the image's").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", plug.join("abs.so")).unwrap();
        // A way up past the top stops at the top of the image, which has no such file.
        std::os::unix::fs::symlink("../../../../../../../../etc/hostname", plug.join("up.so"))
            .unwrap();
        std::fs::write(plug.join("notes.txt"), b"not a plugin").unwrap();
        let image = panpak_core::treefs::Tree::open_in_root(&root).unwrap();
        let tree = base.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        let copies = copy_plugins(
            &image,
            "/usr/lib/plugins",
            &["*.so"],
            &tree,
            &tree.join("lib/plugins"),
        )
        .unwrap();
        let names: Vec<_> = copies
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_string())
            .collect();
        assert_eq!(names, ["abs.so", "real.so"]);
        assert_eq!(
            std::fs::read(tree.join("lib/plugins/abs.so")).unwrap(),
            b"the image's"
        );
        assert_eq!(
            std::fs::read(tree.join("lib/plugins/real.so")).unwrap(),
            b"plugin"
        );
        // The data folder: an absolute link to a folder of the image is followed in the image; one to a folder only the machine has is not.
        std::fs::create_dir_all(root.join("usr/share/real-glib/schemas")).unwrap();
        std::os::unix::fs::symlink("/usr/share/real-glib", root.join("usr/share/glib-2.0"))
            .unwrap();
        std::os::unix::fs::symlink("/usr/share/doc", root.join("usr/share/hostdoc")).unwrap();
        assert_eq!(
            image_data_folder(&image, "glib-2.0"),
            Some(root.join("usr/share/real-glib"))
        );
        assert_eq!(image_data_folder(&image, "hostdoc"), None);
        assert_eq!(image_data_folder(&image, "missing"), None);
    }

    #[test]
    fn a_qt_app_with_x11_gets_the_xcb_plugin_and_wayland_first() {
        let qt = toolkit("qt6").unwrap();
        let (_, to, pats) = qt
            .plugins
            .iter()
            .find(|(_, to, _)| *to == "plugins/platforms")
            .unwrap();
        let with = plugin_patterns(qt, to, pats, true);
        assert!(with.iter().any(|g| glob(g, "libqxcb.so")));
        assert!(with.iter().any(|g| glob(g, "libqwayland-egl.so")));
        assert_eq!(
            toolkit_env(qt, true)
                .get("QT_QPA_PLATFORM")
                .map(String::as_str),
            Some("wayland;xcb")
        );
        panpak_core::pkgenv::check(&toolkit_env(qt, true)).unwrap();
        // Only the platforms category gets it, and only for Qt.
        let (_, to2, pats2) = qt
            .plugins
            .iter()
            .find(|(_, to, _)| *to == "plugins/imageformats")
            .unwrap();
        assert_eq!(plugin_patterns(qt, to2, pats2, true), pats2.to_vec());
        let gtk = toolkit("gtk4").unwrap();
        assert_eq!(toolkit_env(gtk, true).get("QT_QPA_PLATFORM"), None);
        // The OpenGL integrations of the X11 plugin come with it, for Qt only.
        let extra = x11_categories(qt, true);
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].1, "plugins/xcbglintegrations");
        assert!(extra[0].0.ends_with("qt6/plugins/xcbglintegrations"));
        assert!(extra[0]
            .2
            .iter()
            .any(|g| glob(g, "libqxcb-glx-integration.so")));
        assert!(x11_categories(gtk, true).is_empty());
    }

    #[test]
    fn a_qt_app_without_x11_keeps_only_wayland() {
        let qt = toolkit("qt6").unwrap();
        let (_, to, pats) = qt
            .plugins
            .iter()
            .find(|(_, to, _)| *to == "plugins/platforms")
            .unwrap();
        let without = plugin_patterns(qt, to, pats, false);
        assert!(!without.iter().any(|g| glob(g, "libqxcb.so")));
        assert_eq!(
            toolkit_env(qt, false)
                .get("QT_QPA_PLATFORM")
                .map(String::as_str),
            Some("wayland")
        );
        assert!(x11_categories(qt, false).is_empty());
    }

    #[test]
    fn x11_is_read_from_the_permissions_of_the_recipe() {
        let r = |perm: &str| -> Recipe {
            Recipe::parse(&format!(
                "[app]\nid = \"org.example.App\"\nname = \"App\"\nversion = \"1.0\"\nentry = \"bin/app\"\n[source]\ngit = \"https://example.org/app.git\"\ncommit = \"0123456789abcdef0123456789abcdef01234567\"\n[build]\nsystem = \"cmake\"\npackages = [\"cmake\"]\n{perm}"
            ))
            .unwrap()
        };
        assert!(wants_x11(&r("[permissions]\nx11 = true\n")));
        assert!(wants_x11(&r("[permissions]\nx11 = \"fallback\"\n")));
        assert!(!wants_x11(&r("[permissions]\nx11 = false\n")));
        assert!(!wants_x11(&r("[permissions]\nnetwork = true\n")));
        assert!(!wants_x11(&r("")));
    }

    #[test]
    fn globs_with_a_star_anywhere() {
        assert!(
            glob("libqwayland*.so", "libqwayland-egl.so")
                && glob("libqwayland*.so", "libqwayland.so")
        );
        assert!(
            !glob("libqwayland*.so", "libqxcb.so")
                && !glob("libqwayland*.so", "libqwayland-egl.so.1")
        );
        assert!(
            glob("*.so", "a.so")
                && glob("*", "x")
                && glob("a*b*c", "aXbYc")
                && !glob("a*b*c", "aXbY")
        );
        assert!(
            glob("share/doc/*", "share/doc/a/b")
                && glob("exact", "exact")
                && !glob("exact", "exact2")
        );
        assert!(!glob("ab*ba", "aba"), "the two ends must not overlap");
    }

    #[test]
    fn copy_tree_keeps_links_and_modes() {
        let (a, b) = (d("c1"), d("c2"));
        std::fs::create_dir_all(a.join("bin")).unwrap();
        std::fs::write(a.join("bin/app"), b"x").unwrap();
        std::fs::set_permissions(a.join("bin/app"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        std::os::unix::fs::symlink("app", a.join("bin/alias")).unwrap();
        copy_tree(&a, &b.join("t")).unwrap();
        assert_eq!(
            std::fs::metadata(b.join("t/bin/app"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        assert_eq!(
            std::fs::read_link(b.join("t/bin/alias")).unwrap(),
            Path::new("app")
        );
        let _ = (std::fs::remove_dir_all(&a), std::fs::remove_dir_all(&b));
    }

    /// A new, empty folder for one test (never removed: it is small, and nothing here deletes).
    fn fresh(n: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "panpak-collect-{n}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// The order of `collect`: what the build installed is copied into the tree, then the data of the toolkit, from the image, goes in.
    #[test]
    fn a_link_that_the_build_left_in_the_tree_does_not_take_the_copies_of_collect_out() {
        let (destdir, tree, image, victim) = (
            fresh("p2-usr"),
            fresh("p2-tree"),
            fresh("p2-img"),
            fresh("p2-victim"),
        );
        std::fs::create_dir_all(destdir.join("usr/share")).unwrap();
        std::fs::create_dir_all(destdir.join("usr/bin")).unwrap();
        std::os::unix::fs::symlink(&victim, destdir.join("usr/share/glib-2.0")).unwrap();
        std::fs::create_dir_all(image.join("usr/share/glib-2.0/schemas")).unwrap();
        std::fs::write(
            image.join("usr/share/glib-2.0/schemas/org.example.gschema.xml"),
            b"<schemalist/>",
        )
        .unwrap();
        copy_tree(&destdir.join("usr"), &tree).unwrap();
        let r = copy_tree(
            &image.join("usr/share/glib-2.0"),
            &tree.join("share/glib-2.0"),
        );
        assert!(r.is_err(), "the copy went through a link of the tree");
        assert!(
            std::fs::read_dir(&victim).unwrap().next().is_none(),
            "files were written outside the tree"
        );
    }

    #[test]
    fn a_folder_that_is_a_link_in_the_destination_is_not_followed_below_the_first_level_either() {
        let (src, tree, victim) = (fresh("p2b-src"), fresh("p2b-tree"), fresh("p2b-victim"));
        std::fs::create_dir_all(src.join("d/sub")).unwrap();
        std::fs::write(src.join("d/sub/f"), b"x").unwrap();
        std::fs::create_dir_all(tree.join("d")).unwrap();
        std::os::unix::fs::symlink(&victim, tree.join("d/sub")).unwrap();
        assert!(copy_tree(&src, &tree).is_err());
        assert!(std::fs::read_dir(&victim).unwrap().next().is_none());
    }

    #[test]
    fn a_file_that_is_a_link_in_the_destination_is_replaced_not_written_through() {
        let (src, tree, victim) = (fresh("p2c-src"), fresh("p2c-tree"), fresh("p2c-victim"));
        std::fs::write(src.join("f"), b"new").unwrap();
        std::fs::write(victim.join("target"), b"original").unwrap();
        std::os::unix::fs::symlink(victim.join("target"), tree.join("f")).unwrap();
        copy_tree(&src, &tree).unwrap();
        assert_eq!(std::fs::read(victim.join("target")).unwrap(), b"original");
        assert_eq!(std::fs::read(tree.join("f")).unwrap(), b"new");
    }

    /// libglvnd: the first file that asks for a dispatcher brings the whole family; a member missing in the image stops the build with its package;
    /// a library internal to Mesa stops the build; `prefer_host` is left as the author wrote it.
    #[test]
    fn the_build_wants_the_whole_libglvnd_family_and_refuses_the_libraries_internal_to_mesa() {
        use panpak_core::abi::GLVND_FAMILY;
        let by = Path::new("lib/libQt6Gui.so.6");
        let none = |_: &str| false;
        let s = |v: &[&str]| v.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let have = BTreeSet::new();
        // One dispatcher asked for: all seven wanted, the other needs kept.
        let mut added = false;
        let w = wanted_libraries(
            by,
            s(&["libOpenGL.so.0", "libz.so.1"]),
            &mut added,
            &have,
            &none,
            |_| true,
        )
        .unwrap();
        assert!(added);
        assert!(w.contains(&"libz.so.1".to_string()));
        for g in GLVND_FAMILY {
            assert_eq!(w.iter().filter(|n| n == g).count(), 1, "{g} once");
        }
        // The next file that asks for one does not add them again.
        let w =
            wanted_libraries(by, s(&["libEGL.so.1"]), &mut added, &have, &none, |_| true).unwrap();
        assert_eq!(w, s(&["libEGL.so.1"]));
        // A member missing in the image: the build stops and names the package.
        let mut added = false;
        let e = wanted_libraries(by, s(&["libGL.so.1"]), &mut added, &have, &none, |g| {
            g != "libGLESv1_CM.so.1"
        })
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("libGLESv1_CM.so.1") && e.contains("libgles1"),
            "{e}"
        );
        let mut added = false;
        let e = wanted_libraries(by, s(&["libGL.so.1"]), &mut added, &have, &none, |g| {
            g != "libGLESv2.so.2"
        })
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("libGLESv2.so.2") && e.contains("libgles2"),
            "{e}"
        );
        // Members already in the tree are not looked for.
        let mut added = false;
        let have_all: BTreeSet<String> = GLVND_FAMILY.iter().map(|g| g.to_string()).collect();
        assert_eq!(
            wanted_libraries(by, s(&["libGL.so.1"]), &mut added, &have_all, &none, |_| {
                false
            })
            .unwrap(),
            s(&["libGL.so.1"])
        );
        // A file that asks for no dispatcher wants nothing more.
        let mut added = false;
        assert_eq!(
            wanted_libraries(by, s(&["libz.so.1"]), &mut added, &have, &none, |_| false).unwrap(),
            s(&["libz.so.1"])
        );
        assert!(!added);
        // The libraries internal to Mesa stop the build, with the file that asks.
        for m in ["libglapi.so.0", "libxcb-dri2.so.0"] {
            let mut added = false;
            let e = wanted_libraries(by, s(&[m]), &mut added, &have, &none, |_| true)
                .unwrap_err()
                .to_string();
            assert!(
                e.contains(m) && e.contains("lib/libQt6Gui.so.6") && e.contains("internal to Mesa"),
                "{e}"
            );
        }
        // prefer_host on the whole family (and on a library of Mesa): the author's choice, nothing added and nothing refused.
        let pref = |n: &str| panpak_core::abi::is_glvnd(n) || n == "libglapi.so.0";
        let mut added = false;
        assert_eq!(
            wanted_libraries(
                by,
                s(&["libGL.so.1", "libglapi.so.0"]),
                &mut added,
                &have,
                &pref,
                |_| false
            )
            .unwrap(),
            s(&["libGL.so.1", "libglapi.so.0"])
        );
        // prefer_host on a part of the family (the old example "libGL*", "libEGL*" leaves out libOpenGL): refused, the package would never start.
        let part = |n: &str| n.starts_with("libGL") || n.starts_with("libEGL");
        let mut added = false;
        let e = wanted_libraries(by, s(&["libOpenGL.so.0"]), &mut added, &have, &part, |_| {
            true
        })
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("names a part of the libglvnd family") && e.contains("libGL.so.1"),
            "{e}"
        );
        // Every member has its package.
        assert_eq!(
            GLVND_FAMILY
                .iter()
                .map(|g| glvnd_package(g))
                .collect::<Vec<_>>(),
            [
                "libglvnd0",
                "libgl1",
                "libglx0",
                "libopengl0",
                "libegl1",
                "libgles1",
                "libgles2"
            ]
        );
    }

    #[test]
    fn the_helpers_that_collect_uses_refuse_a_link_on_the_way() {
        let (tree, victim) = (fresh("p2d-tree"), fresh("p2d-victim"));
        std::fs::create_dir_all(tree.join("share")).unwrap();
        std::os::unix::fs::symlink(&victim, tree.join("share/licenses")).unwrap();
        assert!(ensure_dirs(&tree, &tree.join("share/licenses/org.example.app")).is_err());
        assert!(write_file(&tree, &tree.join("share/licenses/SPDX"), b"x").is_err());
        assert!(std::fs::read_dir(&victim).unwrap().next().is_none());
        ensure_dirs(&tree, &tree.join("share/new/deeper")).unwrap();
        write_file(&tree, &tree.join("share/new/deeper/f"), b"y").unwrap();
        assert_eq!(
            std::fs::read(tree.join("share/new/deeper/f")).unwrap(),
            b"y"
        );
    }
}
