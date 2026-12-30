// SPDX-License-Identifier: MIT OR Apache-2.0
//! Manifest fields that become file names, paths or text shown to the user.
//!
//! A valid signature only proves who wrote the manifest, not that its fields are
//! safe: `verify` calls `validate_manifest` after the signature check, so every
//! command and the stub refuse a bad field even in a signed package.
//! Grammar of `app.id` and the other rules: PANPAK-FORMAT.md §3.1.
use crate::{coded, safe_path, ErrorCode, HomePath, Launch, Manifest, MAX_PATH_LEN};
use anyhow::Result;

/// Longest accepted `app.id`, in bytes.
pub const MAX_APP_ID_LEN: usize = 128;
const MAX_LABEL_LEN: usize = 63;
const MAX_VERSION_LEN: usize = 64;
const MAX_NAME_LEN: usize = 256;
const MAX_URL_LEN: usize = 2048;
const MAX_SONAME_LEN: usize = 255;
const MAX_LAUNCH_ITEMS: usize = 64;
const MAX_LAUNCH_LEN: usize = 4096;
const MAX_ENV_NAME_LEN: usize = 128;
const MAX_HOME_PATHS: usize = 32;

/// Placeholders allowed in `launch.args` and `launch.env` values. The stub replaces
/// each one with the private folder of the app. No other `${...}` is valid.
pub const PLACEHOLDERS: &[&str] = &[
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "TMPDIR",
];

/// Variables a manifest MUST NOT set in `launch.env`: they change how code is
/// loaded or what the sandbox protects, or the stub sets them itself.
pub const FORBIDDEN_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "XDG_RUNTIME_DIR",
    "PYTHONPATH",
    "PYTHONHOME",
    "PERL5LIB",
    "NODE_OPTIONS",
    "ELECTRON_RUN_AS_NODE",
    "GIO_MODULE_DIR",
    "GTK_MODULES",
    "GTK_PATH",
    "QT_PLUGIN_PATH",
    // Set by the stub from the private folders.
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_DIRS",
    "XDG_DATA_DIRS",
    "TMPDIR",
    "SQLITE_TMPDIR",
];
/// Forbidden variable name prefixes (`LD_*` and `PANPAK_*`).
pub const FORBIDDEN_ENV_PREFIXES: &[&str] = &["LD_", "PANPAK_"];

/// Too broad: refused as they are, together with the home itself, "." and the empty
/// path. A path under them is fine (for example `.config/example-app`).
pub const BROAD_HOME_PATHS: &[&str] = &[".config", ".local", ".local/share", ".cache"];

/// Home paths a manifest MUST NOT ask for. A path is refused when it is one of
/// these, lies under one, or contains one. The list is incomplete by nature: it
/// names the places that run code at login or hold credentials and configuration
/// of other programs.
pub const FORBIDDEN_HOME_PATHS: &[&str] = &[
    // Run code at login, shell or session start.
    ".config/autostart",
    ".config/systemd",
    ".config/environment.d",
    ".local/bin",
    ".local/share/applications",
    ".xinitrc",
    ".xsession",
    ".xsessionrc",
    ".xprofile",
    ".Xresources",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".zshrc",
    ".zprofile",
    ".zshenv",
    ".pam_environment",
    // File manager and desktop integration.
    ".local/share/nautilus",
    ".local/share/nemo",
    ".local/share/kio",
    ".config/mimeapps.list",
    // Panpak itself.
    ".config/panpak",
    ".local/share/panpak",
    ".cache/panpak",
    // Editors, shells, window managers, terminals and git.
    ".config/git",
    ".gitconfig",
    ".config/fish",
    ".config/nvim",
    ".vimrc",
    ".vim",
    ".emacs",
    ".emacs.d",
    ".config/i3",
    ".config/sway",
    ".config/hypr",
    ".config/openbox",
    ".config/kitty",
    ".config/alacritty",
    // Credentials and keys.
    ".ssh",
    ".gnupg",
    ".pki",
    ".password-store",
    ".local/share/keyrings",
    ".mozilla",
    ".config/google-chrome",
    ".config/chromium",
    ".netrc",
    ".git-credentials",
    ".config/gh",
    ".docker",
    ".kube",
    ".aws",
    ".cargo",
    ".npmrc",
];

/// Escaped, truncated copy of untrusted text, safe to put in a message.
fn shown(s: &str) -> String {
    let t: String = s.chars().take(48).collect();
    format!("{t:?}")
}

/// The categories of `permissions.devices` that this panpak implements (each gives the hot-plug notices of §3.1.5; `camera` also the camera), and the names that are
/// reserved for categories that give access to device files and are not implemented: a reader that finds one of them, or a name it does not know, says "update panpak".
pub const DEVICE_CATEGORIES: &[&str] = &["gamepad", "camera"];
pub const DEVICE_CATEGORIES_RESERVED: &[&str] = &["input", "usb"];

/// `permissions.devices`: one to four different categories, all of them known.
fn check_devices(list: &[String]) -> Result<()> {
    if list.is_empty()
        || list.len() > 4
        || list.iter().enumerate().any(|(i, x)| list[..i].contains(x))
    {
        return Err(bad_field(
            "permissions.devices",
            "must be a list of one to four different categories (leave it out for none)",
        ));
    }
    for c in list {
        if !DEVICE_CATEGORIES.contains(&c.as_str()) {
            let why = if DEVICE_CATEGORIES_RESERVED.contains(&c.as_str()) {
                "is reserved for a later version and does nothing in this one"
            } else {
                "is not a category that this panpak knows"
            };
            return Err(coded(
                ErrorCode::E0002,
                format!("permissions.devices {c:?} {why}: update panpak to the latest version"),
            ));
        }
    }
    Ok(())
}

/// The values of `permissions.host` that this panpak implements (PANPAK-FORMAT.md §3.1.14). A value of the right form that is not here
/// needs a newer panpak.
pub const HOST_VALUES: &[&str] = &["never", "always", "on-request"];

/// `permissions.x11`: a word that this panpak does not implement is "update panpak", as for `host`.
fn check_x11(p: &crate::Permissions) -> Result<()> {
    match &p.x11 {
        Some(crate::X11::Word(w)) if w != crate::X11_FALLBACK => Err(coded(
            ErrorCode::E0002,
            format!("this package asks for X11 in a way ({w:?}) that this panpak does not know: update panpak to the latest version"),
        )),
        _ => Ok(()),
    }
}

