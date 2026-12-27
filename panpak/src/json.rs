// SPDX-License-Identifier: MIT OR Apache-2.0
//! The JSON contract of `panpak` (docs/JSON.md): one document for a command that reads, always in the same envelope, for a front end and for scripts.
//!
//! `--json=N` asks for the version N of the contract, `--json` for the one that this panpak speaks. Standard output has the document and nothing else; standard
//! error has the text for people, as without the option. A text in a document is for the person, in the person's language; a key never changes with the language.
use crate::*;
use panpak_core::ErrorCode;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};

/// The version of the contract. Within a version only additions are allowed (docs/JSON.md says which lists are closed).
pub const CONTRACT: u32 = 1;

/// The commands that have a document.
const COMMANDS: &[&str] = &[
    "version",
    "list",
    "inspect",
    "icon",
    "start",
    "verify",
    "protected",
];

/// The options that go with `--json`. Any other is refused, also one that is added later: an option may answer in the place of the person (`--yes`,
/// `--trust-first-key`), and with a front end the answers come from the person only.
const WITH_JSON: &[&str] = &["--"];

/// Longest text of a third party (a name, a version, a file) in a document, in characters.
const MAX_TEXT: usize = 300;

/// Longest text of an error.
const MAX_OWN_TEXT: usize = 4000;

/// A document was asked for: from here on an error is a document too.
static ASKED: AtomicBool = AtomicBool::new(false);
/// The document was written: there is never a second one.
static WRITTEN: AtomicBool = AtomicBool::new(false);
/// The operand came after `--`: it is a file, not the id of an app.
static AFTER_DASHES: AtomicBool = AtomicBool::new(false);

pub fn after_dashes() -> bool {
    AFTER_DASHES.load(Ordering::Relaxed)
}

pub fn asked() -> bool {
    ASKED.load(Ordering::Relaxed)
}

#[derive(Serialize)]
struct Envelope<'a, T: Serialize> {
    panpak_json: u32,
    panpak: &'a str,
    lang: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Problem>,
}

/// An error, as a document.
#[derive(Serialize, Debug, PartialEq)]
struct Problem {
    code: String,
    class: &'static str,
    text: String,
    technical: String,
    retry: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    supported: Option<Supported>,
}

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
struct Supported {
    min: u32,
    max: u32,
}

const SUPPORTED: Supported = Supported {
    min: CONTRACT,
    max: CONTRACT,
};

/// `--json` and `--json=N` in the arguments of a command that has a document become the plain `--json` that its own reading knows. Refused: a version that this
/// panpak does not speak, a command with no document, and every option that is not in `WITH_JSON`. A `--` goes away: what follows it is a file, and a name that starts
/// with a dash is written so that it is not read as an option.
pub fn prepare(args: &mut Vec<String>) -> Result<()> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let is_json = |a: &str| a == "--json" || a.starts_with("--json=");
    let Some(at) = (2..end).find(|i| is_json(&args[*i])) else {
        return Ok(());
    };
    ASKED.store(true, Ordering::Relaxed);
    let wanted = match args[at].strip_prefix("--json=") {
        None => CONTRACT,
        Some(n) => n.parse().map_err(|_| {
            coded(
                ErrorCode::E5001,
                "--json=N: N is the version of the contract, a number",
            )
        })?,
    };
    ensure_code!(
        wanted == CONTRACT,
        ErrorCode::E5010,
        "this panpak does not speak version {wanted} of the JSON contract (it speaks {CONTRACT})"
    );
    let command = args[1].clone();
    ensure_code!(
        COMMANDS.contains(&command.as_str()),
        ErrorCode::E5011,
        "`{}` has no JSON document in this panpak",
        third_party(&command)
    );
    args[at] = "--json".to_string();
    for (i, a) in args[2..end].iter().enumerate() {
        ensure_code!(
            i + 2 == at || !a.starts_with('-') || WITH_JSON.contains(&a.as_str()),
            ErrorCode::E5012,
            "{} does not go with --json: with a front end the answers come from the person",
            third_party(a)
        );
    }
    if end < args.len() {
        args.remove(end);
        // `inspect <id> --`: nothing follows, so what came before is still an id.
        ensure_code!(
            end == args.len() || args[2..end].iter().all(|a| a == "--json"),
            ErrorCode::E5001,
            "with --json: an app id, or `--` and one file"
        );
        AFTER_DASHES.store(end < args.len(), Ordering::Relaxed);
        for a in &mut args[end..] {
            if a.starts_with('-') {
                a.insert_str(0, "./");
            }
        }
    }
    Ok(())
}

