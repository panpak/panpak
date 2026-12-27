// SPDX-License-Identifier: MIT OR Apache-2.0
//! The file dialog of the desktop for a sandboxed app (docs/FILE-CHOOSER.md). This module has the parts that need no process and no socket: reading the
//! call of the app, building what is asked of the portal, the answer that goes back to the app, and the words of the frames between the router and the
//! actor. The router is confined and reads untrusted bytes; the actor (the outer stub) parses the call again with `parse_call` and trusts nothing that
//! the router said.

use crate::dbus::{parse_message, Limits, Message, Reader, Value, Writer, CALL};
use anyhow::{bail, ensure, Context, Result};
use std::path::PathBuf;

pub const IFACE: &str = "org.freedesktop.portal.FileChooser";
/// Files in one frame of an answer: a longer answer comes in parts (`PART`).
pub const MAX_FILES: usize = 64;
/// The largest call of the app that is passed to the actor (a frame carries it). LibreOffice with a filter for every format makes one of 18 KB; a long
/// folder and a long current filter fit beside it.
pub const MAX_CALL: usize = 32 * 1024;
/// What the router hands to the actor in the place of a larger call: the log is the actor's, and so are the limit on the dialogs of a minute and the word to the person.
pub const TOO_LARGE: &[u8] = b"the call of the app is too large";
const MAX_TEXT: usize = 512;
/// A path, with the NUL that ends it.
const MAX_PATH: usize = 4096;
/// The name of a file, without the NUL.
const MAX_NAME: usize = 255;
/// The entries of one list: the filters, the types of one filter, the answers of one choice. Krita has 95 types in one filter, LibreOffice 218 filters.
const MAX_LIST: usize = 1024;
/// The choices: each is a control in the dialog of the desktop.
const MAX_CHOICES: usize = 64;

/// How the call is read, by the router and by the actor: a path over its limit is left out of the call, it does not make the call unreadable.
pub fn limits() -> Limits {
    Limits {
        max_array_elems: MAX_CALL,
        ..Limits::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    OpenFile,
    SaveFile,
    SaveFiles,
}

impl Method {
    pub fn from_name(n: &str) -> Option<Method> {
        match n {
            "OpenFile" => Some(Method::OpenFile),
            "SaveFile" => Some(Method::SaveFile),
            "SaveFiles" => Some(Method::SaveFiles),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Method::OpenFile => "OpenFile",
            Method::SaveFile => "SaveFile",
            Method::SaveFiles => "SaveFiles",
        }
    }
}

/// The call of the app, reduced to what the actor passes on.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub method: Method,
    pub parent: String,
    pub title: String,
    /// The options that were kept, under their keys.
    pub opts: Vec<(String, Value)>,
    /// A folder is wanted (`OpenFile` with `directory`).
    pub directory: bool,
    /// The app did not ask to lower the access: the user's files are shared writable when the user can write them.
    pub writable: bool,
    /// For `SaveFiles`: the names to append to the folder (kept for the check; the portal gets them as given).
    pub names: Vec<Vec<u8>>,
    /// The options that were left out for their size or their type, each with why: a line in the log for each.
    pub left_out: Vec<String>,
}

/// The key, the signature of its value, and the methods it is kept for.
const OPTIONS: &[(&str, &str, &[Method])] = &[
    (
        "accept_label",
        "s",
        &[Method::OpenFile, Method::SaveFile, Method::SaveFiles],
    ),
    (
        "modal",
        "b",
        &[Method::OpenFile, Method::SaveFile, Method::SaveFiles],
    ),
    ("multiple", "b", &[Method::OpenFile]),
    ("directory", "b", &[Method::OpenFile]),
    ("writable", "b", &[Method::OpenFile]),
    (
        "filters",
        "a(sa(us))",
        &[Method::OpenFile, Method::SaveFile],
    ),
    (
        "current_filter",
        "(sa(us))",
        &[Method::OpenFile, Method::SaveFile],
    ),
    (
        "choices",
        "a(ssa(ss)s)",
        &[Method::OpenFile, Method::SaveFile, Method::SaveFiles],
    ),
    ("current_name", "s", &[Method::SaveFile]),
    (
        "current_folder",
        "ay",
        &[Method::OpenFile, Method::SaveFile, Method::SaveFiles],
    ),
    ("current_file", "ay", &[Method::SaveFile]),
    ("files", "aay", &[Method::SaveFiles]),
];

