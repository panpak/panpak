// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the window of Panpak may ask from inside the view, and how it is written (PANPAK-FORMAT.md §9.11). Two processes read a request with this code: one with no rights, which
//! reads what the window sends, and the runtime, which reads it again and runs `panpak`. The window is taken for hostile: it shows the names and the pictures of other packages.
//!
//! A request is one line of words with one space between them: `<contract> <number> <operation> [<app id>] [<offer>]`. The number is chosen by the window: every line of the answer
//! starts with it. Never a path, an option, an address or a text.

/// The longest line.
pub const MAX_LINE: usize = 4096;

/// The variable that tells the window what it has: the number of its descriptor, `OLD`, `OLD_BY_HAND` or `COPY`.
pub const ENV: &str = "PANPAK_WINDOW";
/// Set to 3 when that descriptor is the lock of a start that the window asked for: from the runtime to `panpak start`, and from it to the stub.
pub const START_LOCK: &str = "PANPAK_START_LOCK";

/// Whether this process got that lock. `panpak start` and the stub ask here, and with any other value both leave descriptor 3 behind and take the variable away.
pub fn start_lock_given() -> bool {
    std::env::var_os(START_LOCK).is_some_and(|v| v == "3")
}

/// No channel: the app is in protected mode, which ends with a newer Panpak.
pub const OLD: &str = "old";
/// The same, where the person turned the automatic updates off: nothing looks for that Panpak.
pub const OLD_BY_HAND: &str = "old-by-hand";
/// No channel: this start is not of the installed window of this Panpak.
pub const COPY: &str = "copy";

/// Before the number of the descriptor, in the window that asks a question: the other end is `panpak`, not the channel of the main window.
pub const QUESTION: &str = "question:";

/// The pages that the window can open in the browser. It names one: an address of its own could carry out the list of the apps.
const LINKS: &[(&str, &str)] = &[("update", "https://panpak.org/update")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Nothing,
    App,
    MaybeApp,
    AppAndOffer,
    Link,
}

/// Everything that goes through: a list of what is allowed, so a command that is added to `panpak` is not in it.
const ASKS: &[(&str, Takes)] = &[
    ("version", Takes::Nothing),
    ("list", Takes::Nothing),
    ("inspect", Takes::App),
    ("sizes", Takes::App),
    ("icon", Takes::App),
    ("protected", Takes::MaybeApp),
    ("start", Takes::App),
    // Looks for a new version of one app and downloads it; it never puts it in place.
    ("check", Takes::App),
    // Stops the `check` that this window asked for.
    ("cancel", Takes::Nothing),
    ("update", Takes::AppAndOffer),
    // Asks the person, in a window of its own, whether an app goes. The answer is not given here.
    ("remove", Takes::App),
    // Opens the folder of the files that stayed when an app was removed. `panpak` finds it, and the window does not learn where it is.
    ("show-documents", Takes::App),
    ("link", Takes::Link),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub contract: u32,
    pub number: u32,
    pub ask: &'static str,
    /// An app id, or the name of a link.
    pub what: Option<String>,
    pub offer: Option<String>,
}

fn number(word: &str) -> Option<u32> {
    let plain = !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
    word.parse().ok().filter(|_| plain)
}

impl Request {
    /// Reads a line without its end. `None`: it is not a request that may go through.
    pub fn parse(line: &[u8]) -> Option<Request> {
        let line = std::str::from_utf8(line)
            .ok()
            .filter(|l| l.len() <= MAX_LINE)?;
        let words: Vec<&str> = line.splitn(6, ' ').collect();
        let (contract, number, ask) = match words[..] {
            [c, n, ask, ..] => (number(c)?, number(n)?, ask),
            _ => return None,
        };
        let (ask, takes) = *ASKS.iter().find(|(name, _)| *name == ask)?;
        let app = |id: &str| crate::validate_app_id(id).is_ok();
        let (what, offer) = match (takes, &words[3..]) {
            (Takes::Nothing | Takes::MaybeApp, []) => (None, None),
            (Takes::App | Takes::MaybeApp, [id]) if app(id) => (Some(*id), None),
            (Takes::AppAndOffer, [id, offer])
                if app(id)
                    && (1..=200).contains(&offer.len())
                    && offer.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') =>
            {
                (Some(*id), Some(*offer))
            }
            (Takes::Link, [name]) if LINKS.iter().any(|l| l.0 == *name) => (Some(*name), None),
            _ => return None,
        };
        // The window does not open itself: a second one would have limits of its own to try.
        // And it does not take itself away.
        if matches!(ask, "start" | "remove") && what == Some(crate::panpakapp::ID) {
            return None;
        }
        Some(Request {
            contract,
            number,
            ask,
            what: what.map(str::to_string),
            offer: offer.map(str::to_string),
        })
    }