/// `permissions.host`, `permissions.home` and `permissions.host_files` (§3.1.14). A malformed `host` is a bad field; a well formed one that this
/// panpak does not implement is "update panpak", as for `inner_sandbox`. `host_files = "rw"` is reserved for a later version.
fn check_outside(p: &crate::Permissions) -> Result<()> {
    if let Some(v) = &p.host {
        if v.is_empty()
            || v.len() > 32
            || !v
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(bad_field(
                "permissions.host",
                "must be 1 to 32 characters of a-z, 0-9 and -",
            ));
        }
        if !HOST_VALUES.contains(&v.as_str()) {
            return Err(coded(
                ErrorCode::E0002,
                format!("this package asks to run outside the isolation in a way ({v:?}) that this panpak does not know: update panpak to the latest version"),
            ));
        }
    }
    if let Some(v) = &p.home {
        if v != "ro" && v != "rw" {
            return Err(bad_field("permissions.home", "must be \"ro\" or \"rw\""));
        }
    }
    if let Some(v) = &p.host_files {
        if v == "rw" {
            return Err(coded(
                ErrorCode::E0002,
                "permissions.host_files \"rw\" is reserved for a later version and does nothing in this one: update panpak to the latest version",
            ));
        }
        if v != "ro" {
            return Err(bad_field("permissions.host_files", "must be \"ro\""));
        }
    }
    Ok(())
}

pub(crate) fn bad_field(field: &str, why: &str) -> anyhow::Error {
    coded(
        ErrorCode::E0007,
        format!("invalid manifest field {field}: {why}"),
    )
}

/// `app.id`: a D-Bus and Flatpak style name, ASCII only. The XDG portals identify
/// an app by this id.
///
/// ```text
/// app-id  = segment 1*( "." segment )     ; 2 segments or more, 128 bytes at most
/// segment = ( ALPHA / "_" ) *62( ALPHA / DIGIT / "_" / "-" )   ; 1 to 63 bytes
/// ```
/// So an id has no segment starting with a digit or a hyphen (the launcher is named
/// after the id, and a name starting with `-` would be read as an option), no `/`, no empty or leading or
/// trailing dot segment, no `..`, no control character and no NUL.
pub fn validate_app_id(id: &str) -> Result<()> {
    let bad = |why: &str| {
        coded(
            ErrorCode::E0006,
            format!("invalid app.id {}: {why}", shown(id)),
        )
    };
    if id.is_empty() {
        return Err(bad("empty"));
    }
    if id.len() > MAX_APP_ID_LEN {
        return Err(bad(&format!("longer than {MAX_APP_ID_LEN} bytes")));
    }
    if !id.is_ascii() {
        return Err(bad("not ASCII"));
    }
    let segments: Vec<&str> = id.split('.').collect();
    if segments.len() < 2 {
        return Err(bad("needs at least two segments, e.g. org.example.app"));
    }
    for seg in segments {
        if seg.is_empty() {
            return Err(bad("empty segment (leading, trailing or doubled dot)"));
        }
        if seg.len() > MAX_LABEL_LEN {
            return Err(bad(&format!("segment longer than {MAX_LABEL_LEN} bytes")));
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(bad("segments may contain only A-Z, a-z, 0-9, '_' and '-'"));
        }
        if seg.as_bytes()[0].is_ascii_digit() || seg.as_bytes()[0] == b'-' {
            return Err(bad("a segment must not start with a digit or '-'"));
        }
    }
    Ok(())
}

/// The longest entry of `sockets_allow`: the path of a Unix socket has at most 107 bytes, once its variable is replaced.
const MAX_SOCKET_LEN: usize = 256;

/// `desktop.icons`: of a package (`.png` alone), or of the `panpak.toml` that `pack` reads, where they are the pictures that the icon is made from.
pub fn icon_paths(icons: &[String], ends: &[&str]) -> Result<()> {
    if icons.len() > 6 {
        return Err(bad_field("desktop.icons", "more than 6 icons"));
    }
    for (i, f) in icons.iter().enumerate() {
        let named = ends.iter().any(|e| f.to_ascii_lowercase().ends_with(e));
        if f.len() > MAX_PATH_LEN || safe_path(f).is_err() || !named {
            let (f, ends) = (shown(f), ends.join(" or "));
            let why = format!("{f}: must be a relative path to a {ends} file, without '.', '..' or empty segments");
            return Err(bad_field("desktop.icons", &why));
        }
        if icons[..i].contains(f) {
            let twice = format!("{} listed twice", shown(f));
            return Err(bad_field("desktop.icons", &twice));
        }
    }
    Ok(())
}

/// Characters that must never reach a terminal, a file name or a .desktop file:
/// controls (C0, DEL, C1), line and paragraph separators, bidirectional controls.
pub(crate) fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Free text for display: not empty, bounded, no unsafe character.
pub(crate) fn display_text(field: &str, s: &str, max: usize) -> Result<()> {
    if s.is_empty() {
        return Err(bad_field(field, "empty"));
    }
    if s.len() > max {
        return Err(bad_field(field, &format!("longer than {max} bytes")));
    }
    if s.chars().any(is_unsafe_char) {
        return Err(bad_field(
            field,
            "contains a control, line-separator or bidirectional character",
        ));
    }
    Ok(())
}

/// `app.version`: starts with a letter or digit, then `[0-9A-Za-z._+~-]`, 64 bytes at most.
fn version(field: &str, s: &str) -> Result<()> {
    let ok = !s.is_empty()
        && s.len() <= MAX_VERSION_LEN
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+~-".contains(&b));
    if ok {
        Ok(())
    } else {
        Err(bad_field(field, "must start with a letter or digit and use only A-Z a-z 0-9 . _ + ~ -, 64 bytes at most"))
    }
}

/// Library names in `[abi]` (SONAMEs and globs): they name links in the farm directory.
fn soname(field: &str, s: &str) -> Result<()> {
    let ok = !s.is_empty()
        && s.len() <= MAX_SONAME_LEN
        && s != "."
        && s != ".."
        && s.bytes().all(|b| (0x21..=0x7e).contains(&b) && b != b'/');
    if ok {
        Ok(())
    } else {
        Err(bad_field(
            field,
            "library names are printable ASCII without '/', ' ', '.' or '..'",
        ))
    }
}