/// A parent window as the portal documents it: `x11:<id>` or `wayland:<handle>`, or empty. The handle is whatever the compositor made up: GNOME gives 32
/// printable characters with punctuation and spaces (`wayland:WR59{Q`_1R>B nNso%~-Y8FWc1!a)gD~`, seen on the VM), so any printable ASCII is accepted. The value is
/// only a D-Bus string handed to the portal, never a path, a name or a command.
pub fn parent_ok(p: &str) -> bool {
    if p.is_empty() {
        return true;
    }
    let rest = p
        .strip_prefix("x11:")
        .or_else(|| p.strip_prefix("wayland:"));
    rest.is_some_and(|r| {
        !r.is_empty() && r.len() <= 128 && r.bytes().all(|b| (0x20..=0x7e).contains(&b))
    })
}

fn bytes_of(v: &Value) -> Option<Vec<u8>> {
    let Value::Array(_, items) = v else {
        return None;
    };
    items
        .iter()
        .map(|b| {
            if let Value::Byte(b) = b {
                Some(*b)
            } else {
                None
            }
        })
        .collect()
}

fn path_text(v: &Value) -> Option<String> {
    let mut b = bytes_of(v)?;
    if b.last() == Some(&0) {
        b.pop();
    }
    String::from_utf8(b).ok().filter(|s| !s.contains('\0'))
}

/// Why a value of an option is too large, if it is: the app cannot make the actor build a huge call. A row of bytes is a text and has the limit of a path
/// (a name has its own, in `files`); a list has the limit of a list. The nesting is that of the signatures in `OPTIONS`.
fn too_large(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) if s.len() > MAX_TEXT => {
            Some(format!("a text of more than {MAX_TEXT} bytes"))
        }
        Value::Array(sig, b) if sig == "y" => {
            (b.len() > MAX_PATH).then(|| format!("a path of more than {} bytes", MAX_PATH - 1))
        }
        Value::Array(_, items) if items.len() > MAX_LIST => {
            Some(format!("a list of more than {MAX_LIST}"))
        }
        Value::Array(_, items) | Value::Struct(items) => items.iter().find_map(too_large),
        _ => None,
    }
}

/// Read the call of the app. `doc_prefix` is `<runtime dir>/doc/`: the only place a folder or file the app names may be (the places the app already sees).
pub fn parse_call(raw: &[u8], doc_prefix: &str) -> Result<Call> {
    parse_call_with(raw, doc_prefix, &|_| None)
}

/// As `parse_call`, and a `current_folder` that is not a document path is given to `start`: the folder of the host where the dialog starts, or `None`
/// to drop it (the dialog then starts where it likes). `start` decides which folders of the host the app may name (`HostCtx::start_folder`).
pub fn parse_call_with(
    raw: &[u8],
    doc_prefix: &str,
    start: &dyn Fn(&str) -> Option<String>,
) -> Result<Call> {
    ensure!(
        raw.len() <= MAX_CALL && raw != TOO_LARGE,
        "the app sent more than {} KiB for one dialog",
        MAX_CALL / 1024
    );
    let m: Message = parse_message(raw, 0, &limits()).context("the call is not a D-Bus message")?;
    ensure!(
        m.kind == CALL && m.interface.as_deref() == Some(IFACE),
        "not a FileChooser call"
    );
    let method = m
        .member
        .as_deref()
        .and_then(Method::from_name)
        .context("unknown FileChooser method")?;
    ensure!(
        m.signature == "ssa{sv}",
        "the arguments of {} are (parent_window, title, options)",
        method.name()
    );
    let (Some(Value::Str(parent)), Some(Value::Str(title)), Some(Value::Array(_, entries))) =
        (m.body.first(), m.body.get(1), m.body.get(2))
    else {
        bail!(
            "the arguments of {} are (parent_window, title, options)",
            method.name()
        );
    };
    ensure!(
        parent_ok(parent),
        "the parent window is not x11:<id> or wayland:<handle>"
    );
    ensure!(title.len() <= MAX_TEXT, "the title is too long");
    ensure!(entries.len() <= 64, "too many options");
    let mut call = Call {
        method,
        parent: parent.clone(),
        title: title.clone(),
        opts: Vec::new(),
        directory: false,
        writable: true,
        names: Vec::new(),
        left_out: Vec::new(),
    };
    for e in entries {
        let Value::Entry(k, v) = e else { continue };
        let (Value::Str(key), Value::Variant(inner)) = (&**k, &**v) else {
            continue;
        };
        let Some((_, sig, methods)) = OPTIONS.iter().find(|(name, _, _)| name == key) else {
            continue;
        };
        if !methods.contains(&method) {
            continue;
        }
        let why = match &**inner {
            v if v.signature() != *sig => Some(format!("not of the type {sig}")),
            // The names to save have their check below: a call with a bad one is refused.
            _ if key == "files" => None,
            Value::Array(_, c) if key == "choices" && c.len() > MAX_CHOICES => {
                Some(format!("a list of more than {MAX_CHOICES}"))
            }
            v => too_large(v),
        };
        if let Some(why) = why {
            call.left_out.push(format!("{key} left out: {why}"));
            continue;
        }
        match key.as_str() {
            "directory" => call.directory = matches!(**inner, Value::Bool(true)),
            "writable" => call.writable = !matches!(**inner, Value::Bool(false)),
            "current_folder" | "current_file" => {
                // A place the app sees already: a document path. A folder to start in may also be one that the user gave the app, as `start` says;
                // any other path is dropped (the dialog starts where it likes).
                match path_text(inner) {
                    Some(p) if p.starts_with(doc_prefix) && !p.split('/').any(|s| s == "..") => {}
                    Some(p) if key == "current_folder" => {
                        if let Some(host) = start(&p) {
                            let mut b = host.into_bytes();
                            b.push(0);
                            let v =
                                Value::Array("y".into(), b.into_iter().map(Value::Byte).collect());
                            call.opts.push((key.clone(), v));
                        }
                        continue;
                    }
                    _ => continue,
                }
            }
            "files" => {
                let Value::Array(_, names) = &**inner else {
                    continue;
                };
                ensure!(
                    names.len() <= MAX_LIST,
                    "more than {MAX_LIST} files at once"
                );
                let list: Option<Vec<Vec<u8>>> = names
                    .iter()
                    .map(|n| {
                        let mut b = bytes_of(n)?;
                        if b.last() == Some(&0) {
                            b.pop();
                        }
                        (!b.is_empty()
                            && b.len() <= MAX_NAME
                            && !b.contains(&b'/')
                            && !b.contains(&0)
                            && b != b"."
                            && b != b"..")
                            .then_some(b)
                    })
                    .collect();
                match list {
                    Some(l) => call.names = l,
                    None => {
                        bail!("a name in `files` is not a file name of at most {MAX_NAME} bytes")
                    }
                }
            }
            _ => {}
        }
        call.opts.push((key.clone(), (**inner).clone()));
    }
    // The current filter alone would show one kind of file, with no way to another.
    if call.left_out.iter().any(|l| l.starts_with("filters ")) {
        call.opts.retain(|(k, _)| k != "current_filter");
    }
    Ok(call)
}

