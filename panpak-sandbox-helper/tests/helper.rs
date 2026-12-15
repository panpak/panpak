// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sandbox helper as a program, and the file of its AppArmor profiles.
use std::path::Path;
use std::process::Command;

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// The profiles file without its leading comment lines.
fn profiles() -> String {
    let text = std::fs::read_to_string(repo().join("data/apparmor/panpak-sandbox-helper")).unwrap();
    text.lines()
        .skip_while(|l| l.starts_with("# ") || l.is_empty())
        .map(|l| format!("{l}\n"))
        .collect()
}

/// A skip is refused where the CI runs (`PANPAK_CI=1`), as in the other crates.
fn skip(reason: &str) {
    assert!(
        std::env::var_os("PANPAK_CI").is_none_or(|v| v != "1"),
        "cannot run here and PANPAK_CI=1 forbids a skip: {reason}"
    );
    eprintln!("skipped: {reason}");
}

#[test]
fn run_from_another_path_it_refuses_and_runs_nothing() {
    let out = Command::new(env!("CARGO_BIN_EXE_panpak-sandbox-helper"))
        .args(["--version"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.starts_with("panpak sandbox-helper: not at its place: it runs from ")
            && err.contains("only /usr/libexec/panpak/sandbox-helper has the AppArmor profile"),
        "{err}"
    );
    assert!(out.stdout.is_empty(), "bwrap ran");
}

#[test]
fn the_profiles_file_is_the_text_of_decision_0010() {
    let decision = std::fs::read_to_string(
        repo().join("docs/decisions/0010-chromium-keeps-its-own-sandbox-in-the-view.md"),
    )
    .unwrap();
    let start = decision
        .find("```\nabi <abi/4.0>,\n")
        .expect("the block of the profiles")
        + 4;
    let end = start + decision[start..].find("```\n").unwrap();
    assert_eq!(profiles(), decision[start..end]);
}

#[test]
fn the_profiles_have_whole_labels_and_no_mount_rule_in_the_inner_profile() {
    let p = profiles();
    for name in ["panpak-sandbox-helper", "panpak-bwrap", "panpak-inner"] {
        assert_eq!(
            p.matches(&format!("\nprofile {name} ")).count(),
            1,
            "{name}"
        );
    }
    assert!(p.contains("profile panpak-sandbox-helper /usr/libexec/panpak/sandbox-helper "));
    // Every rule that executes a program changes to a whole label of Panpak: a rule without a target, or with a target that begins with `&`,
    // would take or stack on the profile that the system attaches to the path (decision 0010).
    let exec_modes = [
        "px", "Px", "pix", "Pix", "cx", "Cx", "cix", "Cix", "ux", "Ux", "pux", "Pux", "ix",
    ];
    let mut exec_rules = 0;
    for l in p.lines() {
        let words: Vec<&str> = l.split_whitespace().collect();
        if !words.iter().any(|w| exec_modes.contains(w)) {
            continue;
        }
        exec_rules += 1;
        let target = l.split("->").nth(1).map(str::trim).unwrap_or("");
        assert!(target.starts_with("panpak-sandbox-helper//&panpak-"), "{l}");
    }
    assert_eq!(exec_rules, 4);
    // No `deny mount` (parser 4.0.1 lets every mount through with it), however it is spaced.
    for l in p.lines() {
        let words: Vec<&str> = l.split_whitespace().collect();
        assert!(
            !words
                .windows(2)
                .any(|w| w[0] == "deny" && w[1].starts_with("mount")),
            "{l}"
        );
    }
    // The profile of the app: no mount rule at all, and exactly two capabilities (THREAT-MODEL.md, KL-41: `net_admin` and the rest refused).
    let inner = &p[p.find("\nprofile panpak-inner ").unwrap()..];
    assert!(
        !inner.contains("mount") && !inner.contains("pivot_root"),
        "{inner}"
    );
    let caps: Vec<&str> = inner
        .lines()
        .map(str::trim)
        .filter(|l| l.contains("capability"))
        .collect();
    assert_eq!(
        caps,
        [
            "allow capability sys_admin,",
            "allow capability sys_chroot,",
            "deny capability sys_ptrace,"
        ]
    );
}

#[test]
fn apparmor_parser_accepts_the_profiles() {
    let parser = ["/usr/sbin/apparmor_parser", "/sbin/apparmor_parser"]
        .into_iter()
        .find(|p| Path::new(p).exists());
    let Some(parser) = parser else {
        return skip("no apparmor_parser");
    };
    if !Path::new("/etc/apparmor.d/abi/4.0").exists() {
        return skip("no /etc/apparmor.d/abi/4.0");
    }
    // Parse and compile only (-Q: nothing is loaded into the kernel; -K: no cache is written).
    let out = Command::new(parser)
        .args(["-Q", "-K"])
        .arg(repo().join("data/apparmor/panpak-sandbox-helper"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