/// Writes the document of a command that did its work.
pub fn print<T: Serialize>(data: T) -> Result<()> {
    write(&Envelope {
        panpak_json: CONTRACT,
        panpak: env!("CARGO_PKG_VERSION"),
        lang: lang(),
        data: Some(data),
        error: None,
    })
}

/// Writes the document of an error. A version of the contract that is not spoken has the number 0 in front, in every version: a reader of any age can tell.
pub fn print_error(e: &anyhow::Error, generic: ErrorCode) {
    // `verify` says in its document what it found, and ends with an error for a script.
    if WRITTEN.load(Ordering::Relaxed) {
        return;
    }
    let problem = problem(e, generic);
    let _ = write(&Envelope::<()> {
        panpak_json: if problem.supported.is_some() {
            0
        } else {
            CONTRACT
        },
        panpak: env!("CARGO_PKG_VERSION"),
        lang: lang(),
        data: None,
        error: Some(problem),
    });
}

fn write<T: Serialize>(doc: &T) -> Result<()> {
    use std::io::Write;
    let text = serde_json::to_string(doc).context("write the JSON document")?;
    WRITTEN.store(true, Ordering::Relaxed);
    let mut out = std::io::stdout().lock();
    writeln!(out, "{text}").context("write to standard output")
}

fn lang() -> &'static str {
    panpak_core::i18n::current().map_or("en", |c| c.name)
}

fn problem(e: &anyhow::Error, generic: ErrorCode) -> Problem {
    let code = panpak_core::code_of(e, generic);
    let full = panpak_core::is_storage_full(e);
    let class = if full { "space" } else { class_of(code) };
    Problem {
        code: code.to_string(),
        class,
        text: own_text(&panpak_core::err_text(e)),
        technical: own_text(&panpak_core::render(e, generic)),
        retry: matches!(class, "busy" | "network" | "space"),
        supported: (code == ErrorCode::E5010).then_some(SUPPORTED),
    }
}

/// What kind of trouble a code is, for the front end to choose how to show it (an open list: docs/JSON.md).
fn class_of(code: ErrorCode) -> &'static str {
    use ErrorCode::*;
    match code {
        E5010 => "contract",
        E5011 => "not_available",
        E5001 | E5002 | E5003 | E5012 | E5000 => "usage",
        E1003 | E5004 => "not_confirmed",
        E2002 | E2008 | E2012 => "busy",
        E2004 => "not_installed",
        E0008 => "newer_panpak",
        E2009 | E2010 | E2011 | E3001 | E3002 | E3003 | E3004 => "system",
        _ => match code.as_str().as_bytes()[8] {
            b'0' => "file",
            b'1' => "trust",
            b'4' if matches!(code, E4000 | E4002) => "network",
            b'4' => "version",
            _ => "internal",
        },
    }
}

/// A text of a third party: a name, a version, a file. No control character, none that changes the direction or hides what is written, and not longer than a line
/// or two: it is shown inside sentences of Panpak.
pub fn third_party(s: &str) -> String {
    let mut out: String = s
        .chars()
        .filter(|c| !hidden(*c))
        .take(MAX_TEXT + 1)
        .collect();
    if out.chars().count() > MAX_TEXT {
        out = out.chars().take(MAX_TEXT - 1).collect();
        out.push('…');
    }
    out
}

/// A character that is not seen, or that changes how the others are.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// A text of Panpak that may hold names and paths: lines are kept, and the home of the person is written `~`. It is not cut at the length of a name: what an app
/// can do is said whole.
pub fn own_text(s: &str) -> String {
    let home = dirs::home_dir().map(|h| h.display().to_string());
    let s = match home.as_deref() {
        // Only as a whole name: `/home/ann` is not the start of `/home/anna`.
        Some(h) if h.len() > 1 => {
            let mut parts = s.split(h);
            let mut out = parts.next().unwrap_or_default().to_string();
            for p in parts {
                let longer = p.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_'));
                out.push_str(if longer { h } else { "~" });
                out.push_str(p);
            }
            out
        }
        _ => s.to_string(),
    };
    let lines: Vec<String> = s
        .split('\n')
        .map(|l| l.chars().filter(|c| !hidden(*c)).collect())
        .collect();
    let whole = lines.join("\n");
    let mut out: String = whole.chars().take(MAX_OWN_TEXT).collect();
    if out.len() < whole.len() {
        out.push('…');
    }
    out
}

