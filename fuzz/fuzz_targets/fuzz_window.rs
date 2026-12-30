#![no_main]
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A line of the window of Panpak (PANPAK-FORMAT.md 9.11), which is taken for hostile: what goes through is a command of the closed list, with no option, path or address of its own.
use libfuzzer_sys::fuzz_target;
use panpak_core::window::Request;

fuzz_target!(|data: &[u8]| {
    let Some(r) = Request::parse(data) else {
        return;
    };
    if let Some(args) = r.args() {
        assert!(args[1] == "--json" || args[1] == format!("--json={}", r.contract));
        for a in &args[2..] {
            assert!(
                !a.starts_with('-') && !a.contains(['/', ' ', '\n', '\0']),
                "{a}"
            );
        }
    }
    if let Some(address) = r.address() {
        assert!(address.starts_with("https://panpak.org/"));
    }
});