/// Text with no control character, bounded; `${...}` only for `PLACEHOLDERS`.
fn launch_text(field: &str, s: &str) -> Result<()> {
    if s.len() > MAX_LAUNCH_LEN {
        return Err(bad_field(
            field,
            &format!("longer than {MAX_LAUNCH_LEN} bytes"),
        ));
    }
    if s.chars().any(char::is_control) {
        return Err(bad_field(field, "contains a control character"));
    }
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        let after = &rest[i + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| bad_field(field, "unterminated '${'"))?;
        if !PLACEHOLDERS.contains(&&after[..end]) {
            return Err(bad_field(
                field,
                &format!("unknown placeholder {}", shown(&rest[i..i + 3 + end])),
            ));
        }
        rest = &after[end + 1..];
    }
    Ok(())
}

fn env_name_ok(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= MAX_ENV_NAME_LEN
        && (b[0].is_ascii_uppercase() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

fn launch(l: &Launch) -> Result<()> {
    let args = l.args.as_deref().unwrap_or_default();
    if args.len() > MAX_LAUNCH_ITEMS {
        return Err(bad_field(
            "launch.args",
            &format!("more than {MAX_LAUNCH_ITEMS} items"),
        ));
    }
    for a in args {
        launch_text("launch.args", a)?;
    }
    if let Some(env) = &l.env {
        if env.len() > MAX_LAUNCH_ITEMS {
            return Err(bad_field(
                "launch.env",
                &format!("more than {MAX_LAUNCH_ITEMS} variables"),
            ));
        }
        for (k, v) in env {
            if !env_name_ok(k) {
                return Err(bad_field(
                    "launch.env",
                    &format!("variable name {} must match [A-Z_][A-Z0-9_]*", shown(k)),
                ));
            }
            if FORBIDDEN_ENV.contains(&k.as_str())
                || FORBIDDEN_ENV_PREFIXES.iter().any(|p| k.starts_with(p))
            {
                return Err(bad_field(
                    "launch.env",
                    &format!("variable {k} is not allowed"),
                ));
            }
            launch_text("launch.env", v)?;
        }
    }
    Ok(())
}

/// True if `a` is `b`, lies under `b`, or contains `b` (whole path segments).
fn overlaps(a: &str, b: &str) -> bool {
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

/// Why a relative path in the home folder is not allowed, or None. The same rules for `home_paths`
/// and for the folders found in `user-dirs.dirs`.
pub fn home_rel_problem(p: &str) -> Option<String> {
    if p.is_empty() || p == "." {
        return Some("the home folder itself is not allowed".to_string());
    }
    if p.len() > MAX_PATH_LEN || !p.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Some("path must be printable ASCII and not too long".to_string());
    }
    if p.starts_with('/') || p.ends_with('/') {
        return Some("path must be relative, with no leading or trailing '/'".to_string());
    }
    if p.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return Some("path must not contain empty, '.' or '..' segments".to_string());
    }
    if BROAD_HOME_PATHS.contains(&p) {
        return Some(format!("path {} is too broad", shown(p)));
    }
    FORBIDDEN_HOME_PATHS
        .iter()
        .find(|f| overlaps(p, f))
        .map(|f| format!("path {} overlaps the protected path {f}", shown(p)))
}

fn home_paths(list: &[HomePath]) -> Result<()> {
    const F: &str = "permissions.home_paths";
    if list.len() > MAX_HOME_PATHS {
        return Err(bad_field(F, &format!("more than {MAX_HOME_PATHS} paths")));
    }
    for (i, h) in list.iter().enumerate() {
        let p = h.path.as_str();
        if let Some(why) = home_rel_problem(p) {
            return Err(bad_field(F, &why));
        }
        if h.access != "ro" && h.access != "rw" {
            return Err(bad_field(F, "access must be \"ro\" or \"rw\""));
        }
        if list[..i].iter().any(|o| o.path == h.path) {
            return Err(bad_field(F, &format!("path {} listed twice", shown(p))));
        }
    }
    Ok(())
}

fn xdg_dirs(list: &[crate::XdgDir]) -> Result<()> {
    const F: &str = "permissions.xdg_dirs";
    if list.len() > crate::XDG_DIR_NAMES.len() {
        return Err(bad_field(F, "more entries than there are user folders"));
    }
    for (i, d) in list.iter().enumerate() {
        if !crate::XDG_DIR_NAMES.contains(&d.name.as_str()) {
            return Err(bad_field(
                F,
                &format!(
                    "name {} is not one of {}",
                    shown(&d.name),
                    crate::XDG_DIR_NAMES.join(", ")
                ),
            ));
        }
        if d.access != "ro" && d.access != "rw" {
            return Err(bad_field(F, "access must be \"ro\" or \"rw\""));
        }
        if list[..i].iter().any(|o| o.name == d.name) {
            return Err(bad_field(F, &format!("{} listed twice", d.name)));
        }
    }
    Ok(())
}

fn desktop(d: &crate::Desktop) -> Result<()> {
    const F: &str = "desktop.schemes";
    let list = d.schemes.as_deref().unwrap_or_default();
    if list.len() > 8 {
        return Err(bad_field(F, "more than 8 schemes"));
    }
    for (i, sc) in list.iter().enumerate() {
        if let Err(why) = crate::check_scheme_name(sc) {
            return Err(bad_field(F, &format!("{}: {why}", shown(sc))));
        }
        if list[..i].contains(sc) {
            return Err(bad_field(F, &format!("{sc} listed twice")));
        }
    }
    let mimes = d.mime_types.as_deref().unwrap_or_default();
    if mimes.len() > crate::MAX_MIME_TYPES {
        return Err(bad_field(
            "desktop.mime_types",
            &format!("more than {} types", crate::MAX_MIME_TYPES),
        ));
    }
    for (i, m) in mimes.iter().enumerate() {
        if let Err(why) = crate::check_mime_type(m) {
            return Err(bad_field(
                "desktop.mime_types",
                &format!("{}: {why}", shown(m)),
            ));
        }
        if mimes[..i].contains(m) {
            return Err(bad_field(
                "desktop.mime_types",
                &format!("{m} listed twice"),
            ));
        }
    }
    icon_paths(d.icons.as_deref().unwrap_or_default(), &[".png"])?;
    if let Some(w) = &d.wm_class {
        if !crate::valid_wm_class(w) {
            return Err(bad_field(
                "desktop.wm_class",
                "1 to 100 characters of letters, digits, space and . _ + -, no space at either end",
            ));
        }
    }
    Ok(())
}

/// Validate every manifest field that is used as a path, a file name, text in a
/// .desktop file or text printed to the user.
/// The checks of a manifest that is about to be signed (`pack`, `convert`, `resign`): the checks of a Reader, and the fields that a Reader
/// ignores when they break their rules, which a Writer never writes so (`origin.update_info`, PANPAK-FORMAT.md section 3.1.15).
pub fn validate_manifest_to_sign(man: &Manifest) -> Result<()> {
    validate_manifest(man)?;
    if let Some(u) = man.origin.as_ref().and_then(|o| o.update_info.as_deref()) {
        if let Err(e) = crate::updinfo::parse(u) {
            return Err(bad_field("origin.update_info", &e.to_string()));
        }
    }
    Ok(())
}

/// The form of a value of a closed list of `inner_sandbox` and `inner_sandbox_else`.
fn profile_name(field: &str, v: &str) -> Result<()> {
    if v.is_empty()
        || v.len() > 32
        || !v
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(bad_field(
            field,
            "must be 1 to 32 characters of a-z, 0-9 and -",
        ));
    }
    Ok(())
}