#[derive(Serialize)]
struct Version {
    json: Supported,
    features: &'static [&'static str],
    /// How this panpak is updated: what a front end shows when it needs a newer one.
    how_to_update: std::borrow::Cow<'static, str>,
}

/// `panpak version --json`: the first thing a front end asks. Its form never changes, in any version of the contract: it is the one document that two programs of
/// any age must be able to read.
pub fn cmd_version() -> Result<()> {
    print(Version {
        json: SUPPORTED,
        features: COMMANDS,
        how_to_update: panpak_core::i18n::tr(panpak_core::messages::how_to_update_line()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_string).collect()
    }

    fn refused(s: &str) -> ErrorCode {
        let e = prepare(&mut args(s)).unwrap_err();
        panpak_core::code_of(&e, ErrorCode::E0000)
    }

    #[test]
    fn the_version_of_the_contract_is_taken_out_of_the_option() {
        for s in ["panpak list --json", "panpak list --json=1"] {
            let mut a = args(s);
            prepare(&mut a).unwrap();
            assert_eq!(a, args("panpak list --json"));
        }
        let mut plain = args("panpak install --yes x");
        prepare(&mut plain).unwrap();
        assert_eq!(plain, args("panpak install --yes x"));
        // A file whose name looks like the option.
        let mut file = args("panpak inspect -- --json=9");
        prepare(&mut file).unwrap();
        assert_eq!(file, args("panpak inspect -- --json=9"));
        let mut file = args("panpak inspect --json -- -x.panpak");
        prepare(&mut file).unwrap();
        assert_eq!(file, args("panpak inspect --json ./-x.panpak"));
        assert_eq!(refused("panpak list --json=2"), ErrorCode::E5010);
        assert_eq!(refused("panpak list --json=x"), ErrorCode::E5001);
        assert_eq!(refused("panpak pack --json"), ErrorCode::E5011);
    }

    #[test]
    fn no_option_answers_for_the_person() {
        for o in [
            "--yes",
            "--trust-first-key",
            "--expect-key",
            "--accept-new-permissions",
            "--allow-downgrade",
            "--force-host",
            "--despite-domain-mismatch",
            "--an-option-of-tomorrow",
            "-y",
        ] {
            assert_eq!(
                refused(&format!("panpak list --json {o}")),
                ErrorCode::E5012
            );
            assert_eq!(
                refused(&format!("panpak list {o} --json")),
                ErrorCode::E5012
            );
        }
    }

    #[test]
    fn a_text_of_a_third_party_cannot_change_the_sentence_around_it() {
        assert_eq!(third_party("Kri\u{202e}ta\n\u{1b}[2J\u{200b}"), "Krita[2J");
        assert_eq!(third_party("Büro è — 文書"), "Büro è — 文書");
        // A text of Panpak is longer than a name can be, and is not cut.
        assert_eq!(own_text(&"x".repeat(900)).len(), 900);
        assert!(own_text(&"x".repeat(9000)).ends_with("x…"));
        let long = third_party(&"x".repeat(5000));
        assert_eq!(long.chars().count(), MAX_TEXT);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn an_error_has_its_code_its_class_and_no_home() {
        let home = dirs::home_dir().unwrap().display().to_string();
        let e = coded(ErrorCode::E2002, format!("{home}/x is in use\u{202e}"));
        let p = problem(&e, ErrorCode::E2000);
        assert_eq!(
            (p.code.as_str(), p.class, p.retry),
            ("PANPAK-E2002", "busy", true)
        );
        assert_eq!(p.text, "~/x is in use");
        assert_eq!(p.supported, None);
        let p = problem(&coded(ErrorCode::E5010, "x"), ErrorCode::E2000);
        assert_eq!((p.class, p.supported), ("contract", Some(SUPPORTED)));
        // Every code has a class, and the ones of a group that is not named do not fall into another one by mistake.
        for c in ErrorCode::ALL {
            assert!(!class_of(*c).is_empty());
        }
        assert_eq!(class_of(ErrorCode::E1006), "trust");
        assert_eq!(class_of(ErrorCode::E4003), "version");
        assert_eq!(class_of(ErrorCode::E0001), "file");
    }
}
