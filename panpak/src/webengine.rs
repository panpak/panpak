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
    /// Chromium with the helper of its sandbox, in an app that does not say what it is.
    Undeclared,
    /// Electron: whether its windows use the sandbox is in its code.
    Electron,
    /// The web engine of Qt.
    Qt,
    /// The engine inside another program (CEF: ONLYOFFICE), or without the helper. It chooses by itself, and what is known turns the sandbox off.
    Embedded,
}

/// What the desktop file of an app says of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Says {
    /// The category `WebBrowser`.
    pub browser: bool,
    /// The category `TerminalEmulator`.
    pub terminal: bool,
    /// The category `IDE`.
    pub ide: bool,
    /// It opens web addresses. Apps that only take links from others say so too: it is enough only for Chromium by itself.
    pub web_links: bool,
}

pub fn says(categories: &str, mime_types: &str) -> Says {
    let has = |list: &str, what: &[&str]| list.split(';').any(|w| what.contains(&w.trim()));
    Says {
        browser: has(categories, &["WebBrowser"]),
        terminal: has(categories, &["TerminalEmulator"]),
        ide: has(categories, &["IDE"]),
        web_links: has(
            mime_types,
            &["x-scheme-handler/http", "x-scheme-handler/https"],
        ),
    }
}

/// What the AppImage carries, if it is a web engine.
pub fn find(nodes: &[Node], says: Says) -> Option<App> {
    let mut files: BTreeMap<&Path, u8> = BTreeMap::new();
    let (mut qt, mut helper, mut cef) = (false, false, false);
    for n in nodes.iter().filter(|n| matches!(n.kind, Kind::File { .. })) {
        let (Some(dir), Some(name)) =
            (n.path.parent(), n.path.file_name().and_then(|f| f.to_str()))
        else {
            continue;
        };
        qt |= name == "QtWebEngineProcess";
        helper |= name == panpak_core::inner_sandbox::HELPER;
        cef |= name == "libcef.so";
        // The data without which the engine does not run, all in one folder.
        match panpak_core::inner_sandbox::data_of_engine(name) {
            0 => continue,
            bit => *files.entry(dir).or_default() |= bit,
        }
    }
    let chromium = helper
        || files
            .values()
            .any(|b| *b == panpak_core::inner_sandbox::ENGINE_DATA);
    let electron = nodes
        .iter()
        .any(|n| n.path.ends_with("resources/app.asar") || n.path.ends_with("resources/app"));
    Some(if !chromium && !qt {
        return None;
    } else if says.browser {
        App::Browser
    } else if chromium && electron {
        App::Electron
    } else if chromium && says.web_links && !cef {
        App::Browser
    } else if chromium && helper && !cef {
        App::Undeclared
    } else if chromium {
        App::Embedded
    } else {
        App::Qt
    })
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
            // Electron's own, the same in every app.
            if p.file_name()
                .is_some_and(|f| f == "default_app.asar" || f == "electron.asar")
            {
                return false;
            }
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
            let last = have < buf.len();
            if has_sign(&buf[..have], kept == 0, last) {
                return Ok(Signs::Some);
            }
            if last {
                break;
            }
            buf.copy_within(have - OVERLAP..have, 0);
            kept = OVERLAP;
        }
    }
    Ok(Signs::None)
}