pub fn validate_manifest(man: &Manifest) -> Result<()> {
    validate_app_id(&man.app.id)?;
    display_text("app.name", &man.app.name, MAX_NAME_LEN)?;
    version("app.version", &man.app.version)?;
    if man.app.entry.len() > MAX_PATH_LEN || safe_path(&man.app.entry).is_err() {
        return Err(bad_field(
            "app.entry",
            "must be a relative path without '.', '..' or empty segments",
        ));
    }
    if let Some(env) = &man.env {
        crate::pkgenv::check(env)?;
    }
    if let Some(p) = &man.provenance {
        for (field, v) in [
            ("provenance.source", &p.source),
            ("provenance.image", &p.image),
        ] {
            if let Some(v) = v {
                display_text(field, v, 512)?;
            }
        }
        if p.image_deps.as_ref().is_some_and(|d| d.len() > 32) {
            return Err(bad_field("provenance.image_deps", "at most 32 entries"));
        }
        if p.deps.as_ref().is_some_and(|d| d.len() > 32) {
            return Err(bad_field("provenance.deps", "at most 32 entries"));
        }
        for d in p.deps.iter().flatten() {
            display_text("provenance.deps", d, 512)?;
        }
        for d in p.image_deps.iter().flatten() {
            display_text("provenance.image_deps.name", &d.name, 128)?;
            display_text("provenance.image_deps.package", &d.package, 128)?;
            display_text("provenance.image_deps.version", &d.version, 128)?;
        }
    }
    if let Some(h) = &man.host {
        crate::host::validate(h)?;
    }
    if let Some(s) = &man.sbom {
        if s.hash.len() != 64
            || !s
                .hash
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(bad_field(
                "sbom.hash",
                "must be 64 lowercase hex characters",
            ));
        }
        // A coverage this panpak does not know is shown as it is: the table is not critical.
        if s.coverage.is_empty()
            || s.coverage.len() > 16
            || !s
                .coverage
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'-')
        {
            return Err(bad_field(
                "sbom.coverage",
                "must be lowercase letters and dashes, 16 characters at most",
            ));
        }
    }
    if let Some(a) = &man.abi {
        for (field, list) in [("abi.needs", &a.needs), ("abi.prefer_host", &a.prefer_host)] {
            for n in list.iter().flatten() {
                soname(field, n)?;
            }
        }
        if let Some(h) = &a.modules {
            if h.len() != 64 || !h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(bad_field(
                    "abi.modules",
                    "must be 64 lowercase hex characters",
                ));
            }
        }
    }
    if let Some(p) = &man.permissions {
        // PANPAK-FORMAT.md §3.1.13: a closed list of values (the profiles of `inner_sandbox`); a value of the right form that this panpak does not know
        // needs a newer one.
        if let Some(v) = &p.inner_sandbox {
            profile_name("permissions.inner_sandbox", v)?;
            if crate::inner_sandbox::profile(v).is_none() {
                return Err(coded(
                    ErrorCode::E0002,
                    format!("this package keeps its own sandbox of the kind {v:?}, which this panpak does not know: update panpak to the latest version"),
                ));
            }
        }
        if let Some(v) = &p.inner_sandbox_else {
            let field = "permissions.inner_sandbox_else";
            profile_name(field, v)?;
            if p.inner_sandbox.is_none() || man.origin.is_none() {
                return Err(bad_field(
                    field,
                    "is only for a package converted from an AppImage, with permissions.inner_sandbox",
                ));
            }
            if crate::inner_sandbox::Else::parse(v).is_none() {
                return Err(coded(
                    ErrorCode::E0002,
                    format!("this package follows the rule {v:?} where its own sandbox does not come on, which this panpak does not know: update panpak to the latest version"),
                ));
            }
        }
        for s in p.sockets_allow.iter().flatten() {
            // The path is put into the sentences that the person reads: nothing in it may look like a sentence, or change the order of the words around it.
            if s.is_empty()
                || s.len() > MAX_SOCKET_LEN
                || !s.bytes().all(|b| (0x21..=0x7e).contains(&b))
            {
                return Err(bad_field(
                    "permissions.sockets_allow",
                    "empty, longer than 256 bytes, or not printable ASCII without spaces",
                ));
            }
        }
        if let Some(d) = &p.devices {
            check_devices(d)?;
        }
        check_outside(p)?;
        check_x11(p)?;
        let display = man.host.as_ref().and_then(|h| h.display.as_ref());
        if p.x11_fallback() && display.is_some_and(|d| !d.iter().any(|x| x == "wayland")) {
            return Err(bad_field(
                "permissions.x11",
                "\"fallback\" is for an app that also opens with Wayland, and [host].display does not name \"wayland\": use x11 = true",
            ));
        }
        if let Err(e) = crate::dbus::check_dbus_own(
            p.dbus_own.as_deref().unwrap_or_default(),
            &man.app.id,
            &man.app.name,
            &man.app.entry,
        ) {
            return Err(bad_field("permissions.dbus_own", &format!("{e}")));
        }
        home_paths(p.home_paths.as_deref().unwrap_or_default())?;
        xdg_dirs(p.xdg_dirs.as_deref().unwrap_or_default())?;
    }
    if let Some(d) = &man.desktop {
        desktop(d)?;
    }
    if let Some(l) = &man.launch {
        launch(l)?;
    }
    if let Some(o) = &man.origin {
        display_text("origin.converted_from", &o.converted_from, MAX_NAME_LEN)?;
        if o.converted_from.contains('/') {
            return Err(bad_field(
                "origin.converted_from",
                "must be a file name, not a path",
            ));
        }
        display_text("origin.version", &o.version, MAX_VERSION_LEN)?;
        if o.sha256.len() != 64
            || !o
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(bad_field(
                "origin.sha256",
                "must be 64 lowercase hex digits",
            ));
        }
        // origin.update_info is not checked here: a Reader ignores a text out of the rules of section 3.1.15 (`updinfo::shown`) and does
        // not reject the package for it, so that a later version may widen the rules of a known type.
    }
    if let Some(u) = man.update.as_ref().and_then(|u| u.url.as_deref()) {
        if u.len() > MAX_URL_LEN || u.bytes().any(|b| b <= b' ' || b == 0x7f) {
            return Err(bad_field(
                "update.url",
                "too long, or with spaces or control characters",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn x11_fallback_is_for_an_app_that_opens_with_wayland_too() {
        let check = |x11: &str, display: &str| {
            let m: Manifest = toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n[permissions]\nx11 = {x11}\n[host]\n{display}\n")).unwrap();
            validate_manifest(&m).map_err(|e| (crate::code_of(&e, ErrorCode::E5001), e.to_string()))
        };
        for display in [
            "",
            "display = [\"wayland\"]",
            "display = [\"x11\", \"wayland\"]",
        ] {
            assert!(check("\"fallback\"", display).is_ok(), "{display}");
        }
        let (_, text) = check("\"fallback\"", "display = [\"x11\"]").unwrap_err();
        assert!(text.contains("use x11 = true"), "{text}");
        assert!(check("true", "display = [\"x11\"]").is_ok() && check("false", "").is_ok());
        let (code, text) = check("\"nested\"", "").unwrap_err();
        assert!(
            code == ErrorCode::E0002 && text.contains("update panpak"),
            "{text}"
        );
    }
    #[test]
    fn devices_is_a_list_of_known_categories() {
        let man = |v: &str| -> Manifest {
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n[permissions]\ndevices = {v}\n")).unwrap()
        };
        for ok in ["[\"gamepad\"]", "[\"camera\", \"gamepad\"]"] {
            assert!(validate_manifest(&man(ok)).is_ok(), "{ok}");
        }
        for bad in [
            "[]",
            "[\"gamepad\", \"gamepad\"]",
            "[\"gamepad\", \"camera\", \"gamepad\", \"camera\", \"gamepad\"]",
        ] {
            let e = validate_manifest(&man(bad)).unwrap_err().to_string();
            assert!(e.contains("permissions.devices"), "{bad}: {e}");
        }
        for newer in ["[\"usb\"]", "[\"input\"]", "[\"joystick\"]"] {
            let e = validate_manifest(&man(newer)).unwrap_err().to_string();
            assert!(e.contains("update panpak"), "{newer}: {e}");
        }
        // The boolean of the test versions does not parse at all.
        assert!(toml::from_str::<Manifest>("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n[permissions]\ndevices = true\n").is_err());
        // And `pack` says why before it gets there.
        let e = crate::check_panpak_toml_schema("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n[permissions]\ndevices = true\n").unwrap_err().to_string();
        assert!(e.contains("list of categories"), "{e}");
    }

    #[test]
    fn outside_fields_take_their_values_and_an_unknown_host_needs_update_panpak() {
        let man = |body: &str| -> Manifest {
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n[permissions]\n{body}\n")).unwrap()
        };
        for ok in [
            "host = \"never\"",
            "host = \"always\"",
            "home = \"ro\"",
            "home = \"rw\"",
            "host_files = \"ro\"",
            "processes = true",
            "ssh_agent = true",
            "host = \"always\"\nhome = \"rw\"\nprocesses = true\nhost_files = \"ro\"\nssh_agent = true\ninner_sandbox = \"chromium\"",
        ] {
            assert!(validate_manifest(&man(ok)).is_ok(), "{ok}");
        }
        // PANPAK-FORMAT.md §3.1.14: a value of the right form that this panpak does not know ("ask" is expected later) needs a newer panpak,
        // and so does the reserved write access to the files of the system.
        for v in [
            "host = \"ask\"",
            "host = \"sometimes-2\"",
            "host_files = \"rw\"",
        ] {
            let e = validate_manifest(&man(v)).unwrap_err();
            assert_eq!(code_of(&e, ErrorCode::E0001), ErrorCode::E0002, "{v}");
            assert!(e.to_string().contains("update panpak"), "{v}: {e}");
        }
        let e = validate_manifest(&man("host = \"ask\"")).unwrap_err();
        assert_eq!(e.to_string(), "this package asks to run outside the isolation in a way (\"ask\") that this panpak does not know: update panpak to the latest version");
        // A value of the wrong form is malformed.
        for v in [
            "host = \"\"",
            "host = \"Always\"",
            "host = \"a b\"",
            &format!("host = \"{}\"", "a".repeat(33)),
            "home = \"all\"",
            "home = \"\"",
            "host_files = \"yes\"",
        ] {
            let e = validate_manifest(&man(v)).unwrap_err();
            assert_eq!(code_of(&e, ErrorCode::E0001), ErrorCode::E0007, "{v}");
        }
    }

    #[test]
    fn inner_sandbox_takes_the_known_profiles_and_a_newer_one_needs_update_panpak() {
        let man = |v: &str| -> Manifest {
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n[permissions]\ninner_sandbox = {v}\n")).unwrap()
        };
        for p in crate::inner_sandbox::PROFILES {
            assert!(
                validate_manifest(&man(&format!("{:?}", p.name))).is_ok(),
                "{}",
                p.name
            );
        }
        // A value of the right form that this panpak does not know: a newer one may.
        for v in ["\"firefox\"", "\"webkit-2\""] {
            let e = validate_manifest(&man(v)).unwrap_err();
            assert_eq!(code_of(&e, ErrorCode::E0001), ErrorCode::E0002, "{v}");
            assert!(e.to_string().contains("update panpak"), "{v}: {e}");
        }
        // A value of the wrong form is malformed.
        for v in [
            "\"\"",
            "\"Chromium\"",
            "\"a b\"",
            &format!("\"{}\"", "a".repeat(33)),
        ] {
            let e = validate_manifest(&man(v)).unwrap_err();
            assert_eq!(code_of(&e, ErrorCode::E0001), ErrorCode::E0007, "{v}");
        }
    }

    #[test]
    fn inner_sandbox_else_is_only_for_a_converted_app_with_its_own_sandbox() {
        let man = |perms: &str, converted: bool| -> Manifest {
            let origin = if converted {
                format!("[origin]\nconverted_from = \"t.AppImage\"\nversion = \"1\"\nsha256 = \"{}\"\nsigned_by_upstream = false\n", "0".repeat(64))
            } else {
                String::new()
            };
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n{origin}[permissions]\n{perms}")).unwrap()
        };
        let own = "inner_sandbox = \"chromium\"\n";
        for (v, goes_on) in [("ask", false), ("as-it-is", true), ("no-sandbox", true)] {
            let key = format!("inner_sandbox_else = \"{v}\"\n");
            let m = man(&format!("{own}{key}"), true);
            assert!(
                validate_manifest(&m).is_ok(),
                "{v}: {:?}",
                validate_manifest(&m)
            );
            assert_eq!(crate::inner_sandbox::goes_on(&m), goes_on, "{v}");
            assert_eq!(crate::outside::may_start_without_view(&m), goes_on, "{v}");
            for bad in [man(&key, true), man(&format!("{own}{key}"), false)] {
                let e = validate_manifest(&bad).unwrap_err();
                assert_eq!(code_of(&e, ErrorCode::E0001), ErrorCode::E0007, "{v}");
                assert!(!crate::inner_sandbox::goes_on(&bad), "{v}");
            }
        }
        for (v, code) in [("open", ErrorCode::E0002), ("Ask", ErrorCode::E0007)] {
            let other = man(&format!("{own}inner_sandbox_else = \"{v}\"\n"), true);
            let e = validate_manifest(&other).unwrap_err();
            assert_eq!(code_of(&e, ErrorCode::E0001), code, "{v}");
        }
        assert!(!crate::outside::may_start_without_view(&man(own, true)));
    }

    use super::*;
    use crate::code_of;

    fn code(r: Result<()>) -> ErrorCode {
        code_of(&r.unwrap_err(), ErrorCode::E0000)
    }

    fn man(extra_app: &str) -> Manifest {
        toml::from_str(&format!(
            "[app]\nid=\"org.example.app\"\nname=\"App\"\nversion=\"1.0\"\nentry=\"bin/app\"\n{extra_app}[update]\nkey=\"ed25519:{}\"\n",
            "0".repeat(64)
        ))
        .unwrap()
    }

    #[test]
    fn app_id_accepts_dbus_style_names() {
        for id in [
            "org.example.app",
            "a.b",
            "io.github.AppImageLauncher",
            "com.x-y.app9",
            "org.example.my_app",
            "_a._b",
            "a.b1",
            "org.example.app-name",
            "org.example.a-",
            "org.ex-ample.app",
            &format!("a.{}", "b".repeat(63)),
        ] {
            assert!(validate_app_id(id).is_ok(), "{id}");
        }
    }

    #[test]
    fn app_id_rejects_everything_else() {
        let long_label = format!("a.{}", "b".repeat(64));
        let too_long = format!("a.{}", "b.".repeat(MAX_APP_ID_LEN));
        for id in [
            "",
            "app",
            ".org.example",
            "org.example.",
            "org..example",
            "../x.y",
            "a/b.c",
            "org.example/../x",
            "org.exa mple.app",
            "org.example.app\n",
            "org.example.app\nExec=/bin/sh",
            "org.exa\0mple.app",
            "org.example.\u{1b}app",
            "org.exämple.app",
            "org.example.app\u{7f}",
            "/etc.x",
            "org.example.1app",
            "1org.example.app",
            "org.7.app",
            "-app.example",
            "org.-app.example",
            "org.example.-app",
            "a.-",
            "org.example.a+b",
            "org.example.a:b",
            &long_label,
            &too_long,
        ] {
            let e = validate_app_id(id).expect_err(id);
            assert_eq!(code_of(&e, ErrorCode::E0000), ErrorCode::E0006, "{id:?}");
        }
    }

    #[test]
    fn app_id_message_does_not_echo_control_characters() {
        let e = validate_app_id("a.b\n\u{1b}[31mred").unwrap_err();
        let m = format!("{e}");
        assert!(!m.chars().any(|c| c.is_control()), "{m:?}");
    }

    #[test]
    fn accepted_id_is_one_path_component() {
        for id in ["org.example.app", "a.b"] {
            validate_app_id(id).unwrap();
            let p = std::path::Path::new("/base").join(id);
            assert_eq!(p.parent(), Some(std::path::Path::new("/base")));
        }
    }

    #[test]
    fn manifest_accepts_the_normal_case() {
        assert!(validate_manifest(&man("")).is_ok());
    }

    #[test]
    fn manifest_rejects_bad_fields_with_e0007() {
        let mut m = man("");
        m.app.name = "Evil\nExec=/bin/sh".into();
        assert_eq!(code(validate_manifest(&m)), ErrorCode::E0007);
        for name in [
            "",
            "a\rb",
            "a\u{0}b",
            "a\u{9b}b",
            "a\u{2028}b",
            "a\u{202e}b",
        ] {
            let mut m = man("");
            m.app.name = name.into();
            assert_eq!(code(validate_manifest(&m)), ErrorCode::E0007, "{name:?}");
        }
        for v in ["", "../1", "1/2", "1 0", "1\n", ".1", "-1", &"1".repeat(65)] {
            let mut m = man("");
            m.app.version = v.into();
            assert_eq!(code(validate_manifest(&m)), ErrorCode::E0007, "{v:?}");
        }
        for e in ["", "/bin/sh", "../x", "a/../b", "a//b", "a/./b", "a\nb"] {
            let mut m = man("");
            m.app.entry = e.into();
            assert_eq!(code(validate_manifest(&m)), ErrorCode::E0007, "{e:?}");
        }
        let mut m = man("");
        m.app.id = "../evil".into();
        assert_eq!(code(validate_manifest(&m)), ErrorCode::E0006);
    }

    #[test]
    fn manifest_rejects_bad_library_names_and_urls() {
        let abi = |n: &str| -> Manifest {
            let mut m = man("");
            m.abi = Some(crate::Abi {
                needs: Some(vec![n.into()]),
                prefer_host: None,
                modules: None,
            });
            m
        };
        assert!(validate_manifest(&abi("libc.so.6")).is_ok());
        assert!(validate_manifest(&abi("libQt*.so.*")).is_ok());
        for n in [
            "",
            "../libx.so",
            "/etc/passwd",
            "a/b",
            "..",
            ".",
            "a b",
            "a\nb",
            "lib\u{0}",
        ] {
            assert_eq!(code(validate_manifest(&abi(n))), ErrorCode::E0007, "{n:?}");
        }
        let mut m = man("");
        m.update.as_mut().unwrap().url = Some("https://example.org/a b".into());
        assert_eq!(code(validate_manifest(&m)), ErrorCode::E0007);
        m.update.as_mut().unwrap().url = Some("https://example.org/a.panpak".into());
        assert!(validate_manifest(&m).is_ok());
    }

    #[test]
    fn manifest_checks_origin() {
        let origin = |from: &str, sha: &str| -> Manifest {
            let mut m = man("");
            m.origin = Some(crate::Origin {
                converted_from: from.into(),
                version: "1.0".into(),
                sha256: sha.into(),
                signed_by_upstream: false,
                update_info: None,
            });
            m
        };
        let sha = "a".repeat(64);
        assert!(validate_manifest(&origin("Foo-1.0-x86_64.AppImage", &sha)).is_ok());
        for (f, s) in [
            ("a/b", sha.as_str()),
            ("a\nb", sha.as_str()),
            ("Foo", "XYZ"),
            ("Foo", &"A".repeat(64)),
        ] {
            assert_eq!(
                code(validate_manifest(&origin(f, s))),
                ErrorCode::E0007,
                "{f:?} {s:?}"
            );
        }
        // The update information of the AppImage (section 3.1.15): a Reader keeps the package whatever the text says; the text is ignored
        // when it breaks the rules (updinfo::shown says so).
        let with_info = |u: &str| {
            let mut m = origin("Foo-1.0-x86_64.AppImage", &sha);
            m.origin.as_mut().unwrap().update_info = Some(u.into());
            validate_manifest(&m)
        };
        assert!(with_info("zsync|https://example.org/Foo-x86_64.AppImage.zsync").is_ok());
        assert!(with_info("gh-releases-zsync|o|r|latest|Foo-*-x86_64.AppImage.zsync").is_ok());
        assert!(with_info("pling-v1-zsync|1234|Foo*.AppImage").is_ok());
        for bad in [
            "guess",
            "zsync|Foo.AppImage.zsync",
            "zsync|https://example.org/a\nb",
        ] {
            assert!(with_info(bad).is_ok(), "{bad:?}");
            let mut m = origin("Foo-1.0-x86_64.AppImage", &sha);
            m.origin.as_mut().unwrap().update_info = Some(bad.into());
            assert_eq!(
                code(validate_manifest_to_sign(&m)),
                ErrorCode::E0007,
                "{bad:?}"
            );
        }
        let toml_text = format!(
            "[app]\nid=\"org.example.app\"\nname=\"App\"\nversion=\"1.0\"\nentry=\"bin/app\"\n[origin]\nconverted_from=\"A.AppImage\"\nversion=\"1\"\nsha256=\"{sha}\"\nsigned_by_upstream=false\nupdate_info=\"zsync|https://example.org/A.zsync\"\n"
        );
        assert!(crate::unknown_manifest_keys_in(toml_text.as_bytes()).is_empty());
    }

    fn with(extra: &str) -> Manifest {
        toml::from_str(&format!(
            "[app]\nid=\"org.example.app\"\nname=\"App\"\nversion=\"1.0\"\nentry=\"bin/app\"\n{extra}[update]\nkey=\"ed25519:{}\"\n",
            "0".repeat(64)
        ))
        .unwrap()
    }

    fn home(path: &str, access: &str) -> Manifest {
        with(&format!(
            "[permissions]\n[[permissions.home_paths]]\npath={path:?}\naccess={access:?}\n"
        ))
    }

    /// The path of a socket is shown in the middle of a sentence of Panpak: it cannot hold another sentence, nor turn the words around.
    #[test]
    fn a_socket_path_cannot_look_like_a_sentence() {
        let with = |s: &str| {
            let mut m: Manifest = toml::from_str("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"a\"\n[permissions]\n").unwrap();
            m.permissions.as_mut().unwrap().sockets_allow = Some(vec![s.to_string()]);
            validate_manifest(&m)
        };
        for good in ["$XDG_RUNTIME_DIR/bus", "/run/docker.sock"] {
            assert!(with(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "/run/x allows. It is harmless",
            "/run/x\u{202e}y",
            "/run/x\u{2066}y",
            "/run/x\ty",
            "/run/x\u{a0}y",
            // It looks like a space, and is a letter for Unicode.
            "/run/x\u{2800}allows.",
            "/run/x\u{61c}y",
            "/run/caf\u{e9}/s",
            &format!("/run/{}", "x".repeat(252)),
        ] {
            let e = with(bad).unwrap_err().to_string();
            assert!(e.contains("sockets_allow"), "{bad:?}: {e}");
        }
    }

    #[test]
    fn home_paths_accept_app_folders() {
        for p in [
            ".config/joplin-desktop",
            "mu_code",
            ".local/share/org.example",
            "Documents/My Notes",
            ".cache/app",
            ".config/gh-not",
        ] {
            assert!(validate_manifest(&home(p, "rw")).is_ok(), "{p}");
            assert!(validate_manifest(&home(p, "ro")).is_ok(), "{p}");
        }
    }

    #[test]
    fn home_paths_reject_bad_and_protected_paths() {
        for p in [
            "",
            ".",
            "..",
            "../x",
            "a/../b",
            "/etc",
            "a/",
            "a//b",
            "a/./b",
            ".config",
            ".local",
            ".local/share",
            ".cache",
            ".config/autostart",
            ".config/autostart/x.desktop",
            ".local/bin",
            ".local/bin/tool",
            ".ssh",
            ".ssh/id_rsa",
            ".config/gh",
            ".config/gh/hosts.yml",
            ".bashrc",
            ".local/share/panpak",
            ".local/share/panpak/userdata",
            ".cache/panpak",
            ".config/panpak",
            ".config/mimeapps.list",
            ".local/share/applications",
            ".local/share/keyrings",
            ".mozilla/firefox",
            ".cargo/bin",
            "caf\u{e9}",
            "a\nb",
            "a\tb",
            ".gnupg",
        ] {
            let e = validate_manifest(&home(p, "rw")).expect_err(p);
            assert_eq!(code_of(&e, ErrorCode::E0000), ErrorCode::E0007, "{p:?}");
        }
        for a in ["", "RW", "w", "read"] {
            assert!(validate_manifest(&home("x", a)).is_err(), "{a}");
        }
        let twice = with("[permissions]\n[[permissions.home_paths]]\npath=\"x\"\naccess=\"ro\"\n[[permissions.home_paths]]\npath=\"x\"\naccess=\"rw\"\n");
        assert!(validate_manifest(&twice).is_err());
    }

    #[test]
    fn protected_home_paths_are_all_refused_with_what_is_under_them() {
        for f in FORBIDDEN_HOME_PATHS {
            assert!(validate_manifest(&home(f, "ro")).is_err(), "{f}");
            assert!(
                validate_manifest(&home(&format!("{f}/sub"), "ro")).is_err(),
                "{f}/sub"
            );
        }
        for b in BROAD_HOME_PATHS {
            assert!(validate_manifest(&home(b, "ro")).is_err(), "{b}");
        }
    }

    fn launch_manifest(args: &str, env: &str) -> Manifest {
        with(&format!("[launch]\nargs={args}\n[launch.env]\n{env}\n"))
    }

    #[test]
    fn bus_fields_are_validated() {
        let ok = |extra: &str| validate_manifest(&with(extra));
        ok("[permissions]\nnotifications=true\ntray=true\ndbus_own=[\"org.example.app.Second\"]\n")
            .unwrap();
        ok("[desktop]\nwm_class=\"Audacity\"\n").unwrap();
        assert_eq!(
            code(ok(
                "[permissions]\ndbus_own=[\"org.freedesktop.Notifications\"]\n"
            )),
            ErrorCode::E0007
        );
        assert_eq!(
            code(ok("[permissions]\ndbus_own=[\"org.example.*\"]\n")),
            ErrorCode::E0007
        );
        assert_eq!(code(ok("[permissions]\ndbus_own=[\"a.b.c1\",\"a.b.c2\",\"a.b.c3\",\"a.b.c4\",\"a.b.c5\",\"a.b.c6\",\"a.b.c7\",\"a.b.c8\",\"a.b.c9\"]\n")), ErrorCode::E0007);
        ok("[desktop]\nwm_class=\"Audacity 4\"\n").unwrap();
        for w in ["", " a", "a ", "a;b", "a\\nb", "é", "a\\tb"] {
            assert_eq!(
                code(ok(&format!("[desktop]\nwm_class={w:?}\n"))),
                ErrorCode::E0007,
                "{w:?}"
            );
        }
        assert_eq!(
            code(ok(&format!(
                "[desktop]\nwm_class=\"{}\"\n",
                "a".repeat(101)
            ))),
            ErrorCode::E0007
        );
    }

    #[test]
    fn launch_accepts_placeholders() {
        let m = launch_manifest(
            "[\"--profile\", \"${XDG_CONFIG_HOME}/joplin-desktop\", \"$HOME\"]",
            "IPYTHONDIR=\"${XDG_CONFIG_HOME}/ipython\"\n_X1=\"${TMPDIR}:${XDG_STATE_HOME}\"",
        );
        assert!(validate_manifest(&m).is_ok());
        for n in PLACEHOLDERS {
            assert!(
                validate_manifest(&launch_manifest(&format!("[\"${{{n}}}\"]"), "")).is_ok(),
                "{n}"
            );
        }
    }

    #[test]
    fn launch_rejects_unsafe_values() {
        for args in [
            "[\"${HOME}\"]",
            "[\"${XDG_RUNTIME_DIR}/x\"]",
            "[\"${XDG_CONFIG_HOME\"]",
            "[\"a\\nb\"]",
            "[\"a\\u0000b\"]",
            "[\"${}\"]",
        ] {
            let e = validate_manifest(&launch_manifest(args, "")).expect_err(args);
            assert_eq!(code_of(&e, ErrorCode::E0000), ErrorCode::E0007, "{args}");
        }
        let too_many = format!("[{}]", vec!["\"a\""; 65].join(","));
        assert!(validate_manifest(&launch_manifest(&too_many, "")).is_err());
        for env in [
            "LD_PRELOAD=\"x\"",
            "LD_LIBRARY_PATH=\"x\"",
            "PATH=\"x\"",
            "HOME=\"x\"",
            "XDG_RUNTIME_DIR=\"x\"",
            "PYTHONPATH=\"x\"",
            "PYTHONHOME=\"x\"",
            "PERL5LIB=\"x\"",
            "NODE_OPTIONS=\"x\"",
            "ELECTRON_RUN_AS_NODE=\"1\"",
            "GIO_MODULE_DIR=\"x\"",
            "GTK_MODULES=\"x\"",
            "GTK_PATH=\"x\"",
            "QT_PLUGIN_PATH=\"x\"",
            "PANPAK_X=\"x\"",
            "XDG_CONFIG_HOME=\"x\"",
            "TMPDIR=\"x\"",
            "lower=\"x\"",
            "\"1A\"=\"x\"",
            "\"A-B\"=\"x\"",
            "\"A B\"=\"x\"",
            "A=\"${NOPE}\"",
            "A=\"a\\u0001b\"",
        ] {
            assert!(
                validate_manifest(&launch_manifest("[]", env)).is_err(),
                "{env}"
            );
        }
    }

    #[test]
    fn every_forbidden_env_name_is_valid_syntax() {
        // The deny list is checked after the syntax: a name that fails the syntax would hide a typo.
        for n in FORBIDDEN_ENV {
            assert!(env_name_ok(n), "{n}");
        }
    }
}
