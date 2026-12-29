// SPDX-License-Identifier: MIT OR Apache-2.0
//! The menu entry and the launcher of an installed app, and their lazy update.
//!
//! The entry is a closed template: the package gives the name, the window class and the URL schemes, each
//! checked and escaped, and nothing else. No key of the original `.desktop` file of an app is ever copied
//! (see docs/DESKTOP-INTEGRATION.md, section 3). The entry and the launcher carry one version,
//! [`DESKTOP_VERSION`]; the stub rewrites both at the start of the app when they are older.

use anyhow::{bail, ensure, Context, Result};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

/// The icon of an installed app, as the path of a file inside its tree (`store/trees/<root>`), or `None` (the app shows its initial, see [`point_icon`]).
///
/// The rule, the same everywhere: of the PNG files that `[desktop] icons` names, the one with the largest side; of two with the same side, the first
/// in the list. Only a regular file counts, found without following a link (no component of the path below the tree is a link: the path stays inside
/// the store), at most 256 KiB, whose header says a square PNG of 16 to 1024 pixels. The file was checked in full when the version was installed or
/// updated (`panpak install` refuses a bad icon); here only its header is read, so that the stub can use this too. An SVG is never chosen: the host would
/// parse an untrusted document outside the sandbox (THREAT-MODEL.md, the row on icons).
pub fn icon_in_tree(tree: &Path, man: &crate::Manifest) -> Option<PathBuf> {
    let mut best: Option<(u32, PathBuf)> = None;
    for rel in man
        .desktop
        .as_ref()
        .and_then(|d| d.icons.as_deref())
        .unwrap_or_default()
    {
        let Ok(rel) = crate::safe_path(rel) else {
            continue;
        };
        let Some(side) = png_side_below(tree, &rel) else {
            continue;
        };
        if best.as_ref().is_none_or(|(b, _)| side > *b) {
            best = Some((side, tree.join(&rel)));
        }
    }
    best.map(|(_, p)| p)
}

/// The path that the entry names in `Icon=`: `<store>/apps/<id>/icon.png`, a link that the runtime keeps pointing at the icon of the version that is current (see
/// [`point_icon`]). It is the same for every version of the app, so an update changes neither the entry nor what the desktop has loaded from it.
pub fn icon_link(store: &Path, app_id: &str) -> PathBuf {
    store.join("apps").join(app_id).join("icon.png")
}

/// The icon with the initial of an app whose package has none ([`crate::initial`]): a file that Panpak writes beside the link.
pub fn initial_path(store: &Path, app_id: &str) -> PathBuf {
    store.join("apps").join(app_id).join("icon.svg")
}

/// Make `<store>/apps/<id>/icon.png` point at the icon of `tree` (see [`icon_in_tree`]) and return its path, or take the link away and return the icon with the initial
/// of the app when the tree has no usable icon. The link is relative to its folder (the store can be moved), made beside its name and renamed (never a moment without it), and it is
/// replaced only when it is a link: a file or a folder at that name is an error, not ours. The folder `apps/<id>` is in the store: an app has no write access
/// to it (its own files are in `userdata/<id>`), so what the link names is never chosen by the app.
pub fn point_icon(
    store: &Path,
    app_id: &str,
    tree: &Path,
    man: &crate::Manifest,
) -> Result<Option<PathBuf>> {
    let link = icon_link(store, app_id);
    let made = initial_path(store, app_id);
    let Some(target) = icon_in_tree(tree, man) else {
        if fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
            fs::remove_file(&link).with_context(|| format!("remove {}", link.display()))?;
        }
        // The package names icons and none is there: a tree that is damaged or not made yet, not an app without an icon.
        if (man.desktop.iter().flat_map(|d| &d.icons)).any(|i| !i.is_empty()) {
            return Ok(None);
        }
        let svg = crate::initial::svg(&man.app.name, app_id);
        if !fs::read(&made).is_ok_and(|have| have == svg.as_bytes()) {
            crate::durable::write_file(&made, svg.as_bytes(), 0o644)?;
        }
        return Ok(Some(made));
    };
    let dir = link.parent().context("icon link without a folder")?;
    let want = if target.is_absolute() && dir.is_absolute() {
        crate::durable::relative_to(&target, dir)
    } else {
        target.clone()
    };
    if fs::read_link(&link).ok().as_deref() != Some(want.as_path()) {
        if let Ok(m) = fs::symlink_metadata(&link) {
            ensure!(
                m.file_type().is_symlink(),
                "{} is not a link that panpak made: not replaced",
                link.display()
            );
        }
        crate::durable::replace_symlink(&target, &link)?;
    }
    // Last, so that the entry never names a file that is not there.
    let _ = fs::remove_file(&made);
    Ok(Some(link))
}

/// The side of the PNG at `tree/rel`, or `None` when it is not a regular file reached without a link, or its header is not a square PNG of 16 to 1024 pixels.
fn png_side_below(tree: &Path, rel: &Path) -> Option<u32> {
    let mut at = tree.to_path_buf();
    let comps: Vec<_> = rel.components().collect();
    for (i, c) in comps.iter().enumerate() {
        at.push(c);
        let m = fs::symlink_metadata(&at).ok()?;
        if m.file_type().is_symlink()
            || (i + 1 < comps.len() && !m.is_dir())
            || (i + 1 == comps.len() && (!m.is_file() || m.len() > 256 * 1024))
        {
            return None;
        }
    }
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&at)
        .ok()?;
    let mut h = [0u8; 24];
    f.read_exact(&mut h).ok()?;
    if &h[..8] != b"\x89PNG\r\n\x1a\n" || &h[12..16] != b"IHDR" {
        return None;
    }
    let (w, ht) = (
        u32::from_be_bytes(h[16..20].try_into().ok()?),
        u32::from_be_bytes(h[20..24].try_into().ok()?),
    );
    (w == ht && (16..=1024).contains(&w)).then_some(w)
}

/// The version of the entry and the launcher. Raise it when the template changes.
pub const DESKTOP_VERSION: u32 = 3;
/// Only this many bytes of the entry are read to find its version.
pub const VERSION_WINDOW: usize = 128;
pub const VERSION_KEY: &str = "X-Panpak-Desktop-Version=";
pub const DESKTOP_MARKER: &str = "X-Panpak-App-Id=";
/// Written right after the version, only when another app with the same id is installed (`1`): the check at the start of the app reads it from
/// the same first bytes as the version, and compares it with what is on the disk now.
pub const TWIN_KEY: &str = "X-Panpak-Twin=";
/// What is added to the name when another app with the same id is installed.
pub const TWIN_SUFFIX: &str = " (Panpak)";
pub const LAUNCHER_MARKER: &str = "# X-Panpak-App-Id: ";
const LAUNCHER_VERSION: &str = "# X-Panpak-Desktop-Version: ";

/// The per-user store: `$XDG_DATA_HOME/panpak`.
pub fn store_dir() -> Result<PathBuf> {
    Ok(dirs::data_dir().context("no data dir")?.join("panpak"))
}

/// Fixed paths in the store that the launcher and the entry use (docs/DESKTOP-INTEGRATION.md, section 2).
pub fn stable_panpak(store: &Path) -> PathBuf {
    store.join("bin").join("panpak")
}
pub fn stable_stub(store: &Path) -> PathBuf {
    store.join("bin").join("panpak-stub")
}

/// The launcher of an app: `~/.local/bin/<id>`.
pub fn launcher_path(app_id: &str) -> Result<PathBuf> {
    Ok(dirs::home_dir()
        .context("no home dir")?
        .join(".local/bin")
        .join(app_id))
}

/// The `.desktop` file of an app: `panpak.<id>.desktop`. The portals know the app as `panpak.<id>` (the
/// name of its systemd scope), and look for the file of that name; the prefix also keeps the entry
/// apart from the Flatpak or distribution entry of an app with the same upstream id.
pub fn desktop_path(app_id: &str) -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .context("no data dir")?
        .join("applications")
        .join(format!("{}.desktop", desktop_id(app_id)?)))
}

/// The name of an installed app on the desktop: `panpak.<id>`, or the one of its space (PANPAK-FORMAT.md 6.11) when its data are not the first ones of the id. For an app that is not
/// installed, and for one whose key record cannot be read, the first.
pub fn desktop_id(app_id: &str) -> Result<String> {
    let store = dirs::data_dir().context("no data dir")?.join("panpak");
    Ok(crate::owners::space_of_app(&store, app_id)
        .or_else(|_| crate::space::Space::first(app_id))?
        .desktop_id())
}

/// The name this entry had before the prefix: `<id>.desktop`.
pub fn legacy_desktop_path(app_id: &str) -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .context("no data dir")?
        .join("applications")
        .join(format!("{app_id}.desktop")))
}

/// The icon name of an app that has an icon file of its own.
pub fn icon_name(app_id: &str) -> String {
    format!("panpak.{app_id}")
}
/// The themed icon that every icon theme has, for an app without an icon.
pub const GENERIC_ICON: &str = "application-x-executable";

