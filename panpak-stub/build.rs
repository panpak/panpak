// SPDX-License-Identifier: MIT OR Apache-2.0
// Sets `PANPAK_BUILD_VERSION`, `<version> <date of this build's code>` (the date left out when it is not known), the form in which `panpak` reports its own
// (`--version`, `--build-epoch`). The date follows the rule of panpak/build.rs: `SOURCE_DATE_EPOCH` when it is set, else what `scripts/code-epoch.sh` says,
// else nothing. `panpak-stub --build-version` prints it, so that `panpak build` run from the copy of panpak in the store (or with a `panpak-stub` that leads into it) can tell whether the runtime
// installed beside it comes from the same build.
use std::{env, path::PathBuf, process::Command};

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("..");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    println!("cargo:rerun-if-changed=../scripts/code-epoch.sh");
    // Every commit appends a line here; without it a change in panpak-core alone would not run this script again.
    if root.join(".git/logs/HEAD").exists() {
        println!("cargo:rerun-if-changed=../.git/logs/HEAD");
    }
    println!("cargo:rerun-if-changed=build.rs");
    let epoch = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .or_else(|| {
            let o = Command::new("sh")
                .arg(root.join("scripts/code-epoch.sh"))
                .output()
                .ok()?;
            let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
            (o.status.success() && t.bytes().all(|b| b.is_ascii_digit())).then_some(t)
        })
        .unwrap_or_default();
    // panpak compares it with its own `CARGO_PKG_VERSION`: the two crates carry one version (a test of panpak/tests/build_cli.rs checks it).
    let version = format!(
        "{} {epoch}",
        env::var("CARGO_PKG_VERSION").unwrap_or_default()
    );
    println!("cargo:rustc-env=PANPAK_BUILD_VERSION={}", version.trim());
}
