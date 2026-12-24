// SPDX-License-Identifier: MIT OR Apache-2.0
//! The web engine of an AppImage, as `convert` finds it (PANPAK-FORMAT.md §7.9, "The app's own sandbox"): from the names of its files, what its desktop file says it is, and,
//! for an Electron app, the signs in its code. Everything is read as data. The author of the AppImage decides what it carries: an app that looks like another kind
//! gets the shapes of the browsers and nothing more (THREAT-MODEL.md KL-9).

use crate::image::{Kind, Node};
use memchr::memmem;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    /// It opens the web: its pages are protected, or the person is asked at that start.
    Browser,
    /// Electron: whether its windows use the sandbox is in its code.
    Electron,
    /// The web engine of Qt.
    Qt,
    /// The engine inside another program (CEF: ONLYOFFICE). It chooses by itself, and what is known turns the sandbox off.
    Embedded,
}

/// What the AppImage carries, if it is a web engine. `browser`: its desktop file says that it is one (`says_browser`).
pub fn find(nodes: &[Node], browser: bool) -> Option<App> {
    let mut files: BTreeMap<&Path, u8> = BTreeMap::new();
    let (mut qt, mut helper) = (false, false);
    for n in nodes.iter().filter(|n| matches!(n.kind, Kind::File { .. })) {
        let (Some(dir), Some(name)) =
            (n.path.parent(), n.path.file_name().and_then(|f| f.to_str()))
        else {
            continue;
        };
        qt |= name == "QtWebEngineProcess";
        helper |= name == "chrome-sandbox";
        // The data without which the engine does not run, all in one folder.
        let bit = match name {
            "icudtl.dat" => 1,
            "v8_context_snapshot.bin" | "snapshot_blob.bin" => 2,
            _ if name.ends_with("_100_percent.pak") => 4,
            _ => continue,
        };
        *files.entry(dir).or_default() |= bit;
    }
    let chromium = helper || files.values().any(|b| *b == 7);
    let electron = nodes
        .iter()
        .any(|n| n.path.ends_with("resources/app.asar") || n.path.ends_with("resources/app"));
    match (chromium, qt) {
        (true, _) if electron => Some(App::Electron),
        (true, _) | (_, true) if browser => Some(App::Browser),
        (true, _) => Some(App::Embedded),
        (false, true) => Some(App::Qt),
        (false, false) => None,
    }
}

/// Whether the desktop file of an app says that it is a browser: its category, or that it opens web addresses.
pub fn says_browser(categories: &str, mime_types: &str) -> bool {
    let has = |list: &str, what: &[&str]| list.split(';').any(|w| what.contains(&w.trim()));
    has(categories, &["WebBrowser"])
        || has(
            mime_types,
            &["x-scheme-handler/http", "x-scheme-handler/https"],
        )
}

/// The most that is read of the code of an app, in all.
const MAX_CODE: u64 = 512 << 20;
const PIECE: usize = 1 << 20;
/// Longer than any sign with the spaces that may be in it: what two pieces share.
const OVERLAP: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signs {
    /// The code has pages apart from its own windows, or asks for the sandbox.
    Some,
    None,
    /// More than `MAX_CODE`: not read to the end, and nothing was found until there.
    TooLarge,
}

/// The files that hold the code of an Electron app: its archives, or its scripts when they are not in one.
fn code(nodes: &[Node]) -> Vec<(&PathBuf, u64)> {
    nodes
        .iter()
        .filter_map(|n| match n.kind {
            Kind::File { len } => Some((&n.path, len)),
            _ => None,
        })
        .filter(|(p, _)| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            let parts: Vec<_> = p.iter().collect();
            match ext {
                "asar" => parts.iter().any(|c| *c == "resources"),
                "js" | "cjs" | "mjs" => parts
                    .windows(2)
                    .any(|w| w[0] == "resources" && w[1] == "app"),
                _ => false,
            }
        })
        .collect()
}