pub fn path_text(p: &Path) -> Result<&str> {
    let s = p.to_str().context("path is not valid UTF-8")?;
    ensure!(
        !s.chars().any(char::is_control),
        "control character in path {s:?}"
    );
    Ok(s)
}

/// POSIX shell single quoting.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Value of a Desktop Entry `string` key (Desktop Entry Specification, "Value types"): backslash, newline,
/// carriage return and tab are escaped, other control characters are refused, so a value can never start a new line.
pub fn desktop_string(s: &str) -> Result<String> {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => bail!("control character in a desktop entry value"),
            c => out.push(c),
        }
    }
    Ok(out)
}

/// One `Exec` argument (Desktop Entry Specification, "The Exec key"): always double-quoted, with `"`, `` ` ``, `$`
/// and `\` escaped and `%` doubled, then string-escaped like any other value.
pub fn desktop_exec_arg(p: &str) -> Result<String> {
    ensure!(
        !p.chars().any(char::is_control),
        "control character in the launcher path"
    );
    let mut q = String::from("\"");
    for c in p.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                q.push('\\');
                q.push(c);
            }
            '%' => q.push_str("%%"),
            c => q.push(c),
        }
    }
    q.push('"');
    desktop_string(&q)
}

/// What the entry is made from.
pub struct Entry<'a> {
    pub app_id: &'a str,
    pub name: &'a str,
    pub launcher: &'a Path,
    pub schemes: &'a [String],
    /// The MIME types of `desktop.mime_types`.
    pub mime_types: &'a [String],
    pub wm_class: Option<&'a str>,
    /// The stable `panpak` of the store, for the menu action "Uninstall". Without one there is no action.
    pub panpak: Option<&'a Path>,
    /// The icon of the app: the stable link `<store>/apps/<id>/icon.png` (see [`point_icon`]), or a PNG file of the installed tree in a test; `None` gives the generic icon.
    pub icon: Option<&'a Path>,
    /// Another app with the same id is installed (see [`find_twin`]): the name gets [`TWIN_SUFFIX`] and the entry carries [`TWIN_KEY`].
    pub twin: bool,
    /// The app is in protected mode (see `release::menu_state`): the menu gets a second action to turn the internet back on (`Some(false)`) or off again
    /// (`Some(true)`).
    pub protected: Option<bool>,
    /// The person took the app out of the menu with `panpak hide` (see [`is_menu_hidden`]): the entry carries `NoDisplay=true`, which keeps the identity of the
    /// app with the portals (an entry with `Hidden=true`, or no entry, does not).
    pub hidden: bool,
    /// The app gets no files or addresses from the desktop (`fullaccess::no_files`): no `MimeType`.
    pub no_files: bool,
}

/// `MimeType` is made of the URL schemes and of `desktop.mime_types`; nothing else, and never
/// `application/x-panpak` (the type of the packages themselves).
pub fn desktop_file(e: &Entry) -> Result<String> {
    // The URL schemes the manifest declares; every name is checked again here, whatever the caller did.
    let mut mime = String::new();
    for sc in e.schemes {
        crate::check_scheme_name(sc).map_err(|why| anyhow::anyhow!("scheme {sc}: {why}"))?;
        mime += &format!("x-scheme-handler/{sc};");
    }
    for m in e.mime_types {
        crate::check_mime_type(m).map_err(|why| anyhow::anyhow!("MIME type {m}: {why}"))?;
        mime += &format!("{m};");
    }
    let mime = if mime.is_empty() || e.no_files {
        String::new()
    } else {
        format!("MimeType={mime}\n")
    };
    // The window class the app sets, so that the desktop groups its windows under this entry.
    let class = match e.wm_class {
        Some(w) => {
            ensure!(
                crate::valid_wm_class(w),
                "wm_class {w:?} is not a plain window class"
            );
            format!("StartupWMClass={w}\n")
        }
        None => String::new(),
    };
    let (actions, action) = match e.panpak {
        Some(p) => {
            let mut text = format!(
                "\n[Desktop Action Uninstall]\nName=Uninstall\nName[de]=Deinstallieren\nName[es]=Desinstalar\nName[fr]=D\u{e9}sinstaller\nName[it]=Disinstalla\nExec={} remove --ask {}\n",
                desktop_exec_arg(path_text(p)?)?,
                desktop_string(e.app_id)?
            );
            let mut actions = "Actions=Uninstall;";
            // While the app is in protected mode: the way to turn the internet back on (or off again) from the menu, with a window that explains the risk.
            if let Some(on) = e.protected {
                actions = "Actions=Uninstall;Internet;";
                let (en, it) = if on {
                    (
                        "Turn the internet off again\u{2026}",
                        "Disattiva di nuovo internet\u{2026}",
                    )
                } else {
                    (
                        "Turn the internet back on\u{2026}",
                        "Riattiva internet\u{2026}",
                    )
                };
                text += &format!("\n[Desktop Action Internet]\nName={en}\nName[it]={it}\nExec={} allow-internet --ask {}\n", desktop_exec_arg(path_text(p)?)?, desktop_string(e.app_id)?);
            }
            (format!("{actions}\n"), text)
        }
        None => (String::new(), String::new()),
    };
    let icon = match e.icon {
        Some(p) => path_text(p)?.to_string(),
        None => GENERIC_ICON.to_string(),
    };
    let from = crate::fullaccess::FROM_DESKTOP;
    let no_display = if e.hidden { "NoDisplay=true\n" } else { "" };
    let (name, twin) = if e.twin {
        (format!("{}{TWIN_SUFFIX}", e.name), format!("{TWIN_KEY}1\n"))
    } else {
        (e.name.to_string(), String::new())
    };
    Ok(format!(
        "[Desktop Entry]\n{VERSION_KEY}{DESKTOP_VERSION}\n{twin}Type=Application\nName={}\nExec={} {from} %U\nIcon={}\nTerminal=false\n{no_display}Categories=Utility;\n{mime}{class}{actions}{DESKTOP_MARKER}{}\n{action}",
        desktop_string(&name)?,
        desktop_exec_arg(path_text(e.launcher)?)?,
        desktop_string(&icon)?,
        desktop_string(e.app_id)?
    ))
}

/// `mimeapps.list` without `desktop_id`: the user chose our entry as the default or added it for a type, and the entry
/// is gone. A line `type=a.desktop;b.desktop;` loses the one item (the line goes when nothing is left); every other
/// byte of the file stays. `None` when the file does not name the entry.
pub fn mimeapps_without(text: &str, desktop_id: &str) -> Option<String> {
    if !text.contains(desktop_id) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let eol = &line[body.len()..];
        match body.split_once('=') {
            Some((key, value))
                if !body.starts_with('#')
                    && !body.starts_with('[')
                    && value.split(';').any(|v| v.trim() == desktop_id) =>
            {
                changed = true;
                let kept: Vec<&str> = value
                    .split(';')
                    .map(str::trim)
                    .filter(|v| !v.is_empty() && *v != desktop_id)
                    .collect();
                if !kept.is_empty() {
                    out.push_str(key);
                    out.push('=');
                    for k in kept {
                        out.push_str(k);
                        out.push(';');
                    }
                    out.push_str(eol);
                }
            }
            _ => out.push_str(line),
        }
    }
    changed.then_some(out)
}

/// The launcher script. It runs the stable stub of the store on the `current` link of the app.
pub fn launcher_sh(app_id: &str, stub: &Path, current_link: &Path) -> Result<String> {
    let (rt, cur) = (
        sh_quote(path_text(stub)?),
        sh_quote(path_text(current_link)?),
    );
    Ok(format!(
        "#!/bin/sh\n# Generated by `panpak install`: do not edit.\n{LAUNCHER_MARKER}{app_id}\n{LAUNCHER_VERSION}{DESKTOP_VERSION}\n# Points to apps/<id>/current; `panpak update`/`rollback` move it.\n# With one existing file (double click): opens ONLY that file\n# (--panpak-open: the file can be read and written, never its folder).\n# What follows {from} was added by the desktop, not written by a person.\nunset {env}\nif [ \"$1\" = {from} ]; then shift; export {env}=1; fi\nif [ \"$#\" -eq 1 ] && [ -f \"$1\" ]; then\n  case \"$1\" in /*) _f=\"$1\";; *) _f=\"$PWD/$1\";; esac\n  exec {rt} run {cur} --panpak-open \"$_f\" \"$_f\"\nfi\nexec {rt} run {cur} \"$@\"\n",
        from = crate::fullaccess::FROM_DESKTOP,
        env = crate::fullaccess::FROM_DESKTOP_ENV
    ))
}

/// A launcher written by panpak for `app_id`: it carries the marker, or it is one written before the marker
/// existed (same two first lines).
pub fn launcher_is_ours(content: &str, app_id: &str) -> bool {
    content.lines().any(|l| l.strip_prefix(LAUNCHER_MARKER) == Some(app_id))
        || content.starts_with("#!/bin/sh\n# Generated by `panpak install`: do not edit.\n# Points to apps/<id>/current")
}