    /// The arguments of `panpak`, each apart. None for what the runtime does by itself: a `link`, a `cancel`.
    pub fn args(&self) -> Option<Vec<String>> {
        let json = match self.ask {
            "link" | "cancel" => return None,
            // The one document whose form never changes: it says which versions there are.
            "version" => "--json".to_string(),
            _ => format!("--json={}", self.contract),
        };
        // Never `panpak remove`, which does not ask.
        let command = if self.ask == "remove" {
            "ask-remove"
        } else {
            self.ask
        };
        let words = [self.what.clone(), self.offer.clone()];
        Some(
            [command.to_string(), json]
                .into_iter()
                .chain(words.into_iter().flatten())
                .collect(),
        )
    }

    /// The address of a `link`.
    pub fn address(&self) -> Option<&'static str> {
        let link = LINKS.iter().find(|l| Some(l.0) == self.what.as_deref());
        link.filter(|_| self.ask == "link").map(|l| l.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Option<Vec<String>> {
        Request::parse(line.as_bytes())?.args()
    }

    #[test]
    fn what_goes_through_becomes_a_command_with_its_arguments_apart() {
        for (line, command) in [
            ("1 7 version", "version --json"),
            ("1 7 list", "list --json=1"),
            (
                "2 7 inspect org.example.app",
                "inspect --json=2 org.example.app",
            ),
            (
                "1 7 sizes org.example.app",
                "sizes --json=1 org.example.app",
            ),
            ("1 7 icon org.example.app", "icon --json=1 org.example.app"),
            ("1 7 protected", "protected --json=1"),
            (
                "1 7 remove org.example.app",
                "ask-remove --json=1 org.example.app",
            ),
            (
                "1 7 show-documents org.example.app",
                "show-documents --json=1 org.example.app",
            ),
            (
                "1 7 protected org.example.app",
                "protected --json=1 org.example.app",
            ),
            (
                "1 7 start org.example.app",
                "start --json=1 org.example.app",
            ),
            (
                "1 7 check org.example.app",
                "check --json=1 org.example.app",
            ),
            (
                "1 7 update org.example.app 0a:1b",
                "update --json=1 org.example.app 0a:1b",
            ),
            (
                "1 7 update org.panpak.Panpak 0a:1b",
                "update --json=1 org.panpak.Panpak 0a:1b",
            ),
        ] {
            assert_eq!(args(line).unwrap().join(" "), command);
            assert_eq!(Request::parse(line.as_bytes()).unwrap().number, 7);
        }
        let link = Request::parse(b"1 7 link update").unwrap();
        assert_eq!(link.address(), Some("https://panpak.org/update"));
        assert!(link.args().is_none());
        let cancel = Request::parse(b"1 7 cancel").unwrap();
        assert!(cancel.args().is_none() && cancel.address().is_none());
    }

    #[test]
    fn nothing_else_goes_through() {
        let long = format!("1 7 inspect org.{}", "a".repeat(MAX_LINE));
        for line in [
            "",
            " ",
            "list",
            "1 list",
            "1 7",
            "1 7 ",
            "1  7 list",
            "+1 7 list",
            "1 -7 list",
            "1 99999999999 list",
            "1 7 LIST",
            "1 7 list ",
            "1 7 list org.example.app",
            "1 7 check",
            "1 7 check org.example.app 0a:1b",
            "1 7 cancel org.example.app",
            // A removal is only asked for: with no other word, and never of the window itself.
            "1 7 remove",
            "1 7 remove org.panpak.Panpak",
            "1 7 remove org.example.app --purge-data",
            "1 7 remove org.example.app 0a:1b",
            "1 7 ask-remove org.example.app",
            "1 7 show-documents",
            "1 7 show-documents /etc",
            "1 7 show-documents org.example.app /etc",
            // Commands of panpak that are not for the window, or not yet.
            "1 7 rollback org.example.app",
            "1 7 verify org.example.app",
            "1 7 doctor",
            "1 7 install org.example.app",
            "1 7 allow org.example.app",
            // An option, a path, an address, a second line.
            "1 7 inspect --yes",
            "1 7 inspect --",
            "1 7 inspect -- /etc/passwd",
            "1 7 inspect /etc/passwd",
            "1 7 inspect ../org.example.app",
            "1 7 inspect org.example.app --yes",
            "1 7 list\n1 8 list",
            "1 7 inspect org.example.app\n",
            "1 7 link https://example.org/",
            "1 7 link",
            // Without the offer that the person saw, or with one that is none.
            "1 7 update org.example.app",
            "1 7 update org.example.app ",
            "1 7 update org.example.app --yes",
            "1 7 update org.example.app 0a:1b --yes",
            "1 7 start",
            "1 7 start org.panpak.Panpak",
            &long,
        ] {
            assert_eq!(Request::parse(line.as_bytes()), None, "{line:?}");
        }
        assert_eq!(Request::parse(b"1 7 list\0"), None);
        assert_eq!(Request::parse(b"1 7 inspect org.\xff"), None);
    }
}