/// `first` and `last`: whether the piece begins and ends the file. A word that touches another edge is left to the piece that has it whole.
fn has_sign(b: &[u8], first: bool, last: bool) -> bool {
    let any = |what: &str| memmem::find(b, what.as_bytes()).is_some();
    any("<webview")
        || any("createElement(\"webview\"")
        || any("createElement('webview'")
        || any("WebContentsView")
        || memmem::find_iter(b, "BrowserView")
            .any(|i| starts_word(b, i, first) && ends_word(b, i + 11, last))
        || memmem::find_iter(b, "webviewTag").any(|i| is_true(&b[i + 10..], last))
        || memmem::find_iter(b, "sandbox")
            .any(|i| starts_key(b, i, first) && is_true(&b[i + 7..], last))
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

fn starts_word(b: &[u8], i: usize, first: bool) -> bool {
    i.checked_sub(1).map_or(first, |j| !word(b[j]))
}

fn ends_word(b: &[u8], at: usize, last: bool) -> bool {
    b.get(at).map_or(last, |c| !word(*c))
}

/// A key of an object that begins at `i` (after a quote or not), not the end of a longer name nor a member (`x.sandbox`).
fn starts_key(b: &[u8], i: usize, first: bool) -> bool {
    let i = match i.checked_sub(1).map(|j| b[j]) {
        Some(b'"' | b'\'') => i - 1,
        _ => i,
    };
    starts_word(b, i, first) && (i == 0 || b[i - 1] != b'.')
}

/// `: true` or `:!0` after the name of a key.
fn is_true(rest: &[u8], last: bool) -> bool {
    let rest = rest
        .strip_prefix(b"\"")
        .or(rest.strip_prefix(b"'"))
        .unwrap_or(rest);
    let Some(v) = rest.trim_ascii_start().strip_prefix(b":") else {
        return false;
    };
    let v = v.trim_ascii_start();
    v.starts_with(b"!0") && ends_word(v, 2, last) || v.starts_with(b"true") && ends_word(v, 4, last)
}

/// Whether a conversion of today would give `inner_sandbox` to an installed app that does not have it: it was converted by an earlier Panpak (or its permissions were
/// chosen by hand). The category of the desktop file is not in the package: a browser is known by the addresses that it opens. What cannot be read is a "no".
pub fn would_have_it_now(
    man: &panpak_core::Manifest,
    (chunks, entries): (&[panpak_core::Chunk], &[panpak_core::Entry]),
    tree: &Path,
) -> bool {
    if man.origin.is_none() || panpak_core::inner_sandbox::of(man).is_some() {
        return false;
    }
    let nodes: Vec<Node> = entries
        .iter()
        .map(|e| {
            let kind = match &e.kind {
                panpak_core::Kind::File { chunks: ids } => Kind::File {
                    len: ids
                        .iter()
                        .filter_map(|&i| chunks.get(i as usize))
                        .map(|c| u64::from(c.raw))
                        .sum(),
                },
                panpak_core::Kind::Dir => Kind::Dir,
                panpak_core::Kind::Link(to) => Kind::Symlink(to.into()),
            };
            Node::listed(e.path.clone(), kind)
        })
        .collect();
    let web_links = man
        .desktop
        .as_ref()
        .and_then(|d| d.schemes.as_ref())
        .is_some_and(|s| s.iter().any(|s| s == "http" || s == "https"));
    let says = Says {
        web_links,
        ..Default::default()
    };
    match find(&nodes, says) {
        Some(App::Browser | App::Undeclared | App::Qt) => true,
        Some(App::Electron) => panpak_core::treefs::Tree::open(tree)
            .and_then(|t| Ok(signs(&nodes, |p| t.open_regular(p))?))
            .is_ok_and(|s| s == Signs::Some),
        Some(App::Embedded) | None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(files: &[&str]) -> Vec<Node> {
        files
            .iter()
            .map(|p| Node::listed(p, Kind::File { len: 1 }))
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
        let none = Says::default();
        let browser = says("Network;WebBrowser;", "");
        let links = says("Network;", "text/html; x-scheme-handler/https;");
        assert!(browser.browser && !browser.web_links && links.web_links && !links.browser);
        assert_eq!(
            says("Game;NotAWebBrowser;", "x-scheme-handler/heroic;"),
            none
        );
        let electron = with(&["opt/x/chrome-sandbox", "opt/x/resources/app.asar"]);
        let cef = with(&["opt/x/chrome-sandbox", "opt/x/libcef.so"]);
        let qt = nodes(&["usr/libexec/QtWebEngineProcess"]);
        for (n, s, want) in [
            // ungoogled-chromium 159 has no `chrome-sandbox`; an older engine is known by it.
            (with(&[]), browser, App::Browser),
            (with(&[]), links, App::Browser),
            (nodes(&["usr/bin/chrome-sandbox"]), browser, App::Browser),
            (nodes(&["usr/bin/chrome-sandbox"]), none, App::Undeclared),
            (with(&[]), none, App::Embedded),
            (cef.clone(), none, App::Embedded),
            (cef, links, App::Embedded),
            (electron.clone(), none, App::Electron),
            (electron.clone(), links, App::Electron),
            (electron, browser, App::Browser),
            (qt.clone(), none, App::Qt),
            (qt.clone(), links, App::Qt),
            (qt, browser, App::Browser),
        ] {
            assert_eq!(find(&n, s), Some(want), "{n:?} {s:?}");
        }
        // Part of the data, or the data in different folders, is no engine; nor is a link or a folder with the name.
        for i in 0..3 {
            let mut some = ENGINE.to_vec();
            some.remove(i);
            assert_eq!(find(&nodes(&some), browser), None);
        }
        assert_eq!(
            find(
                &nodes(&["a/icudtl.dat", "b/snapshot_blob.bin", "c/x_100_percent.pak"]),
                browser
            ),
            None
        );
        for kind in [Kind::Symlink("x".into()), Kind::Dir] {
            let n = vec![Node::listed("usr/bin/chrome-sandbox", kind)];
            assert_eq!(find(&n, browser), None);
        }
        assert_eq!(find(&nodes(&["usr/bin/chrome-sandbox2"]), browser), None);
    }

    #[test]
    fn an_app_converted_before_is_one_that_a_conversion_of_today_would_treat_otherwise() {
        let tree = std::env::temp_dir().join(format!("webengine-{}", std::process::id()));
        let entry = |p: &str, kind| panpak_core::Entry {
            path: p.into(),
            mode: 0o644,
            kind,
            info: Default::default(),
        };
        let file = |p: &str| entry(p, panpak_core::Kind::File { chunks: vec![0] });
        let dir = |p: &str| entry(p, panpak_core::Kind::Dir);
        let man = |perms: &str, origin: bool| -> panpak_core::Manifest {
            let o = "[origin]\nconverted_from = \"t.AppImage\"\nversion = \"1\"\nsha256 = \"00\"\nsigned_by_upstream = false\n";
            toml::from_str(&format!(
                "[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"AppRun\"\n[permissions]\n{perms}{}",
                if origin { o } else { "" }
            ))
            .unwrap()
        };
        let now = |m: &panpak_core::Manifest, len: usize, e: &[panpak_core::Entry]| {
            let chunk = panpak_core::Chunk {
                hash: [0; 32],
                off: 0,
                comp: 0,
                raw: len as u32,
            };
            would_have_it_now(m, (&[chunk], e), &tree)
        };
        let (sign, plain) = ("new WebContentsView()", "nothing to be seen.");
        // Electron with its code in one file, and in a folder, which has an entry of its own.
        for (path, helper) in [("app.asar", true), ("app/main.js", false)] {
            let at = tree.join("resources").join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            let mut app = vec![file(&format!("resources/{path}"))];
            if helper {
                app.push(file("chrome-sandbox"));
            } else {
                app.push(dir("resources/app"));
                app.extend(["icudtl.dat", "snapshot_blob.bin", "x_100_percent.pak"].map(file));
            }
            for (code, want) in [(sign, true), (plain, false)] {
                std::fs::write(&at, code).unwrap();
                assert_eq!(now(&man("", true), code.len(), &app), want, "{path} {code}");
            }
            std::fs::write(&at, sign).unwrap();
            assert!(!now(&man("", false), sign.len(), &app), "a built package");
            let has = "inner_sandbox = \"chromium\"\n";
            assert!(!now(&man(has, true), sign.len(), &app));
            // A tree that is not as the index says: no answer from outside it, from a file that is not there, or beyond the length that was signed.
            assert!(!now(&man("", true), 5, &app));
            std::fs::remove_file(&at).unwrap();
            assert!(!now(&man("", true), sign.len(), &app));
            let out = tree.with_extension("out");
            std::fs::write(&out, sign).unwrap();
            std::os::unix::fs::symlink(&out, &at).unwrap();
            assert!(!now(&man("", true), sign.len(), &app));
            std::fs::remove_file(&out).unwrap();
        }
        assert!(now(&man("", true), 1, &[file("chrome-sandbox")]));
        std::fs::remove_dir_all(&tree).unwrap();
    }

    fn look(code: &[u8]) -> Signs {
        let n = vec![Node::listed(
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
            // What is no sign stays none when it is cut in the middle, or where the next piece begins.
            for no in [
                "BrowserViewport",
                "MyBrowserView",
                "{sandbox:trueish}",
                "e.sandbox:!0",
            ] {
                for before in [at, at - OVERLAP] {
                    let mut b = vec![b' '; before];
                    b.extend_from_slice(no.as_bytes());
                    b.resize(at + PIECE, b' ');
                    assert_eq!(look(&b), Signs::None, "{before} {no}");
                }
            }
        }
        let n = vec![Node::listed(
            "resources/app.asar",
            Kind::File { len: MAX_CODE + 1 },
        )];
        let r = signs(&n, |_| -> std::io::Result<&[u8]> {
            panic!("nothing is opened")
        });
        assert_eq!(r.unwrap(), Signs::TooLarge);
        // The limit is for all the files together.
        let half = |p| {
            Node::listed(
                p,
                Kind::File {
                    len: MAX_CODE / 2 + 1,
                },
            )
        };
        let n = [half("resources/a.asar"), half("resources/b.asar")];
        assert_eq!(signs(&n, |_| Ok(&b""[..])).unwrap(), Signs::TooLarge);
    }

    #[test]
    fn only_the_code_of_the_app_is_read() {
        let n = nodes(&[
            "opt/x/resources/app.asar",
            "opt/x/resources/obsidian.asar",
            "bin/resources/app/out/main.js",
            "bin/resources/app/package.json",
            "usr/share/doc/a.js",
            "opt/x/resources/default_app.asar",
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