/// A `.desktop` file written by panpak for `app_id`: it has the marker key, or it is one written before the
/// marker existed (panpak's own `Exec` line).
pub fn desktop_is_ours(content: &str, app_id: &str, launcher: &Path) -> bool {
    content
        .lines()
        .any(|l| l.strip_prefix(DESKTOP_MARKER) == Some(app_id))
        || (content.starts_with("[Desktop Entry]\nType=Application\n")
            && content
                .lines()
                .any(|l| l == format!("Exec={} %U", launcher.display())))
}

/// The value of the key `key` (with its `=`) in the first bytes of an entry. Only a line that ends inside the window counts; one that is further in
/// is not seen.
fn window_value<'a>(head: &'a [u8], key: &str) -> Option<&'a [u8]> {
    let head = &head[..head.len().min(VERSION_WINDOW)];
    let mut lines = head.split(|&b| b == b'\n').peekable();
    while let Some(l) = lines.next() {
        // The last piece has no newline after it inside the window: the line may go on.
        if lines.peek().is_none() {
            break;
        }
        if let Some(v) = l.strip_prefix(key.as_bytes()) {
            return Some(v);
        }
    }
    None
}

/// The version in the first bytes of an entry. An entry whose version is further in, or that has none, is read as old and gets rewritten.
pub fn entry_version(head: &[u8]) -> Option<u32> {
    std::str::from_utf8(window_value(head, VERSION_KEY)?)
        .ok()?
        .parse()
        .ok()
}

/// Whether the first bytes of an entry say that it was written while another app with the same id was installed.
pub fn entry_twin(head: &[u8]) -> bool {
    window_value(head, TWIN_KEY) == Some(b"1")
}

/// The folders whose `<id>.desktop` the desktop may know the same app by: the user's own, the Flatpak exports (user and system), the data folders of
/// the system (`XDG_DATA_DIRS`) and the snap one. Only the names are built here.
pub fn twin_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(d) = dirs::data_dir() {
        v.push(d.join("applications"));
        v.push(d.join("flatpak/exports/share/applications"));
    }
    v.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    let xdg = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for d in xdg.split(':').filter(|d| d.starts_with('/')) {
        v.push(Path::new(d).join("applications"));
    }
    v.push(PathBuf::from("/var/lib/snapd/desktop/applications"));
    let mut seen = Vec::new();
    v.retain(|p| {
        let new = !seen.contains(p);
        seen.push(p.clone());
        new
    });
    v
}

/// The `<name>.desktop` of another app that the desktop would take for this one: a file of that name in one of `dirs`, for the id of the app and for
/// its window class (the desktop matches a window to an entry by the class the window carries). The legacy entry that Panpak itself wrote under
/// `<id>.desktop` (`ours`) does not count. Each folder costs one `stat` per name.
pub fn find_twin(
    dirs: &[PathBuf],
    app_id: &str,
    wm_class: Option<&str>,
    ours: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let mut names = vec![app_id];
    if let Some(w) = wm_class.filter(|w| *w != app_id && !w.contains('/')) {
        names.push(w);
    }
    for d in dirs {
        for n in &names {
            let p = d.join(format!("{n}.desktop"));
            if fs::metadata(&p).is_ok_and(|m| m.is_file()) && !ours(&p) {
                return Some(p);
            }
        }
    }
    None
}

/// [`find_twin`] with the folders of this system.
pub fn twin_of(app_id: &str, wm_class: Option<&str>) -> Option<PathBuf> {
    let legacy = legacy_desktop_path(app_id).ok();
    let launcher = launcher_path(app_id).ok();
    find_twin(&twin_dirs(), app_id, wm_class, |p| {
        // The entry Panpak wrote before the prefix: it is ours, not another app's.
        legacy.as_deref() == Some(p)
            && launcher.as_deref().is_some_and(|l| {
                read_limited_path(p, 1 << 20).is_some_and(|t| desktop_is_ours(&t, app_id, l))
            })
    })
}

/// The file of `<app folder>` that says the person took the app out of the menu with `panpak hide`. It is the person's choice and lives in the state of
/// Panpak, not only in the entry: an update that writes the entry again keeps `NoDisplay=true` because it reads this file.
pub const MENU_HIDDEN: &str = "menu-hidden";

/// Whether the person took the app out of the menu (a regular file of the app folder; a link or a folder of that name counts for nothing).
pub fn is_menu_hidden(appdir: &Path) -> bool {
    fs::symlink_metadata(appdir.join(MENU_HIDDEN)).is_ok_and(|m| m.file_type().is_file())
}

/// Take the app out of the menu (`true`) or put it back (`false`) in the state of Panpak. The entry is written again by the caller.
pub fn set_menu_hidden(appdir: &Path, on: bool) -> Result<()> {
    let path = appdir.join(MENU_HIDDEN);
    if on {
        write_file_atomic(&path, b"1\n", 0o644)?;
    } else if let Err(e) = fs::remove_file(&path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e.into());
        }
    }
    Ok(())
}

/// Why the portals would not know an app by its entry. The portal gives an app its identity only when `panpak.<id>.desktop` can be loaded: it must be there, it
/// must not say `Hidden=true` (what "Delete" in a menu editor writes; `NoDisplay=true` is fine), and the program it names must be there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityProblem {
    /// There is no entry (removed by hand or by a menu editor).
    EntryMissing,
    /// The entry says `Hidden=true`.
    EntryHidden,
    /// The launcher that the entry names is not there.
    LauncherMissing,
}

/// Whether the group `[Desktop Entry]` of `text` has `Hidden` set to true (the two spellings of a true value of the desktop file format).
pub fn entry_says_hidden(text: &str) -> bool {
    let mut in_group = false;
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            in_group = l == "[Desktop Entry]";
        } else if in_group {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim() == "Hidden" && matches!(v.trim(), "true" | "1") {
                    return true;
                }
            }
        }
    }
    false
}

/// The problem that takes the identity from an app, if there is one. An entry that cannot be read (a link, too large, not text) is not judged.
pub fn identity_problem(entry: &Path, launcher: &Path) -> Option<IdentityProblem> {
    match fs::symlink_metadata(entry) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Some(IdentityProblem::EntryMissing)
        }
        Err(_) => return None,
        Ok(_) => {}
    }
    if read_regular_nofollow(entry, 1 << 20).is_some_and(|t| entry_says_hidden(&t)) {
        return Some(IdentityProblem::EntryHidden);
    }
    fs::symlink_metadata(launcher)
        .is_err()
        .then_some(IdentityProblem::LauncherMissing)
}

/// The text of a regular file, read without following a link and without waiting on a pipe or a device: `None` for anything else.
pub fn read_regular_nofollow(p: &Path, max: usize) -> Option<String> {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(p)
        .ok()?;
    if !f.metadata().ok()?.file_type().is_file() {
        return None;
    }
    String::from_utf8(read_limited(&mut f, max)?).ok()
}

fn read_limited_path(p: &Path, max: usize) -> Option<String> {
    let mut f = fs::File::open(p).ok()?;
    String::from_utf8(read_limited(&mut f, max)?).ok()
}

/// Write `data` next to `path` under a hidden temporary name (created with `O_EXCL` and `O_NOFOLLOW`), sync it,
/// rename it over `path` and sync the folder, so that a crash leaves the old file or the new one. The rename
/// replaces a link itself and never follows it.
pub fn write_file_atomic(path: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
    write_file_with(path, data, mode, true)
}

/// The same without the two syncs (the file, then the folder): for files that can be made again, such as the icons of an app. The new file replaces the old
/// one in one step all the same, but after a crash it may be empty. Each sync costs about 2 ms, and an install writes six icons.
pub fn write_file_lazy(path: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
    write_file_with(path, data, mode, false)
}

fn write_file_with(path: &Path, data: &[u8], mode: u32, durable: bool) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("destination without a folder"))?;
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("destination without a file name"))?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.panpak-tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let res = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)?;
        f.set_permissions(fs::Permissions::from_mode(mode))?;
        f.write_all(data)?;
        if durable {
            f.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        // The entry is already in place; a folder that cannot be synced is not an error.
        if durable {
            let _ = fs::File::open(dir).and_then(|d| d.sync_all());
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// What the check at the start of an app found.
#[derive(Debug, PartialEq, Eq)]
pub enum Refresh {
    /// The entry has the current version, or a newer one.
    Current,
    /// There is no entry (the user removed it, or the app was not installed with one): nothing is made.
    Missing,
    /// The file is a link, not a regular file, too large, or not written by panpak for this app.
    NotOurs,
    /// The entry and the launcher were older, or the entry did not say what the disk says about another app with the same id: rewritten.
    Rewritten,
}

fn read_limited(f: &mut fs::File, max: usize) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut b).ok()?;
    (b.len() <= max).then_some(b)
}