/// Looks for the signs in the code of an Electron app. A file that cannot be read is an error, as everywhere in `convert`; code that is compressed or compiled shows no
/// sign.
pub fn signs<R: Read>(
    nodes: &[Node],
    mut open: impl FnMut(&Path) -> std::io::Result<R>,
) -> std::io::Result<Signs> {
    let mut left = MAX_CODE;
    let mut buf = vec![0u8; OVERLAP + PIECE];
    for (path, len) in code(nodes) {
        if len > left {
            return Ok(Signs::TooLarge);
        }
        left -= len;
        let mut f = open(path)?.take(len);
        let mut kept = 0;
        loop {
            let mut have = kept;
            while have < buf.len() {
                match f.read(&mut buf[have..])? {
                    0 => break,
                    n => have += n,
                }
            }
            if has_sign(&buf[..have]) {
                return Ok(Signs::Some);
            }
            if have < buf.len() {
                break;
            }
            buf.copy_within(have - OVERLAP..have, 0);
            kept = OVERLAP;
        }
    }
    Ok(Signs::None)
}

fn has_sign(b: &[u8]) -> bool {
    let any = |what: &str| memmem::find(b, what.as_bytes()).is_some();
    any("<webview")
        || any("createElement(\"webview\"")
        || any("createElement('webview'")
        || any("WebContentsView")
        || memmem::find_iter(b, "BrowserView").any(|i| ends_word(b, i + 11))
        || memmem::find_iter(b, "webviewTag").any(|i| is_true(&b[i + 10..]))
        || memmem::find_iter(b, "sandbox").any(|i| starts_key(b, i) && is_true(&b[i + 7..]))
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

fn ends_word(b: &[u8], at: usize) -> bool {
    !b.get(at).is_some_and(|c| word(*c))
}

/// A key of an object that begins at `i` (after a quote or not), not the end of a longer name nor a member (`x.sandbox`).
fn starts_key(b: &[u8], i: usize) -> bool {
    let before = match i.checked_sub(1).map(|j| b[j]) {
        Some(b'"' | b'\'') => i.checked_sub(2).map(|j| b[j]),
        c => c,
    };
    !before.is_some_and(|c| word(c) || c == b'.')
}

/// `: true` or `:!0` after the name of a key.
fn is_true(rest: &[u8]) -> bool {
    let rest = rest
        .strip_prefix(b"\"")
        .or(rest.strip_prefix(b"'"))
        .unwrap_or(rest);
    let Some(v) = rest.trim_ascii_start().strip_prefix(b":") else {
        return false;
    };
    let v = v.trim_ascii_start();
    v.starts_with(b"!0") && ends_word(v, 2) || v.starts_with(b"true") && ends_word(v, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(files: &[&str]) -> Vec<Node> {
        files
            .iter()
            .map(|p| Node::for_test(p, Kind::File { len: 1 }))
            .collect()
    }

    const ENGINE: [&str; 3] = [
        "opt/x/icudtl.dat",
        "opt/x/v8_context_snapshot.bin",
        "opt/x/chrome_100_percent.pak",
    ];

    #[test]
    fn the_engine_is_known_from_its_data_and_the_app_from_what_it_says() {
        let with = |more: &[&str]| nodes(&[&ENGINE[..], more].concat());
        // ungoogled-chromium 159 has no `chrome-sandbox`.
        assert_eq!(find(&with(&[]), true), Some(App::Browser));
        assert_eq!(
            find(&with(&["opt/x/libcef.so"]), false),
            Some(App::Embedded)
        );
        let electron = with(&["opt/x/resources/app.asar"]);
        assert_eq!(find(&electron, false), Some(App::Electron));
        assert_eq!(
            find(&electron, true),
            Some(App::Electron),
            "its code decides"
        );
        assert_eq!(
            find(&nodes(&["usr/bin/chrome-sandbox"]), true),
            Some(App::Browser),
            "an older engine, by its helper"
        );
        let qt = nodes(&["usr/libexec/QtWebEngineProcess"]);
        assert_eq!(find(&qt, false), Some(App::Qt));
        assert_eq!(find(&qt, true), Some(App::Browser));
        // Part of the data, or the data in different folders, is no engine; nor is a link or a folder with the name.
        for i in 0..3 {
            let mut some = ENGINE.to_vec();
            some.remove(i);
            assert_eq!(find(&nodes(&some), true), None);
        }
        assert_eq!(
            find(
                &nodes(&["a/icudtl.dat", "b/snapshot_blob.bin", "c/x_100_percent.pak"]),
                true
            ),
            None
        );
        for kind in [Kind::Symlink("x".into()), Kind::Dir] {
            let n = vec![Node::for_test("usr/bin/chrome-sandbox", kind)];
            assert_eq!(find(&n, true), None);
        }
        assert_eq!(find(&nodes(&["usr/bin/chrome-sandbox2"]), true), None);
    }

    #[test]
    fn a_browser_says_so_in_its_desktop_file() {
        assert!(says_browser("Network;WebBrowser;", ""));
        assert!(says_browser("", "text/html; x-scheme-handler/https;"));
        assert!(!says_browser(
            "Network;InstantMessaging;",
            "x-scheme-handler/heroic;"
        ));
        assert!(!says_browser("Game;NotAWebBrowser;", ""));
    }

    fn look(code: &[u8]) -> Signs {
        let n = vec![Node::for_test(
            "resources/app.asar",
            Kind::File {
                len: code.len() as u64,
            },
        )];
        signs(&n, |_| Ok(code)).unwrap()
    }

    #[test]
    fn each_sign_alone_is_enough_and_what_looks_like_one_is_not() {
        for s in [
            "webPreferences:{webviewTag:!0,x:1}",
            "{ 'webviewTag' : true }",
            "return`<webview src=x>`",
            "document.createElement(\"webview\")",
            "document.createElement('webview')",
            "new WebContentsView({})",
            "new e.BrowserView(t)",
            "webPreferences:{sandbox:!0}",
            "{\"sandbox\": true}",
            "sandbox:true",
        ] {
            assert_eq!(look(s.as_bytes()), Signs::Some, "{s}");
        }
        for s in [
            "",
            "webviewTag:!1",
            "webviewTag:!01",
            "{sandbox:false}",
            "{sandbox:trueish}",
            "e.sandbox:!0",
            "noSandbox:!0,my_sandbox:!0",
            "sandbox=true",
            "BrowserViewport",
            "nodeIntegration:!0",
            "\u{0}\u{1}compressed\u{2}",
        ] {
            assert_eq!(look(s.as_bytes()), Signs::None, "{s}");
        }
    }

    #[test]
    fn a_sign_is_found_wherever_the_pieces_are_cut_and_too_much_code_is_not_read() {
        for at in PIECE + OVERLAP - 40..PIECE + OVERLAP + 4 {
            let mut b = vec![b' '; at];
            b.extend_from_slice(b"{ 'sandbox' : true }");
            b.resize(at + PIECE, b' ');
            assert_eq!(look(&b), Signs::Some, "{at}");
        }
        let n = vec![Node::for_test(
            "resources/app.asar",
            Kind::File { len: MAX_CODE + 1 },
        )];
        let r = signs(&n, |_| -> std::io::Result<&[u8]> {
            panic!("nothing is opened")
        });
        assert_eq!(r.unwrap(), Signs::TooLarge);
    }

    #[test]
    fn only_the_code_of_the_app_is_read() {
        let n = nodes(&[
            "opt/x/resources/app.asar",
            "opt/x/resources/obsidian.asar",
            "bin/resources/app/out/main.js",
            "bin/resources/app/package.json",
            "usr/share/doc/a.js",
            "app.asar",
        ]);
        let mut read = Vec::new();
        let r = signs(&n, |p| {
            read.push(p.display().to_string());
            Ok(&b"x"[..])
        });
        assert_eq!(r.unwrap(), Signs::None);
        assert_eq!(
            read,
            [
                "opt/x/resources/app.asar",
                "opt/x/resources/obsidian.asar",
                "bin/resources/app/out/main.js"
            ]
        );
    }
}