/// The arguments of the call to the portal: the parent, the title and the options that were kept, with the token of the actor.
pub fn portal_args(call: &Call, token: &str) -> Vec<Value> {
    let mut entries = vec![Value::Entry(
        Box::new(Value::str("handle_token")),
        Box::new(Value::variant(Value::str(token))),
    )];
    for (k, v) in &call.opts {
        entries.push(Value::Entry(
            Box::new(Value::str(k)),
            Box::new(Value::variant(v.clone())),
        ));
    }
    vec![
        Value::str(&call.parent),
        Value::str(&call.title),
        Value::Array("{sv}".into(), entries),
    ]
}

// ---- URIs ------------------------------------------------------------------------------------------------------------

fn hexval(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// `file:///a/b%20c` as a host path. Only `file:` with an empty host or `localhost`; no NUL; absolute.
pub fn file_uri_to_path(uri: &str) -> Result<PathBuf> {
    let rest = uri.strip_prefix("file://").context("not a file: address")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => bail!("the address has no path"),
    };
    ensure!(
        host.is_empty() || host == "localhost",
        "the address names another host"
    );
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let (Some(h), Some(l)) = (
                b.get(i + 1).copied().and_then(hexval),
                b.get(i + 2).copied().and_then(hexval),
            ) else {
                bail!("bad percent escape in the address")
            };
            out.push(h * 16 + l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    ensure!(!out.contains(&0), "the path has a NUL byte");
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

/// Percent-encode bytes for a `file:` address: letters, digits and `-._~/` stay.
pub fn percent_encode(b: &[u8]) -> String {
    let mut s = String::new();
    for &c in b {
        if c.is_ascii_alphanumeric() || b"-._~/".contains(&c) {
            s.push(c as char);
        } else {
            s.push_str(&format!("%{c:02X}"));
        }
    }
    s
}

/// The address the app gets for a shared document: `file://<runtime dir>/doc/<id>/<name>`.
pub fn document_uri(runtime_dir: &str, id: &str, name: &[u8]) -> String {
    format!(
        "file://{}/doc/{id}/{}",
        percent_encode(runtime_dir.as_bytes()),
        percent_encode(name)
    )
}

// ---- The answer ------------------------------------------------------------------------------------------------------

/// The `a{sv}` of the Response signal: the addresses, and the `choices` and `current_filter` of the portal's answer when they have the right type.
pub fn result_dict(uris: &[String], portal: &[(String, Value)]) -> Value {
    let mut entries = vec![Value::Entry(
        Box::new(Value::str("uris")),
        Box::new(Value::variant(Value::Array(
            "s".into(),
            uris.iter().map(|u| Value::str(u)).collect(),
        ))),
    )];
    for (k, v) in portal {
        let want = match k.as_str() {
            "choices" => "a(ss)",
            "current_filter" => "(sa(us))",
            _ => continue,
        };
        if v.signature() == want && too_large(v).is_none() {
            entries.push(Value::Entry(
                Box::new(Value::str(k)),
                Box::new(Value::variant(v.clone())),
            ));
        }
    }
    Value::Array("{sv}".into(), entries)
}

/// The answer without the filter that was in use.
pub fn without_filter(dict: &Value) -> Value {
    let keep = |e: &&Value| !matches!(e, Value::Entry(k, _) if **k == Value::str("current_filter"));
    match dict {
        Value::Array(sig, entries) => {
            Value::Array(sig.clone(), entries.iter().filter(keep).cloned().collect())
        }
        other => other.clone(),
    }
}

/// A dictionary as the router wants it from the actor: only the keys above, with the right types, and at most `MAX_FILES` addresses.
pub fn check_result_dict(v: &Value) -> Option<Value> {
    let (uris, portal) = read_result_dict(v)?;
    (uris.len() <= MAX_FILES).then(|| result_dict(&uris, &portal))
}

/// The addresses of `result_dict`, and the other keys.
#[allow(clippy::type_complexity)]
pub fn read_result_dict(v: &Value) -> Option<(Vec<String>, Vec<(String, Value)>)> {
    let Value::Array(sig, entries) = v else {
        return None;
    };
    if sig != "{sv}" || entries.len() > 3 {
        return None;
    }
    let mut uris = Vec::new();
    let mut portal = Vec::new();
    for e in entries {
        let Value::Entry(k, val) = e else { return None };
        let (Value::Str(k), Value::Variant(inner)) = (&**k, &**val) else {
            return None;
        };
        match (k.as_str(), &**inner) {
            ("uris", Value::Array(_, items)) => {
                for i in items {
                    let Value::Str(s) = i else { return None };
                    uris.push(s.clone());
                }
            }
            ("choices" | "current_filter", _) => portal.push((k.clone(), (**inner).clone())),
            _ => return None,
        }
    }
    Some((uris, portal))
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    s.as_bytes()
        .chunks(2)
        .map(|p| Some(hexval(p[0])? * 16 + hexval(p[1])?))
        .collect()
}

// ---- The frames ------------------------------------------------------------------------------------------------------

/// The code of an answer frame that carries a part of the files of a dialog or of a drag; more frames follow, the last one with the code 0.
pub const PART: u32 = 3;

/// The payload of a request frame: the token of the router (4 bytes) and the call of the app, as it came.
pub fn request_payload(token: u32, call: &[u8]) -> Vec<u8> {
    let mut v = token.to_be_bytes().to_vec();
    v.extend_from_slice(call);
    v
}

pub fn parse_request_payload(p: &[u8]) -> Option<(u32, &[u8])> {
    let t: [u8; 4] = p.get(..4)?.try_into().ok()?;
    Some((u32::from_be_bytes(t), &p[4..]))
}

/// The text of the response frame: `<token> <code> <hex of the a{sv}>`. Code 0 is done, 1 the user closed the dialog, 2 anything else.
pub fn response_text(token: u32, code: u32, dict: Option<&Value>) -> String {
    let mut s = format!("{token} {code}");
    if let Some(d) = dict {
        let mut w = Writer::new();
        if w.value(d).is_ok() {
            s.push(' ');
            s.push_str(&crate::hex(&w.buf));
        }
    }
    s
}

/// Read the text of a response frame: the token, the code and the dictionary (checked).
pub fn parse_response_text(t: &str) -> Option<(u32, u32, Option<Value>)> {
    let mut it = t.split(' ');
    let token: u32 = it.next()?.parse().ok()?;
    let code: u32 = it.next()?.parse().ok()?;
    let dict = match it.next() {
        None => None,
        Some(h) => {
            let b = unhex(h)?;
            let mut r = Reader::new(&b, 0, false, 0, Limits::default());
            let v = r.value("a{sv}", 0).ok()?;
            Some(check_result_dict(&v)?)
        }
    };
    // A dictionary comes with a chosen file (0) and with a part of the files of a drag (`PART`), and only then.
    if it.next().is_some() || (code == 0 || code == PART) != dict.is_some() {
        return None;
    }
    Some((token, code, dict))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbus::encode_message;

    fn entry(k: &str, v: Value) -> Value {
        Value::Entry(Box::new(Value::str(k)), Box::new(Value::variant(v)))
    }

    fn bytes(s: &[u8]) -> Value {
        Value::Array("y".into(), s.iter().map(|b| Value::Byte(*b)).collect())
    }

    fn raw(method: &str, parent: &str, opts: Vec<Value>) -> Vec<u8> {
        let m = Message {
            kind: CALL,
            serial: 5,
            path: Some("/org/freedesktop/portal/desktop".into()),
            interface: Some(IFACE.into()),
            member: Some(method.into()),
            destination: Some("org.freedesktop.portal.Desktop".into()),
            signature: "ssa{sv}".into(),
            body: vec![
                Value::str(parent),
                Value::str("Title"),
                Value::Array("{sv}".into(), opts),
            ],
            ..Default::default()
        };
        encode_message(&m).unwrap()
    }

    const DOC: &str = "/run/user/1000/doc/";

    #[test]
    fn a_call_keeps_the_known_options_of_its_method_and_nothing_else() {
        let opts = vec![
            entry("modal", Value::Bool(true)),
            entry("multiple", Value::Bool(true)),
            entry("directory", Value::Bool(true)),
            entry("current_name", Value::str("x.txt")),
            entry("evil", Value::str("x")),
            entry("accept_label", Value::U32(3)),
        ];
        let c = parse_call(&raw("OpenFile", "x11:1f", opts.clone()), DOC).unwrap();
        let keys: Vec<_> = c.opts.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            ["modal", "multiple", "directory"],
            "current_name is for SaveFile, evil is unknown, accept_label has the wrong type"
        );
        assert!(c.directory && c.writable);
        let s = parse_call(&raw("SaveFile", "wayland:abc", opts), DOC).unwrap();
        assert_eq!(
            s.opts.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["modal", "current_name"]
        );
        // The app can only lower `writable`.
        let w = parse_call(
            &raw("OpenFile", "", vec![entry("writable", Value::Bool(false))]),
            DOC,
        )
        .unwrap();
        assert!(!w.writable);
    }

    /// The call that GTK 4.18 sent for Ctrl+S in a new document on GNOME (taken from a core dump on the VM): the parent is the handle of the compositor, with
    /// punctuation and a space; there is `current_name` and no `current_file`. It was refused by an earlier `parent_ok`, and the refusal crashed the app.
    #[test]
    fn the_save_call_of_gnome_with_the_real_handle_is_accepted() {
        const HANDLE: &str = "wayland:WR59{Q`_1R>B nNso%~-Y8FWc1!a)gD~";
        let opts = vec![
            entry("modal", Value::Bool(true)),
            entry("current_name", Value::str("")),
            entry("handle_token", Value::str("gtk94249923")),
        ];
        let c = parse_call(&raw("SaveFile", HANDLE, opts), DOC).unwrap();
        assert_eq!(c.parent, HANDLE);
        assert_eq!(
            c.opts.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["modal", "current_name"],
            "no current_file, and the token is the router's business"
        );
        assert!(parent_ok(HANDLE));
        // Every handle of printable characters up to the length limit is accepted, and nothing longer, with a control character or above 0x7e.
        let mut x: u64 = 0x2545_f491_4f6c_dd1d;
        for i in 0..200 {
            let len = 1 + (i % 128);
            let h: String = (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (0x20 + (x % 95) as u8) as char
                })
                .collect();
            assert!(
                parent_ok(&format!("wayland:{h}")) && parent_ok(&format!("x11:{h}")),
                "{h:?}"
            );
            assert!(
                parse_call(&raw("SaveFile", &format!("wayland:{h}"), vec![]), DOC).is_ok(),
                "{h:?}"
            );
        }
        assert!(
            !parent_ok(&format!("wayland:{}", "a".repeat(129)))
                && parent_ok(&format!("wayland:{}", "a".repeat(128)))
        );
        for bad in [
            "wayland:",
            "x11:",
            "wayland",
            "Wayland:abc",
            "wayland:a\nb",
            "wayland:\u{80}",
            "wayland:\u{1b}[0m",
            "file:///x",
        ] {
            assert!(!parent_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_folder_the_app_names_must_be_a_place_it_already_sees() {
        let folder = |p: &str| {
            parse_call(
                &raw(
                    "OpenFile",
                    "",
                    vec![entry("current_folder", bytes(p.as_bytes()))],
                ),
                DOC,
            )
            .unwrap()
            .opts
            .len()
        };
        assert_eq!(folder("/run/user/1000/doc/ab12/dir\0"), 1);
        assert_eq!(folder("/home/user/secret\0"), 0);
        assert_eq!(folder("/run/user/1000/doc/../../../etc\0"), 0);
        assert_eq!(folder("/run/user/1000/doc/x\0y\0"), 0);
    }

    /// A path of `n` bytes below the document folder, NUL included, with accented letters (two bytes each).
    fn long_path(n: usize) -> Vec<u8> {
        let mut p = format!("{DOC}ab12/").into_bytes();
        let left = n - 1 - p.len();
        p.extend("\u{e8}".repeat(left / 2).bytes());
        p.extend("x".repeat(left % 2).bytes());
        p.push(0);
        assert_eq!(p.len(), n);
        p
    }

    #[test]
    fn each_kind_of_option_has_its_own_limit_and_what_is_left_out_is_said() {
        let kept = |method: &str, key: &str, v: Value| {
            let raw = raw(
                method,
                "",
                vec![entry(key, v), entry("modal", Value::Bool(true))],
            );
            assert!(raw.len() <= MAX_CALL, "{key}: {}", raw.len());
            let c = parse_call(&raw, DOC).unwrap();
            assert!(c.opts.iter().any(|(k, _)| k == "modal"));
            let is = c.opts.iter().any(|(k, _)| k == key);
            assert_eq!(
                c.left_out.len(),
                usize::from(!is),
                "{key}: {:?}",
                c.left_out
            );
            assert!(is || c.left_out[0].starts_with(&format!("{key} left out: ")));
            is
        };
        // A path: 64 bytes was the old limit, 4096 is the one of the system.
        for n in [63, 64, 65, 300, 4095, 4096, 4097] {
            for (method, key) in [
                ("OpenFile", "current_folder"),
                ("SaveFile", "current_folder"),
                ("SaveFile", "current_file"),
            ] {
                assert_eq!(
                    kept(method, key, bytes(&long_path(n))),
                    n <= 4096,
                    "{key} {n}"
                );
            }
        }
        // A list of filters, the types of one filter, the choices. The shortest entries, so that the call is not too large before the list is.
        let types = |n| {
            Value::Array(
                "(us)".into(),
                vec![Value::Struct(vec![Value::U32(0), Value::str("*")]); n],
            )
        };
        let filter = |name: &str, n| Value::Struct(vec![Value::str(name), types(n)]);
        for n in [63, 64, 65, 95, 218, 1023, 1024, 1025] {
            let is = n <= 1024;
            assert_eq!(kept("OpenFile", "current_filter", filter("\u{e8}", n)), is);
            let one = Value::Array("(sa(us))".into(), vec![filter("\u{e8}", n)]);
            assert_eq!(kept("OpenFile", "filters", one), is, "{n} types");
            let many = Value::Array("(sa(us))".into(), vec![filter("\u{e8}", 0); n]);
            assert_eq!(kept("SaveFile", "filters", many), is, "{n} filters");
            let s = || Value::str("");
            let choice = Value::Struct(vec![s(), s(), Value::Array("(ss)".into(), vec![]), s()]);
            let choices = Value::Array("(ssa(ss)s)".into(), vec![choice; n.min(218)]);
            assert_eq!(kept("OpenFile", "choices", choices), n <= 64, "{n} choices");
        }
        // A text, and a value of another type.
        for (n, is) in [(255, true), (256, true), (257, false)] {
            assert_eq!(
                kept("SaveFile", "current_name", Value::str(&"\u{e8}".repeat(n))),
                is
            );
        }
        assert!(!kept("OpenFile", "filters", Value::Bool(true)));
    }

    #[test]
    fn a_call_has_32_kib_and_filters_go_with_the_current_one() {
        // An option that nobody knows fills the call to the byte.
        let filled = |n: usize| {
            let pad = |k: usize| {
                raw(
                    "OpenFile",
                    "",
                    vec![entry("pad", Value::str(&"x".repeat(k)))],
                )
            };
            let raw = pad(n - pad(0).len());
            assert_eq!(raw.len(), n);
            raw
        };
        for n in [24 * 1024 + 1, 32 * 1024 - 1, 32 * 1024] {
            assert!(parse_call(&filled(n), DOC).is_ok(), "{n}");
        }
        for raw in [&filled(32 * 1024 + 1)[..], TOO_LARGE] {
            let e = parse_call(raw, DOC).unwrap_err().to_string();
            assert_eq!(e, "the app sent more than 32 KiB for one dialog");
        }
        let types = |n| {
            Value::Array(
                "(us)".into(),
                vec![Value::Struct(vec![Value::U32(0), Value::str("*")]); n],
            )
        };
        let filter = |n| Value::Struct(vec![Value::str("All"), types(n)]);
        for (n, left) in [(1024, 2), (1025, 0)] {
            let opts = vec![
                entry("current_filter", filter(1)),
                entry("filters", Value::Array("(sa(us))".into(), vec![filter(n)])),
            ];
            let c = parse_call(&raw("OpenFile", "", opts), DOC).unwrap();
            assert_eq!(c.opts.len(), left, "{:?}", c.left_out);
        }
    }

    #[test]
    fn the_names_of_save_files_have_the_limit_of_a_name() {
        let call = |names: Vec<Value>| {
            let files = Value::Array("ay".into(), names);
            parse_call(&raw("SaveFiles", "", vec![entry("files", files)]), DOC)
        };
        let name = |n: usize| {
            let mut b = "\u{e8}".repeat(n / 2).into_bytes();
            b.extend(vec![b'x'; n % 2]);
            b
        };
        for (n, ok) in [
            (63, true),
            (64, true),
            (65, true),
            (254, true),
            (255, true),
            (256, false),
            (5000, false),
        ] {
            let with_nul = [name(n), vec![0]].concat();
            let c = call(vec![bytes(&with_nul)]);
            assert_eq!(c.is_ok(), ok, "{n}");
            if let Ok(c) = c {
                assert_eq!((c.names, c.left_out.len()), (vec![name(n)], 0));
                assert_eq!(c.opts.len(), 1, "the portal gets the names");
            }
        }
        for (n, ok) in [(64, true), (65, true), (1024, true), (1025, false)] {
            assert_eq!(call(vec![bytes(b"a\0"); n]).is_ok(), ok, "{n} files");
        }
    }

    #[test]
    fn a_folder_of_the_host_is_kept_only_as_the_rule_of_the_actor_maps_it() {
        let start =
            |p: &str| (p == "/panpak/home/Downloads").then(|| "/home/user/Downloads".to_string());
        let call = |key: &str, p: &str| {
            parse_call_with(
                &raw(
                    "SaveFile",
                    "",
                    vec![entry(key, bytes(format!("{p}\0").as_bytes()))],
                ),
                DOC,
                &start,
            )
            .unwrap()
            .opts
        };
        // Mapped: the folder of the host, as the portal reads it (bytes ending with a NUL).
        let o = call("current_folder", "/panpak/home/Downloads");
        assert_eq!(o.len(), 1);
        assert_eq!(
            (o[0].0.as_str(), path_text(&o[0].1).as_deref()),
            ("current_folder", Some("/home/user/Downloads"))
        );
        assert_eq!(bytes_of(&o[0].1).unwrap().last(), Some(&0));
        // Not mapped: dropped. A file to save is never mapped, only a document path passes.
        assert!(call("current_folder", "/home/user/secret").is_empty());
        assert!(call("current_file", "/panpak/home/Downloads").is_empty());
        // A document path does not ask the rule.
        let never = |_: &str| -> Option<String> { panic!("asked") };
        let c = parse_call_with(
            &raw(
                "OpenFile",
                "",
                vec![entry(
                    "current_folder",
                    bytes(b"/run/user/1000/doc/ab12/dir\0"),
                )],
            ),
            DOC,
            &never,
        )
        .unwrap();
        assert_eq!(c.opts.len(), 1);
    }

    #[test]
    fn a_bad_call_is_refused() {
        for (m, parent) in [
            ("OpenFile", "file:///etc"),
            ("OpenFile", "x11:"),
            ("OpenFile", "x11:a\tb"),
            ("OpenFile", "wayland:a\u{7f}"),
            ("OpenFile", "wayland:caf\u{e9}"),
            ("OpenFile", "gtk:abc"),
            ("Nope", ""),
        ] {
            assert!(
                parse_call(&raw(m, parent, vec![]), DOC).is_err(),
                "{m} {parent}"
            );
        }
        assert!(parse_call(b"not a message", DOC).is_err());
        assert!(parse_call(&vec![0u8; MAX_CALL + 1], DOC).is_err());
        // Names for SaveFiles must be names.
        let bad = raw(
            "SaveFiles",
            "",
            vec![entry(
                "files",
                Value::Array("ay".into(), vec![bytes(b"a/b\0")]),
            )],
        );
        assert!(parse_call(&bad, DOC).is_err());
        let good = raw(
            "SaveFiles",
            "",
            vec![entry(
                "files",
                Value::Array("ay".into(), vec![bytes(b"a.txt\0"), bytes(b"b.txt\0")]),
            )],
        );
        assert_eq!(
            parse_call(&good, DOC).unwrap().names,
            [b"a.txt".to_vec(), b"b.txt".to_vec()]
        );
    }

    #[test]
    fn addresses_are_read_and_made_without_loss() {
        assert_eq!(
            file_uri_to_path("file:///a/b%20c/%C3%A9.txt").unwrap(),
            PathBuf::from("/a/b c/\u{e9}.txt")
        );
        assert_eq!(
            file_uri_to_path("file://localhost/x").unwrap(),
            PathBuf::from("/x")
        );
        for bad in [
            "file://other/x",
            "http://x/y",
            "file:///a%00b",
            "file:///a%2",
            "file:///a%zz",
            "file://",
            "/plain",
        ] {
            assert!(file_uri_to_path(bad).is_err(), "{bad}");
        }
        use std::os::unix::ffi::OsStrExt;
        for p in ["/a/b c/\u{e9}.txt", "/x/%/y", "/with#hash?query"] {
            let uri = format!("file://{}", percent_encode(p.as_bytes()));
            assert!(uri.is_ascii());
            assert_eq!(
                file_uri_to_path(&uri).unwrap().as_os_str().as_bytes(),
                p.as_bytes()
            );
        }
        assert_eq!(
            document_uri("/run/user/1000", "ab12", b"a b.txt"),
            "file:///run/user/1000/doc/ab12/a%20b.txt"
        );
    }

    #[test]
    fn the_answer_is_checked_on_both_sides_of_the_frame() {
        let d = result_dict(
            &["file:///run/user/1000/doc/a/x".to_string()],
            &[
                ("junk".into(), Value::str("x")),
                ("choices".into(), Value::Array("(ss)".into(), vec![])),
            ],
        );
        let text = response_text(9, 0, Some(&d));
        let (t, code, back) = parse_response_text(&text).unwrap();
        assert_eq!((t, code), (9, 0));
        assert_eq!(
            back.as_ref().and_then(check_result_dict),
            back,
            "what is accepted is accepted again"
        );
        // Closed or ended: a code and no dictionary; a success without one, or a failure with one, is not an answer.
        assert_eq!(
            parse_response_text(&response_text(3, 1, None)),
            Some((3, 1, None))
        );
        assert!(parse_response_text("3 0").is_none());
        // A part of the files of a drag carries a dictionary, as a success does; a part without one is not an answer.
        let part = response_text(9, PART, Some(&d));
        assert_eq!(
            parse_response_text(&part).map(|(t, c, _)| (t, c)),
            Some((9, PART))
        );
        assert!(parse_response_text(&format!("9 {PART}")).is_none());
        assert!(parse_response_text(&response_text(9, 1, Some(&d))).is_none());
        assert!(parse_response_text(&format!("{} extra", text)).is_none());
        assert!(parse_response_text("x 0").is_none());
        // A dictionary with a key that is not on the list is refused.
        let evil = Value::Array("{sv}".into(), vec![entry("writable", Value::Bool(true))]);
        assert!(check_result_dict(&evil).is_none());
        // Without the filter, for an answer that does not fit a frame: the addresses and the choices stay.
        let filter = Value::Struct(vec![Value::str("All"), Value::Array("(us)".into(), vec![])]);
        let choices = Value::Array("(ss)".into(), vec![]);
        let with = [
            ("choices".into(), choices),
            ("current_filter".into(), filter),
        ];
        let full = result_dict(&["file:///run/user/1000/doc/a/x".to_string()], &with);
        assert_eq!(check_result_dict(&full).as_ref(), Some(&full));
        assert_eq!(without_filter(&full), d);
        // The payload of a request.
        let p = request_payload(77, b"call");
        assert_eq!(parse_request_payload(&p), Some((77, &b"call"[..])));
        assert!(parse_request_payload(b"abc").is_none());
    }

    /// Writes the seeds of the fuzz target when asked: `PANPAK_WRITE_SEEDS=<folder> cargo test -p panpak-core seeds_for_the_fuzz_target -- --ignored`.
    #[test]
    #[ignore = "writes files when asked, checks nothing"]
    fn seeds_for_the_fuzz_target() {
        let dir = std::env::var_os("PANPAK_WRITE_SEEDS").expect("PANPAK_WRITE_SEEDS=<folder>");
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let opts = vec![
            entry("modal", Value::Bool(true)),
            entry("multiple", Value::Bool(true)),
            entry("accept_label", Value::str("Open")),
            entry("current_folder", bytes(b"/run/user/1000/doc/ab/x\0")),
        ];
        std::fs::write(dir.join("open"), raw("OpenFile", "x11:1f", opts.clone())).unwrap();
        std::fs::write(dir.join("save"), raw("SaveFile", "wayland:abc", opts)).unwrap();
        let gnome = vec![
            entry("modal", Value::Bool(true)),
            entry("current_name", Value::str("")),
        ];
        std::fs::write(
            dir.join("save-gnome-handle"),
            raw(
                "SaveFile",
                "wayland:WR59{Q`_1R>B nNso%~-Y8FWc1!a)gD~",
                gnome,
            ),
        )
        .unwrap();
        let d = result_dict(&["file:///run/user/1000/doc/a/x".to_string()], &[]);
        std::fs::write(dir.join("answer"), response_text(1, 0, Some(&d))).unwrap();
        std::fs::write(
            dir.join("payload"),
            request_payload(5, &raw("OpenFile", "", vec![])),
        )
        .unwrap();
        std::fs::write(dir.join("uri"), "file:///a/b%20c/x.txt").unwrap();
    }
}