/// The lazy update (docs/DESKTOP-INTEGRATION.md, section 3). In the usual case this opens the entry, reads
/// [`VERSION_WINDOW`] bytes and closes it. `store` is the per-user store, `launcher` the path of the launcher; the stable stub link must be there for
/// the launcher to work, otherwise nothing is touched.
#[allow(clippy::too_many_arguments)] // every field of the entry
pub fn refresh_entry(
    store: &Path,
    entry_dir: &Path,
    launcher: &Path,
    app_id: &str,
    name: &str,
    schemes: &[String],
    mime_types: &[String],
    wm_class: Option<&str>,
    icon: Option<&Path>,
    twin: bool,
    no_files: bool,
) -> Result<Refresh> {
    refresh_entry_with(
        store, entry_dir, launcher, app_id, name, schemes, mime_types, wm_class, icon, twin,
        no_files, false,
    )
}

/// The same, and with `force` the entry is rewritten even when its version is current (a store that was copied to another path: the entry and the launcher
/// name the old one). Only an entry that panpak wrote is touched.
#[allow(clippy::too_many_arguments)] // every field of the entry
pub fn refresh_entry_with(
    store: &Path,
    entry_dir: &Path,
    launcher: &Path,
    app_id: &str,
    name: &str,
    schemes: &[String],
    mime_types: &[String],
    wm_class: Option<&str>,
    icon: Option<&Path>,
    twin: bool,
    no_files: bool,
    force: bool,
) -> Result<Refresh> {
    let path = entry_dir.join(format!("{}.desktop", desktop_id(app_id)?));
    let mut f = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Refresh::Missing),
        // A link in the place of the entry (ELOOP) or anything else odd: not ours to touch.
        Err(_) => return Ok(Refresh::NotOurs),
    };
    let mut head = [0u8; VERSION_WINDOW];
    let n = f.read_at(&mut head, 0)?;
    // Current: the version is the one of this template, and the entry says the same about another app with the same id as the disk does now.
    if !force
        && entry_version(&head[..n]).is_some_and(|v| v >= DESKTOP_VERSION)
        && entry_twin(&head[..n]) == twin
    {
        return Ok(Refresh::Current);
    }
    // Older, or the version is not where it should be: read it all and see whether panpak wrote it.
    let meta = f.metadata()?;
    if !meta.file_type().is_file() {
        return Ok(Refresh::NotOurs);
    }
    let Some(old) = read_limited(&mut f, 1 << 20).and_then(|b| String::from_utf8(b).ok()) else {
        return Ok(Refresh::NotOurs);
    };
    if !desktop_is_ours(&old, app_id, launcher) {
        return Ok(Refresh::NotOurs);
    }
    drop(f);
    let stub = stable_stub(store);
    ensure!(
        fs::symlink_metadata(&stub).is_ok(),
        "no stable stub in the store at {}",
        stub.display()
    );
    let panpak = stable_panpak(store);
    let panpak = fs::metadata(&panpak)
        .is_ok_and(|m| m.is_file())
        .then_some(panpak);
    let text = desktop_file(&Entry {
        app_id,
        name,
        launcher,
        schemes,
        mime_types,
        wm_class,
        panpak: panpak.as_deref(),
        icon,
        twin,
        protected: crate::release::menu_state(&store.join("apps").join(app_id)),
        hidden: is_menu_hidden(&store.join("apps").join(app_id)),
        no_files,
    })?;
    // The launcher first: the entry must never name one that is older than itself.
    let current = store.join("apps").join(app_id).join("current");
    let sh = launcher_sh(app_id, &stub, &current)?;
    let launcher_ok = match fs::symlink_metadata(launcher) {
        Ok(m) if m.file_type().is_file() => fs::read(launcher)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .is_some_and(|s| launcher_is_ours(&s, app_id)),
        Ok(_) => false,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if launcher_ok {
        write_file_atomic(launcher, sh.as_bytes(), 0o755)
            .with_context(|| format!("write {}", launcher.display()))?;
    }
    write_file_atomic(&path, text.as_bytes(), 0o644)
        .with_context(|| format!("write {}", path.display()))?;
    Ok(Refresh::Rewritten)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry<'a>(l: &'a Path, name: &'a str) -> Entry<'a> {
        Entry {
            app_id: "org.x",
            name,
            launcher: l,
            schemes: &[],
            mime_types: &[],
            wm_class: None,
            panpak: None,
            icon: None,
            twin: false,
            protected: None,
            hidden: false,
            no_files: false,
        }
    }

    #[test]
    fn the_lazy_rewrite_of_an_old_entry_keeps_the_choice_of_the_person() {
        let lab = lab("lazyhidden");
        let appdir = lab.store.join("apps").join("org.x");
        fs::create_dir_all(&appdir).unwrap();
        fs::write(&lab.launcher, "#!/bin/sh\n").unwrap();
        // An entry of an older version of the template (the second line says version 1) and the choice in the state of Panpak.
        let old = lab.current().replace(
            &format!("{VERSION_KEY}{DESKTOP_VERSION}"),
            &format!("{VERSION_KEY}1"),
        );
        fs::write(lab.entry_path(), &old).unwrap();
        set_menu_hidden(&appdir, true).unwrap();
        assert!(matches!(lab.refresh().unwrap(), Refresh::Rewritten));
        let now = fs::read_to_string(lab.entry_path()).unwrap();
        assert!(
            now.contains("\nNoDisplay=true\n") && !entry_says_hidden(&now),
            "{now}"
        );
        // Shown again: the next rewrite is plain.
        set_menu_hidden(&appdir, false).unwrap();
        assert!(matches!(
            refresh_entry_with(
                &lab.store,
                &lab.apps,
                &lab.launcher,
                "org.x",
                "X",
                &[],
                &[],
                None,
                None,
                false,
                false,
                true
            )
            .unwrap(),
            Refresh::Rewritten
        ));
        assert!(!fs::read_to_string(lab.entry_path())
            .unwrap()
            .contains("NoDisplay"));
    }

    #[test]
    fn hidden_true_is_read_in_the_entry_group_only() {
        assert!(entry_says_hidden(
            "[Desktop Entry]\nType=Application\nHidden=true\n"
        ));
        assert!(entry_says_hidden("[Desktop Entry]\nHidden = 1\n"));
        assert!(!entry_says_hidden(
            "[Desktop Entry]\nNoDisplay=true\nHidden=false\n"
        ));
        assert!(!entry_says_hidden(
            "[Desktop Entry]\nName=Hidden=true\n[Desktop Action Uninstall]\nHidden=true\n"
        ));
        assert!(!entry_says_hidden(""));
    }

    #[test]
    fn the_entry_says_no_display_only_when_the_person_hid_the_app() {
        let l = Path::new("/home/u/.local/bin/org.x");
        let shown = desktop_file(&entry(l, "X")).unwrap();
        assert!(!shown.contains("NoDisplay"), "{shown}");
        // It gets no files from the desktop: no types. What the desktop adds all the same comes after the flag, as in every entry.
        let types = ["text/plain".to_string()];
        let closed = desktop_file(&Entry {
            mime_types: &types,
            no_files: true,
            ..entry(l, "X")
        })
        .unwrap();
        assert!(
            !closed.contains("MimeType")
                && closed.contains("org.x\" --panpak-from-desktop %U\n")
                && shown.contains("org.x\" --panpak-from-desktop %U\n"),
            "{closed}"
        );
        let hidden = desktop_file(&Entry {
            hidden: true,
            ..entry(l, "X")
        })
        .unwrap();
        assert!(
            hidden.contains("\nNoDisplay=true\n") && !entry_says_hidden(&hidden),
            "{hidden}"
        );
    }

    #[test]
    fn the_identity_problems_are_told_in_order() {
        let d = scratch("identity");
        let (entry, launcher) = (d.join("panpak.org.x.desktop"), d.join("org.x"));
        assert_eq!(
            identity_problem(&entry, &launcher),
            Some(IdentityProblem::EntryMissing)
        );
        fs::write(&entry, "[Desktop Entry]\nType=Application\nHidden=true\n").unwrap();
        assert_eq!(
            identity_problem(&entry, &launcher),
            Some(IdentityProblem::EntryHidden)
        );
        fs::write(
            &entry,
            "[Desktop Entry]\nType=Application\nNoDisplay=true\n",
        )
        .unwrap();
        assert_eq!(
            identity_problem(&entry, &launcher),
            Some(IdentityProblem::LauncherMissing)
        );
        fs::write(&launcher, "#!/bin/sh\n").unwrap();
        assert_eq!(identity_problem(&entry, &launcher), None);
        // A link in the place of the entry is not read (it is not judged `Hidden`), and a pipe is not waited for.
        let real = d.join("real.desktop");
        fs::write(&real, "[Desktop Entry]\nHidden=true\n").unwrap();
        fs::remove_file(&entry).unwrap();
        std::os::unix::fs::symlink(&real, &entry).unwrap();
        assert_eq!(identity_problem(&entry, &launcher), None);
        // A pipe in the place of the entry is not waited for.
        fs::remove_file(&entry).unwrap();
        let c = std::ffi::CString::new(entry.to_str().unwrap()).unwrap();
        // SAFETY: mkfifo with a valid, NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(identity_problem(&entry, &launcher), None);
    }

    #[test]
    fn the_menu_choice_lives_in_a_file_of_the_app_folder() {
        let d = scratch("menuhidden");
        assert!(!is_menu_hidden(&d));
        set_menu_hidden(&d, true).unwrap();
        assert!(is_menu_hidden(&d));
        set_menu_hidden(&d, false).unwrap();
        set_menu_hidden(&d, false).unwrap();
        assert!(!is_menu_hidden(&d));
        // A folder or a link of that name is not the choice.
        fs::create_dir(d.join(MENU_HIDDEN)).unwrap();
        assert!(!is_menu_hidden(&d));
    }

    #[test]
    fn the_version_is_the_second_line_and_inside_the_window() {
        let l = Path::new("/home/u/.local/bin/org.x");
        let d = desktop_file(&entry(l, "X")).unwrap();
        assert_eq!(d.lines().nth(1), Some("X-Panpak-Desktop-Version=3"));
        assert_eq!(entry_version(d.as_bytes()), Some(DESKTOP_VERSION));
        assert_eq!(
            entry_version(&d.as_bytes()[..VERSION_WINDOW.min(d.len())]),
            Some(DESKTOP_VERSION)
        );
    }

    #[test]
    fn a_version_that_is_not_in_the_window_is_old() {
        let pad = "#".repeat(VERSION_WINDOW);
        let late = format!("[Desktop Entry]\n{pad}\n{VERSION_KEY}1\n");
        assert_eq!(entry_version(late.as_bytes()), None);
        // A line that the window cuts in the middle does not count either.
        let cut = format!(
            "[Desktop Entry]\n{}{VERSION_KEY}9",
            "#".repeat(VERSION_WINDOW - 16 - VERSION_KEY.len() + 10)
        );
        assert_eq!(entry_version(cut.as_bytes()), None);
        assert_eq!(
            entry_version(b"[Desktop Entry]\nX-Panpak-Desktop-Version=1"),
            None,
            "no newline after the number: it may go on"
        );
        assert_eq!(
            entry_version(b"[Desktop Entry]\nX-Panpak-Desktop-Version=x\n"),
            None
        );
        assert_eq!(entry_version(b"[Desktop Entry]\nType=Application\n"), None);
        assert_eq!(entry_version(b""), None);
        assert_eq!(
            entry_version(b"[Desktop Entry]\nX-Panpak-Desktop-Version=7\n"),
            Some(7)
        );
    }

    #[test]
    fn the_uninstall_action_needs_a_panpak_path() {
        let l = Path::new("/home/u/.local/bin/org.x");
        let none = desktop_file(&entry(l, "X")).unwrap();
        assert!(
            !none.contains("Actions=") && !none.contains("[Desktop Action"),
            "{none}"
        );
        let p = Path::new("/opt/my panpak/panpak");
        let some = desktop_file(&Entry {
            panpak: Some(p),
            ..entry(l, "X")
        })
        .unwrap();
        assert!(
            some.contains("Actions=Uninstall;\n")
                && some.contains("Exec=\"/opt/my panpak/panpak\" remove --ask org.x\n"),
            "{some}"
        );
        assert!(desktop_file(&Entry {
            panpak: Some(Path::new("/opt/p\nanpak")),
            ..entry(l, "X")
        })
        .is_err());
    }

    #[test]
    fn protected_mode_adds_a_menu_action_for_the_internet_that_says_what_it_does() {
        let (l, p) = (
            Path::new("/home/u/.local/bin/org.x"),
            Path::new("/opt/panpak"),
        );
        let plain = desktop_file(&Entry {
            panpak: Some(p),
            ..entry(l, "X")
        })
        .unwrap();
        assert!(!plain.contains("allow-internet"), "{plain}");
        let off = desktop_file(&Entry {
            panpak: Some(p),
            protected: Some(false),
            ..entry(l, "X")
        })
        .unwrap();
        assert!(
            off.contains("Actions=Uninstall;Internet;\n")
                && off.contains(
                    "[Desktop Action Internet]\nName=Turn the internet back on\u{2026}\n"
                ),
            "{off}"
        );
        assert!(
            off.contains("Exec=\"/opt/panpak\" allow-internet --ask org.x\n"),
            "{off}"
        );
        let on = desktop_file(&Entry {
            panpak: Some(p),
            protected: Some(true),
            ..entry(l, "X")
        })
        .unwrap();
        assert!(
            on.contains("Name=Turn the internet off again\u{2026}\n") && !on.contains("back on"),
            "{on}"
        );
        // Without a panpak path there is no action at all, protected or not.
        assert!(!desktop_file(&Entry {
            protected: Some(false),
            ..entry(l, "X")
        })
        .unwrap()
        .contains("Action"));
    }

    #[test]
    fn the_icon_line_names_the_app_icon_or_the_generic_one() {
        let l = Path::new("/home/u/.local/bin/org.x");
        assert!(desktop_file(&entry(l, "X"))
            .unwrap()
            .contains("\nIcon=application-x-executable\n"));
        assert!(desktop_file(&Entry {
            icon: Some(Path::new("/s/trees/r/icon.png")),
            ..entry(l, "X")
        })
        .unwrap()
        .contains("\nIcon=/s/trees/r/icon.png\n"));
    }

    #[test]
    fn desktop_entry_values_cannot_start_a_line() {
        let l = Path::new("/home/u/.local/bin/org.x");
        let d = desktop_file(&entry(l, "Evil\nExec=/bin/sh\r\nTerminal=true")).unwrap();
        assert_eq!(
            d.lines().filter(|l| l.starts_with("Exec=")).count(),
            1,
            "{d}"
        );
        assert!(
            d.contains("Name=Evil\\nExec=/bin/sh\\r\\nTerminal=true\n"),
            "{d}"
        );
        assert!(desktop_file(&entry(l, "A\\B"))
            .unwrap()
            .contains("Name=A\\\\B\n"));
        for bad in ["a\u{1}b", "a\u{7f}b", "a\u{9b}b"] {
            assert!(desktop_file(&entry(l, bad)).is_err(), "{bad:?}");
        }
        assert!(desktop_file(&entry(Path::new("/home/u\n/x"), "N")).is_err());
    }

    /// The keys an entry may have. Whatever a package says, no other key is written.
    const ALLOWED: &[&str] = &[
        "Type",
        "Name",
        "Exec",
        "Icon",
        "Terminal",
        "Categories",
        "MimeType",
        "StartupWMClass",
        "Actions",
        "X-Panpak-Desktop-Version",
        "X-Panpak-App-Id",
    ];
    const ACTION_KEYS: &[&str] = &[
        "Name", "Name[de]", "Name[es]", "Name[fr]", "Name[it]", "Exec",
    ];

    fn keys_ok(d: &str) {
        let mut group = "";
        for l in d.lines().filter(|l| !l.is_empty()) {
            if l.starts_with('[') {
                group = l;
                continue;
            }
            let k = l.split('=').next().unwrap();
            let allowed = if group == "[Desktop Entry]" {
                ALLOWED
            } else {
                ACTION_KEYS
            };
            assert!(
                allowed.contains(&k),
                "key {k:?} is not allowed in {group}: {d}"
            );
            assert!(
                group == "[Desktop Entry]"
                    || group == "[Desktop Action Uninstall]"
                    || group == "[Desktop Action Internet]",
                "group {group}"
            );
        }
    }

    #[test]
    fn our_entry_leaves_mimeapps_list_and_nothing_else_does() {
        let id = "panpak.org.x.desktop";
        let text = "# mine\n[Default Applications]\ntext/plain=panpak.org.x.desktop;\nimage/png=eog.desktop;panpak.org.x.desktop;gimp.desktop;\n\n[Added Associations]\ntext/html=panpak.org.x.desktop;org.x.desktop;\n";
        let want = "# mine\n[Default Applications]\nimage/png=eog.desktop;gimp.desktop;\n\n[Added Associations]\ntext/html=org.x.desktop;\n";
        assert_eq!(mimeapps_without(text, id).as_deref(), Some(want));
        assert_eq!(mimeapps_without(want, id), None);
        assert_eq!(
            mimeapps_without(
                "[Default Applications]\ntext/plain=org.gnome.TextEditor.desktop;\n",
                id
            ),
            None
        );
        // a comment or a group that names it is not a line to change
        assert_eq!(mimeapps_without("# panpak.org.x.desktop\n", id), None);
    }

    #[test]
    fn only_the_allowed_keys_are_ever_written() {
        let l = Path::new("/home/u/.local/bin/org.x");
        let p = Path::new("/h/.local/share/panpak/bin/panpak");
        let schemes = vec!["org-x".to_string()];
        let mimes = vec![
            "text/plain".to_string(),
            "application/x-bittorrent".to_string(),
        ];
        let full = Entry {
            schemes: &schemes,
            mime_types: &mimes,
            wm_class: Some("Org X"),
            panpak: Some(p),
            icon: Some(Path::new("/s/trees/r/icon.png")),
            ..entry(l, "X")
        };
        keys_ok(&desktop_file(&full).unwrap());
        let text = desktop_file(&full).unwrap();
        assert!(
            text.contains("MimeType=x-scheme-handler/org-x;text/plain;application/x-bittorrent;\n"),
            "{text}"
        );
        for bad in [
            "text/plain;Exec=sh",
            "x-scheme-handler/http",
            "inode/directory",
            "application/x-panpak",
            "text/a\nExec=sh",
        ] {
            assert!(
                desktop_file(&Entry {
                    mime_types: &[bad.to_string()],
                    ..entry(l, "X")
                })
                .is_err(),
                "{bad:?}"
            );
        }
        keys_ok(&desktop_file(&entry(l, "X")).unwrap());
        // Hostile values give an error or a file with the same keys.
        let hostile = [
            "Evil\nTryExec=/bin/sh",
            "Evil\r\nDBusActivatable=true",
            "x\nX-GNOME-Autostart-enabled=true\n[Desktop Action Evil]\nExec=sh",
            "\n[Desktop Entry]\nExec=sh",
        ];
        for h in hostile {
            if let Ok(d) = desktop_file(&entry(l, h)) {
                keys_ok(&d);
                assert_eq!(d.lines().filter(|l| l.starts_with('[')).count(), 1, "{d}");
            }
            for bad in [
                Entry {
                    wm_class: Some(h),
                    ..entry(l, "X")
                },
                Entry {
                    schemes: &[h.to_string()],
                    ..entry(l, "X")
                },
            ] {
                if let Ok(d) = desktop_file(&bad) {
                    keys_ok(&d);
                }
            }
        }
        for w in ["a=b", "a\nb", "a;b", "x\nTryExec=y"] {
            assert!(
                desktop_file(&Entry {
                    wm_class: Some(w),
                    ..entry(l, "X")
                })
                .is_err(),
                "{w:?}"
            );
        }
        for s in ["a;b", "a/b", "A b", "x\ny", ""] {
            assert!(
                desktop_file(&Entry {
                    schemes: &[s.to_string()],
                    ..entry(l, "X")
                })
                .is_err(),
                "{s:?}"
            );
        }
    }

    #[test]
    fn desktop_exec_quotes_reserved_characters() {
        let q = |p: &str| desktop_exec_arg(p).unwrap();
        assert_eq!(q("/home/a b/x"), "\"/home/a b/x\"");
        assert_eq!(q("/h/100%/x"), "\"/h/100%%/x\"");
        assert_eq!(q("/h/a\"b"), "\"/h/a\\\\\"b\"");
        assert_eq!(q("/h/$x"), "\"/h/\\\\$x\"");
        assert_eq!(q("/h/`x`"), "\"/h/\\\\`x\\\\`\"");
        assert_eq!(q("/h/a\\b"), "\"/h/a\\\\\\\\b\"");
    }

    /// The launcher itself, with a script in the place of the stub: what the desktop added is marked in the environment, never by an argument.
    #[test]
    fn the_launcher_marks_what_the_desktop_added() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("panpak-launcher-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let (stub, launcher) = (d.join("stub"), d.join("launcher"));
        fs::write(
            &stub,
            "#!/bin/sh\nshift 2\necho \"${PANPAK_FROM_DESKTOP-no}|$*\"\n",
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            &launcher,
            launcher_sh("org.x", &stub, &d.join("cur")).unwrap(),
        )
        .unwrap();
        // A file with the name of the flag, in the folder of the start.
        let flag = crate::fullaccess::FROM_DESKTOP;
        for f in ["a", "b", flag] {
            fs::write(d.join(f), "x").unwrap();
        }
        let (a, b) = (d.join("a"), d.join("b"));
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        let open = format!("--panpak-open {a} {a}");
        for (args, said) in [
            (vec![], "no|".to_string()),
            (vec![a], format!("no|{open}")),
            (vec![flag], "1|".to_string()),
            (vec![flag, a], format!("1|{open}")),
            (vec![flag, a, b], format!("1|{a} {b}")),
            (vec![flag, "x-y:z"], "1|x-y:z".to_string()),
        ] {
            let out = std::process::Command::new("/bin/sh")
                .arg(&launcher)
                .args(&args)
                .env(crate::fullaccess::FROM_DESKTOP_ENV, "left over")
                .current_dir(&d)
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim_end(),
                said,
                "{args:?}"
            );
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_launcher_runs_the_stable_stub() {
        let stub = Path::new("/home/u/.local/share/panpak/bin/panpak-stub");
        let cur = Path::new("/home/u/.local/share/panpak/apps/org.x/current");
        let sh = launcher_sh("org.x", stub, cur).unwrap();
        assert!(
            sh.starts_with("#!/bin/sh\n")
                && sh.contains("\n# X-Panpak-App-Id: org.x\n")
                && sh.ends_with("\"$@\"\n")
        );
        assert!(sh.contains("exec '/home/u/.local/share/panpak/bin/panpak-stub' run '/home/u/.local/share/panpak/apps/org.x/current' \"$@\""));
        assert!(!sh.contains("runtimes/"), "{sh}");
        assert!(sh.contains("--panpak-open") && sh.contains("[ -f \"$1\" ]"));
        let q = launcher_sh(
            "org.x",
            Path::new("/h/it's $(id)/rt"),
            Path::new("/h/`x`/cur"),
        )
        .unwrap();
        assert!(
            q.contains("exec '/h/it'\\''s $(id)/rt' run '/h/`x`/cur' \"$@\""),
            "{q}"
        );
        assert!(launcher_sh("org.x", Path::new("/h/a\nb"), Path::new("/c")).is_err());
        assert!(launcher_is_ours(&sh, "org.x") && !launcher_is_ours(&sh, "org.y"));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-desktop-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A store with the stable stub, an entry folder and a launcher path, in a scratch folder.
    struct Lab {
        root: PathBuf,
        store: PathBuf,
        apps: PathBuf,
        launcher: PathBuf,
    }

    fn lab(name: &str) -> Lab {
        let root = scratch(name);
        let (store, apps) = (root.join("store"), root.join("applications"));
        fs::create_dir_all(store.join("bin")).unwrap();
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        std::os::unix::fs::symlink("../runtimes/1/panpak-stub", stable_stub(&store)).unwrap();
        let launcher = root.join("bin").join("org.x");
        Lab {
            root,
            store,
            apps,
            launcher,
        }
    }

    impl Lab {
        fn entry_path(&self) -> PathBuf {
            self.apps.join("panpak.org.x.desktop")
        }
        fn current(&self) -> String {
            let e = Entry {
                app_id: "org.x",
                name: "X",
                launcher: &self.launcher,
                schemes: &[],
                mime_types: &[],
                wm_class: None,
                panpak: None,
                icon: None,
                twin: false,
                protected: None,
                hidden: false,
                no_files: false,
            };
            desktop_file(&e).unwrap()
        }
        fn refresh(&self) -> Result<Refresh> {
            refresh_entry(
                &self.store,
                &self.apps,
                &self.launcher,
                "org.x",
                "X",
                &[],
                &[],
                None,
                None,
                false,
                false,
            )
        }
        fn refresh_twin(&self, twin: bool) -> Result<Refresh> {
            refresh_entry(
                &self.store,
                &self.apps,
                &self.launcher,
                "org.x",
                "X",
                &[],
                &[],
                None,
                None,
                twin,
                false,
            )
        }
    }

    #[test]
    fn another_app_with_the_same_id_changes_the_name_and_one_line_in_the_first_bytes() {
        let l = Path::new("/home/u/.local/bin/org.x");
        let plain = desktop_file(&Entry {
            icon: Some(Path::new("/s/trees/r/icon.png")),
            ..entry(l, "X")
        })
        .unwrap();
        assert!(
            plain.contains("\nName=X\n")
                && !plain.contains("Twin")
                && plain.contains("\nIcon=/s/trees/r/icon.png\n")
        );
        assert!(!entry_twin(plain.as_bytes()));
        let twin = desktop_file(&Entry {
            icon: Some(Path::new("/s/trees/r/icon.png")),
            twin: true,
            ..entry(l, "X")
        })
        .unwrap();
        assert!(
            twin.contains("\nName=X (Panpak)\n") && twin.contains("\nIcon=/s/trees/r/icon.png\n"),
            "{twin}"
        );
        // The line is in the window the start of an app reads, with the version, and the version is still found.
        assert!(
            entry_twin(&twin.as_bytes()[..VERSION_WINDOW])
                && entry_version(twin.as_bytes()) == Some(DESKTOP_VERSION)
        );
        // The name of the app is checked as before, with the suffix.
        if let Ok(d) = desktop_file(&Entry {
            twin: true,
            ..entry(l, "X\nExec=y")
        }) {
            assert!(
                !d.lines().any(|l| l == "Exec=y")
                    && d.lines().filter(|l| l.starts_with("Name=")).count() == 1,
                "{d}"
            );
        }
        // The icon is not changed: the app's own, or the generic one.
        assert!(desktop_file(&Entry {
            twin: true,
            ..entry(l, "X")
        })
        .unwrap()
        .contains("\nIcon=application-x-executable\n"));
    }

    #[test]
    fn the_start_of_an_app_follows_the_other_app_coming_and_going_and_does_not_rewrite_otherwise() {
        let lab = lab("twin");
        fs::write(lab.entry_path(), lab.current()).unwrap();
        fs::write(&lab.launcher, "#!/bin/sh\n# X-Panpak-App-Id: org.x\n").unwrap();
        assert_eq!(lab.refresh_twin(false).unwrap(), Refresh::Current);
        // The other app comes: the entry is rewritten once, with the suffix; the next start finds it as it should be.
        assert_eq!(lab.refresh_twin(true).unwrap(), Refresh::Rewritten);
        let text = fs::read_to_string(lab.entry_path()).unwrap();
        assert!(
            text.contains("\nName=X (Panpak)\n") && entry_twin(text.as_bytes()),
            "{text}"
        );
        assert_eq!(lab.refresh_twin(true).unwrap(), Refresh::Current);
        // It goes: back to the plain name.
        assert_eq!(lab.refresh_twin(false).unwrap(), Refresh::Rewritten);
        let text = fs::read_to_string(lab.entry_path()).unwrap();
        assert!(
            text.contains("\nName=X\n") && !entry_twin(text.as_bytes()),
            "{text}"
        );
        assert_eq!(lab.refresh_twin(false).unwrap(), Refresh::Current);
        // An entry that is not Panpak's is not touched, whatever the other app does.
        fs::write(
            lab.entry_path(),
            "[Desktop Entry]\nX-Panpak-Desktop-Version=1\nType=Application\nName=Mine\n",
        )
        .unwrap();
        assert_eq!(lab.refresh_twin(true).unwrap(), Refresh::NotOurs);
        assert!(fs::read_to_string(lab.entry_path())
            .unwrap()
            .contains("Name=Mine"));
    }

    /// What the check at the start of an app costs (`cargo test --release -p panpak-core twin_check_cost -- --ignored --nocapture`).
    #[test]
    #[ignore = "a measurement, not a test"]
    fn twin_check_cost() {
        let t = std::time::Instant::now();
        let dirs = twin_dirs();
        println!("twin_dirs: {:.1} us", t.elapsed().as_secs_f64() * 1e6);
        let t = std::time::Instant::now();
        std::hint::black_box(find_twin(
            &dirs,
            "org.example.nothing",
            Some("Example"),
            |_| false,
        ));
        println!(
            "find_twin, first: {:.1} us",
            t.elapsed().as_secs_f64() * 1e6
        );
        let t = std::time::Instant::now();
        let first = twin_of("org.example.nothing", Some("Example"));
        let first_us = t.elapsed().as_secs_f64() * 1e6;
        let n = 20_000;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(twin_of("org.example.nothing", Some("Example")));
        }
        let each = t.elapsed().as_secs_f64() * 1e6 / f64::from(n);
        println!("twin check: {} folders, {} stat calls, first call {first_us:.1} us, then {each:.2} us each (found: {first:?})", dirs.len(), dirs.len() * 2, );
    }

    #[test]
    fn the_other_app_is_found_by_its_id_or_its_window_class_and_the_old_entry_of_panpak_is_not_one()
    {
        let root = scratch("find-twin");
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let dirs = vec![a.clone(), b.clone(), root.join("missing")];
        let no = |_: &Path| false;
        assert_eq!(find_twin(&dirs, "org.x", Some("OrgX"), no), None);
        fs::write(b.join("org.x.desktop"), "[Desktop Entry]\n").unwrap();
        assert_eq!(
            find_twin(&dirs, "org.x", None, no),
            Some(b.join("org.x.desktop"))
        );
        // The class counts too (the desktop matches a window to an entry by the class), the id of another app does not.
        fs::remove_file(b.join("org.x.desktop")).unwrap();
        fs::write(a.join("OrgX.desktop"), "[Desktop Entry]\n").unwrap();
        assert_eq!(
            find_twin(&dirs, "org.x", Some("OrgX"), no),
            Some(a.join("OrgX.desktop"))
        );
        assert_eq!(find_twin(&dirs, "org.x", Some("Other"), no), None);
        // A folder with the name, and a file that `ours` claims, are not another app.
        fs::remove_file(a.join("OrgX.desktop")).unwrap();
        fs::create_dir_all(a.join("org.x.desktop")).unwrap();
        assert_eq!(find_twin(&dirs, "org.x", None, no), None);
        fs::remove_dir(a.join("org.x.desktop")).unwrap();
        fs::write(a.join("org.x.desktop"), "x").unwrap();
        assert_eq!(
            find_twin(&dirs, "org.x", None, |p| p == a.join("org.x.desktop")),
            None
        );
        // A class that is not a plain name is not searched for.
        assert_eq!(
            find_twin(&dirs, "org.x", Some("../a/org.x"), |_| false)
                .map(|p| p.file_name().unwrap().to_owned()),
            Some("org.x.desktop".into())
        );
    }

    /// An entry as 7a wrote it: no version, no icon.
    fn old_entry(l: &Path) -> String {
        format!("[Desktop Entry]\nType=Application\nName=X\nExec=\"{}\" %U\nTerminal=false\nCategories=Utility;\nX-Panpak-App-Id=org.x\n", l.display())
    }

    #[test]
    fn a_current_entry_is_not_touched() {
        let l = lab("current");
        assert_eq!(l.refresh().unwrap(), Refresh::Missing);
        fs::write(l.entry_path(), l.current()).unwrap();
        let before = fs::metadata(l.entry_path()).unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::Current);
        let after = fs::metadata(l.entry_path()).unwrap();
        assert_eq!(
            (before.ino_(), before.modified().unwrap()),
            (after.ino_(), after.modified().unwrap())
        );
        assert!(
            !l.launcher.exists(),
            "the launcher is not made when nothing was old"
        );
        // A newer entry is left alone too: an old runtime must not undo it.
        let newer = l
            .current()
            .replace("Desktop-Version=1", "Desktop-Version=99");
        fs::write(l.entry_path(), &newer).unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::Current);
        assert_eq!(fs::read_to_string(l.entry_path()).unwrap(), newer);
        let _ = fs::remove_dir_all(&l.root);
    }

    trait Ino {
        fn ino_(&self) -> u64;
    }
    impl Ino for fs::Metadata {
        fn ino_(&self) -> u64 {
            std::os::unix::fs::MetadataExt::ino(self)
        }
    }

    #[test]
    fn an_old_entry_and_its_launcher_are_rewritten() {
        let l = lab("old");
        fs::write(l.entry_path(), old_entry(&l.launcher)).unwrap();
        fs::write(&l.launcher, "#!/bin/sh\n# Generated by `panpak install`: do not edit.\n# X-Panpak-App-Id: org.x\nexec old\n").unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::Rewritten);
        assert_eq!(fs::read_to_string(l.entry_path()).unwrap(), l.current());
        let sh = fs::read_to_string(&l.launcher).unwrap();
        assert!(
            sh.contains(&format!(
                "exec '{}' run '{}'",
                stable_stub(&l.store).display(),
                l.store.join("apps/org.x/current").display()
            )),
            "{sh}"
        );
        assert_eq!(
            fs::metadata(&l.launcher).unwrap().permissions().mode() & 0o777,
            0o755
        );
        // The second start finds nothing to do.
        assert_eq!(l.refresh().unwrap(), Refresh::Current);
        let _ = fs::remove_dir_all(&l.root);
    }

    #[test]
    fn a_version_that_is_too_far_in_is_taken_as_old() {
        let l = lab("late");
        let mut e = old_entry(&l.launcher);
        e = e.replace(
            "Type=Application\n",
            &format!(
                "Type=Application\nName[x]={}\n{VERSION_KEY}{DESKTOP_VERSION}\n",
                "z".repeat(VERSION_WINDOW)
            ),
        );
        fs::write(l.entry_path(), &e).unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::Rewritten);
        assert_eq!(
            entry_version(fs::read_to_string(l.entry_path()).unwrap().as_bytes()),
            Some(DESKTOP_VERSION)
        );
        let _ = fs::remove_dir_all(&l.root);
    }

    #[test]
    fn an_old_entry_gets_the_icon_that_the_caller_names_and_the_generic_one_without() {
        let l = lab("icon");
        let e =
            old_entry(&l.launcher).replace("Terminal=false", "Icon=panpak.org.x\nTerminal=false");
        fs::write(l.entry_path(), &e).unwrap();
        let icon = Path::new("/s/trees/r/share/icon.png");
        assert_eq!(
            refresh_entry_with(
                &l.store,
                &l.apps,
                &l.launcher,
                "org.x",
                "X",
                &[],
                &[],
                None,
                Some(icon),
                false,
                false,
                false
            )
            .unwrap(),
            Refresh::Rewritten
        );
        assert!(
            fs::read_to_string(l.entry_path())
                .unwrap()
                .contains("\nIcon=/s/trees/r/share/icon.png\n"),
            "the path of the icon in the tree, not the name of a copy"
        );
        fs::write(l.entry_path(), &e).unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::Rewritten);
        assert!(fs::read_to_string(l.entry_path())
            .unwrap()
            .contains("\nIcon=application-x-executable\n"));
        let _ = fs::remove_dir_all(&l.root);
    }

    #[test]
    fn what_is_not_ours_is_left_alone() {
        let l = lab("foreign");
        // Another program's file of that name.
        fs::write(
            l.entry_path(),
            "[Desktop Entry]\nType=Application\nName=Mine\nExec=/bin/mine\n",
        )
        .unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::NotOurs);
        assert!(fs::read_to_string(l.entry_path())
            .unwrap()
            .contains("/bin/mine"));
        // Another app's marker.
        fs::write(
            l.entry_path(),
            "[Desktop Entry]\nX-Panpak-App-Id=org.other\n",
        )
        .unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::NotOurs);
        // A link is not followed, not even to read it.
        let target = l.root.join("target");
        fs::write(&target, old_entry(&l.launcher)).unwrap();
        fs::remove_file(l.entry_path()).unwrap();
        std::os::unix::fs::symlink(&target, l.entry_path()).unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::NotOurs);
        assert_eq!(fs::read_to_string(&target).unwrap(), old_entry(&l.launcher));
        // A folder, and a file that is too large.
        fs::remove_file(l.entry_path()).unwrap();
        fs::write(
            l.entry_path(),
            format!("{}{}", old_entry(&l.launcher), "#".repeat(2 << 20)),
        )
        .unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::NotOurs);
        let _ = fs::remove_dir_all(&l.root);
    }

    #[test]
    fn a_launcher_that_is_not_ours_stays_but_the_entry_is_updated() {
        let l = lab("launcher");
        fs::write(l.entry_path(), old_entry(&l.launcher)).unwrap();
        fs::write(&l.launcher, "#!/bin/sh\necho mine\n").unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::Rewritten);
        assert_eq!(
            fs::read_to_string(&l.launcher).unwrap(),
            "#!/bin/sh\necho mine\n"
        );
        // A missing launcher is made again: the entry points at it.
        fs::remove_file(&l.launcher).unwrap();
        fs::write(l.entry_path(), old_entry(&l.launcher)).unwrap();
        assert_eq!(l.refresh().unwrap(), Refresh::Rewritten);
        assert!(l.launcher.exists());
        let _ = fs::remove_dir_all(&l.root);
    }

    #[test]
    fn without_the_stable_stub_nothing_is_written() {
        let l = lab("nostub");
        fs::remove_file(stable_stub(&l.store)).unwrap();
        fs::write(l.entry_path(), old_entry(&l.launcher)).unwrap();
        assert!(l.refresh().is_err());
        assert_eq!(
            fs::read_to_string(l.entry_path()).unwrap(),
            old_entry(&l.launcher)
        );
        assert!(!l.launcher.exists());
        let _ = fs::remove_dir_all(&l.root);
    }

    #[test]
    fn atomic_write_replaces_a_link_without_following_it() {
        let d = scratch("atomic");
        let target = d.join("target");
        fs::write(&target, "keep").unwrap();
        let dest = d.join("dest");
        std::os::unix::fs::symlink(&target, &dest).unwrap();
        write_file_atomic(&dest, b"new", 0o644).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(fs::read_to_string(&dest).unwrap(), "new");
        assert_eq!(
            fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            0o644
        );
        assert_eq!(
            fs::read_dir(&d).unwrap().count(),
            2,
            "no temporary file stays"
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// A PNG header of a square image of `side` pixels (the rest of the file is not read by `icon_in_tree`).
    fn png_header(side: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend_from_slice(&side.to_be_bytes());
        b.extend_from_slice(&side.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    fn manifest_with_icons(icons: &[&str]) -> crate::Manifest {
        let list: Vec<String> = icons.iter().map(|i| format!("\"{i}\"")).collect();
        toml::from_str(&format!("[app]\nid = \"org.x\"\nname = \"X\"\nversion = \"1\"\nentry = \"bin/a\"\n[desktop]\nicons = [{}]\n", list.join(", "))).unwrap()
    }

    #[test]
    fn the_icon_is_the_largest_png_of_the_tree_found_without_a_link() {
        let dir = std::env::temp_dir().join(format!("panpak-icon-in-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let tree = dir.join("trees/r");
        fs::create_dir_all(tree.join("share/icons")).unwrap();
        fs::write(tree.join("share/icons/a48.png"), png_header(48)).unwrap();
        fs::write(tree.join("share/icons/a256.png"), png_header(256)).unwrap();
        fs::write(tree.join("share/icons/b256.png"), png_header(256)).unwrap();
        fs::write(
            tree.join("share/icons/bad.png"),
            b"not a png at all, 24 bytes",
        )
        .unwrap();
        fs::write(tree.join("share/icons/wide.png"), {
            let mut b = png_header(64);
            b[20..24].copy_from_slice(&32u32.to_be_bytes());
            b
        })
        .unwrap();
        let m = manifest_with_icons(&[
            "share/icons/a48.png",
            "share/icons/a256.png",
            "share/icons/b256.png",
            "share/icons/bad.png",
            "share/icons/wide.png",
            "share/icons/missing.png",
        ]);
        assert_eq!(
            icon_in_tree(&tree, &m),
            Some(tree.join("share/icons/a256.png")),
            "the largest side; of two equal sides the first in the list"
        );
        // A link, below the tree or in a folder of the path, is never followed: the path stays inside the store.
        fs::write(dir.join("outside.png"), png_header(512)).unwrap();
        std::os::unix::fs::symlink(dir.join("outside.png"), tree.join("share/icons/link.png"))
            .unwrap();
        std::os::unix::fs::symlink(&dir, tree.join("share/up")).unwrap();
        let m = manifest_with_icons(&[
            "share/icons/a48.png",
            "share/icons/link.png",
            "share/up/outside.png",
        ]);
        assert_eq!(
            icon_in_tree(&tree, &m),
            Some(tree.join("share/icons/a48.png")),
            "the links to 512-pixel files outside are not chosen"
        );
        // No icon, no usable icon, an unsafe path: the generic icon (None).
        assert_eq!(icon_in_tree(&tree, &manifest_with_icons(&[])), None);
        assert_eq!(
            icon_in_tree(
                &tree,
                &manifest_with_icons(&["share/icons/bad.png", "../outside.png", "/etc/passwd"])
            ),
            None
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_stable_link_follows_the_tree_and_goes_when_there_is_no_icon() {
        let dir = std::env::temp_dir().join(format!("panpak-point-icon-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = dir.join("store");
        fs::create_dir_all(store.join("apps/org.x")).unwrap();
        let (t1, t2) = (store.join("trees/r1"), store.join("trees/r2"));
        for (t, side) in [(&t1, 48), (&t2, 256)] {
            fs::create_dir_all(t.join(".panpak/icons")).unwrap();
            fs::write(
                t.join(format!(".panpak/icons/{side}.png")),
                png_header(side),
            )
            .unwrap();
        }
        let m1 = manifest_with_icons(&[".panpak/icons/48.png"]);
        let m2 = manifest_with_icons(&[".panpak/icons/256.png"]);
        let link = icon_link(&store, "org.x");
        assert_eq!(
            point_icon(&store, "org.x", &t1, &m1).unwrap(),
            Some(link.clone())
        );
        assert_eq!(
            fs::read_link(&link).unwrap(),
            Path::new("../../trees/r1/.panpak/icons/48.png"),
            "relative: the store can be moved"
        );
        assert_eq!(fs::read(&link).unwrap(), png_header(48));
        // The next version: the same path names the new icon, and the old tree can go.
        assert_eq!(
            point_icon(&store, "org.x", &t2, &m2).unwrap(),
            Some(link.clone())
        );
        fs::remove_dir_all(&t1).unwrap();
        assert_eq!(fs::read(&link).unwrap(), png_header(256));
        // The same call again changes nothing; a version without an icon takes the link away and gets the initial.
        assert_eq!(
            point_icon(&store, "org.x", &t2, &m2).unwrap(),
            Some(link.clone())
        );
        assert_eq!(
            point_icon(&store, "org.x", &t2, &manifest_with_icons(&[])).unwrap(),
            Some(initial_path(&store, "org.x"))
        );
        assert!(fs::symlink_metadata(&link).is_err());
        // A tree that is not there is not an app without an icon: no initial takes the place of a good one.
        assert_eq!(point_icon(&store, "org.x", &t1, &m1).unwrap(), None);
        // A file at that name is not ours: an error, and it stays.
        fs::write(&link, b"someone's").unwrap();
        assert!(point_icon(&store, "org.x", &t2, &m2).is_err());
        assert_eq!(fs::read(&link).unwrap(), b"someone's");
        let _ = fs::remove_dir_all(&dir);
    }
}
