// SPDX-License-Identifier: MIT OR Apache-2.0
//! The one way for a test to end early because it cannot run here (`#[path = "..."] mod skip;`). `cargo test` hides what a passing test prints, so a test that
//! just returns looks like one that ran. In the CI (`PANPAK_CI=1`) a skip therefore fails, unless `tests/allowed-skips.txt` names it with its reason; then it is
//! written to the file `PANPAK_SKIP_LOG`, which `tests/check_skips.py` compares with that list at the end of the job.
#![allow(dead_code)]
use std::io::Write as _;

const LIST: &str = include_str!("../tests/allowed-skips.txt");

/// Whether `list` names the skip `name` (in any job: `tests/check_skips.py` looks at the job).
pub fn allowed(list: &str, name: &str) -> bool {
    list.lines()
        .filter(|l| !l.starts_with('#'))
        .any(|l| l.split(" | ").nth(1).is_some_and(|n| n.trim() == name))
}

/// `skip` for a helper that many tests call: the name is the one of the test that runs.
pub fn here(reason: &str) -> bool {
    // With one test thread the test runs in the main thread, and `testutil::alone` gives its name as an argument.
    let thread = std::thread::current();
    let args: Vec<String> = std::env::args().collect();
    let name = match thread.name() {
        Some(n) if n != "main" => n.to_string(),
        _ => args
            .iter()
            .position(|a| a == "--exact")
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_else(|| "a test whose name is not known".to_string()),
    };
    skip(name.rsplit("::").next().unwrap_or(&name), reason)
}

/// The test `name` cannot run here, because of `reason`. The caller returns; the answer is always false, for `usable() || skip(..)`.
pub fn skip(name: &str, reason: &str) -> bool {
    if std::env::var_os("PANPAK_CI").is_some_and(|v| v == "1") {
        assert!(
            allowed(LIST, name),
            "{name} cannot run here, and tests/allowed-skips.txt does not name it: {reason}"
        );
        // The test may run in a child process whose output is not shown: the CI reads this file.
        if let Some(path) = std::env::var_os("PANPAK_SKIP_LOG") {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut f| writeln!(f, "{name}"))
                .expect("write PANPAK_SKIP_LOG");
        }
    }
    eprintln!("skipped: {name}: {reason}");
    false
}
