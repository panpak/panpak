// SPDX-License-Identifier: MIT OR Apache-2.0
//! The step of the dialog of the system permission that runs as root (PANPAK-FORMAT.md §9.10, THREAT-MODEL.md KL-42): it installs the
//! sandbox helper and its AppArmor profiles, gives the person's account an entry in the ACL of the folder and of the file, and loads the
//! profiles, after one password.
//!
//! `pkexec` is taken by the one search of the programs of the system (`hostprog`, THREAT-MODEL.md §2.7); `/bin/sh` passes the same checks
//! at its fixed path and is run by that name, the one that the password window of the system shows.
//!
//! One password covers every step because `pkexec` runs one program, `/bin/sh`, with a script of fixed text: only programs of the system run
//! as root (`mktemp`, `head`, `sha256sum`, `install`, `chown`, `stat`, `getfacl`, `setfacl`, `mv`, `rm`, `apparmor_parser`), never a program
//! of Panpak. Where the sandbox helper and its profile file are already there (the system package, or an earlier "Allow"), the script only
//! gives the entry and loads the profiles from the file that is there: the files of the user's account are not used. Otherwise the two
//! files reach the script on its standard input, and root writes them into a folder of its own made with `mktemp -d`: root never opens a
//! path of the user's account, so a link or a file that is not regular cannot be given to it. The account that gets the entry is the one
//! that `pkexec` names in `PKEXEC_UID`, not a value of the caller. The script checks the length and the hash of what it read; both come
//! from this program, which runs as the user, so the check only finds a damaged copy (KL-42). Each ACL is set in one call, with the mask
//! `--x` and no right for the group and the other accounts, the folder first, so no other account can change it during the next steps: a step
//! that fails leaves every entry at `--x` at most, and the state not usable.

use anyhow::{bail, Context, Result};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The folder of the sandbox helper, the folder of the programs of Panpak that root installs (`hostprog`); the file is
/// [`panpak_core::SANDBOX_HELPER`] in it.
const HELPER_DIR: &str = panpak_core::hostprog::PANPAK_PROGRAMS_DIR;
/// Where the profile file goes.
const PROFILE_FILE: &str = "/etc/apparmor.d/panpak-sandbox-helper";
/// The text of the three profiles, the same file as `data/apparmor/` (decision 0010).
pub const PROFILES: &str = include_str!("../../data/apparmor/panpak-sandbox-helper");
/// The shell of the step as root: checked as every program of the system, run by this name.
const SH: &str = "/bin/sh";

/// The sandbox helper that comes with this program: the file `panpak-sandbox-helper` in the folder of the running `panpak` (the release
/// tarball and `target/<triple>/release` hold both, and the copy of `panpak` in the store gets it beside it).
pub fn helper_source() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?.canonicalize().ok()?;
    let p = me.with_file_name(panpak_core::SANDBOX_HELPER_FILE);
    std::fs::symlink_metadata(&p)
        .is_ok_and(|m| m.file_type().is_file())
        .then_some(p)
}

/// The script that `pkexec` runs with `/bin/sh`. Its only values are two lengths and two hashes; the paths are fixed.
fn script(helper: &[u8], profiles: &[u8]) -> String {
    use sha2::Digest;
    let hs = panpak_core::hex(&sha2::Sha256::digest(helper));
    let ps = panpak_core::hex(&sha2::Sha256::digest(profiles));
    let (hl, pl) = (helper.len(), profiles.len());
    let file = panpak_core::SANDBOX_HELPER;
    format!(
        r#"set -eu
umask 022
PATH=/usr/sbin:/usr/bin:/sbin:/bin
u="${{PKEXEC_UID:-}}"
case "$u" in ''|*[!0-9]*) echo "panpak: no account number from pkexec" >&2; exit 1;; esac
for p in mktemp head sha256sum install chown stat getfacl setfacl mv rm apparmor_parser; do
  command -v "$p" > /dev/null 2>&1 || {{ echo "panpak: $p is not installed" >&2; exit 1; }}
done
d={HELPER_DIR}
f={file}
p={PROFILE_FILE}
acl="u::rwx,g::-,o::-,m::x,u:$u:x"
if [ -L "$d" ] || {{ [ -e "$d" ] && [ ! -d "$d" ]; }}; then echo "panpak: $d is not a folder" >&2; exit 1; fi
root_file() {{ [ ! -L "$1" ] && [ -f "$1" ] && [ "$(stat -c %u "$1")" = 0 ]; }}
if [ -d "$d" ] && [ "$(stat -c %u "$d")" = 0 ]; then
  setfacl -m "$acl" "$d"
fi
if [ -d "$d" ] && [ "$(stat -c %u "$d")" = 0 ] && root_file "$f" && root_file "$p"; then
  setfacl -P -m "$acl" "$f"
  apparmor_parser -r "$p"
  exit 0
fi
[ {hl} -gt 0 ] || {{ echo "panpak: the sandbox helper does not come with this panpak" >&2; exit 1; }}
t=$(mktemp -d -p /tmp)
trap 'rm -rf -- "$t"' EXIT
head -c {hl} > "$t/helper"
head -c {pl} > "$t/profiles"
printf '%s  %s\n' {hs} "$t/helper" {ps} "$t/profiles" | sha256sum -c --quiet --strict
[ -d "$d" ] || install -d -o root -g root -m 0700 "$d"
chown root:root "$d"
setfacl -m "$acl" "$d"
rm -f -- "$d/.sandbox-helper.new"
install -o root -g root -m 0700 "$t/helper" "$d/.sandbox-helper.new"
getfacl -n -p --access "$d" > "$t/acl"
setfacl --set-file="$t/acl" "$d/.sandbox-helper.new"
setfacl -m "$acl" "$d/.sandbox-helper.new"
mv -f -T -- "$d/.sandbox-helper.new" "$f"
install -o root -g root -m 0644 "$t/profiles" "$p"
apparmor_parser -r "$p"
"#
    )
}

/// Runs the step: one password request of the system. `helper` is the sandbox helper that comes with this panpak; without it the step only
/// gives the entry where the files are already there. `Ok` when the files are in place and the profiles loaded; the error says why not
/// (the password was not given, or a step failed, with its message on the terminal).
pub fn run(helper: Option<&Path>) -> Result<()> {
    // A build for the tests that is given fake programs never reaches the real password window.
    let Some(pkexec) = panpak_core::hostprog::find_only_fake_when_set("pkexec") else {
        bail!("{}", panpak_core::hostprog::not_found("pkexec"));
    };
    if panpak_core::hostprog::at_fixed_path(Path::new(SH)).is_none() {
        bail!("cannot run {SH}: it is missing, or it is not a program that only root can change");
    }
    run_with(&pkexec, helper)
}

/// [`run`] with the program that asks for the password given.
fn run_with(pkexec: &Path, helper: Option<&Path>) -> Result<()> {
    let bytes = match helper {
        Some(h) => {
            if !std::fs::symlink_metadata(h)?.file_type().is_file() {
                bail!("{} is not a regular file", h.display());
            }
            std::fs::read(h).with_context(|| format!("read {}", h.display()))?
        }
        None => Vec::new(),
    };
    let mut child = Command::new(pkexec)
        .arg(SH)
        .arg("-c")
        .arg(script(&bytes, PROFILES.as_bytes()))
        .stdin(Stdio::piped())
        .spawn()
        .with_context(|| format!("start {}", pkexec.display()))?;
    // A cancelled password ends pkexec before it reads: the write then fails, and the status says why.
    if let Some(mut input) = child.stdin.take() {
        let _ = input
            .write_all(&bytes)
            .and_then(|()| input.write_all(PROFILES.as_bytes()));
    }
    let status = child.wait()?;
    match status.code() {
        Some(0) => Ok(()),
        Some(126) => bail!("the password was not given"),
        Some(127) => {
            bail!("the system did not authorize the step, or a program of the system is missing")
        }
        Some(n) => bail!("the step as root failed (status {n})"),
        None => bail!("the step as root was stopped"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_step_has_fixed_paths_and_reads_the_files_from_its_input() {
        let s = script(b"helper bytes", b"profile text\n");
        // The values: the lengths and the hashes, nothing else that comes from the caller.
        assert!(s.contains("head -c 12 > \"$t/helper\""));
        assert!(s.contains("head -c 13 > \"$t/profiles\""));
        use sha2::Digest;
        assert!(s.contains(&panpak_core::hex(&sha2::Sha256::digest(b"helper bytes"))));
        // The account is the one of pkexec, the folder and the file get the entry, the file gets the folder's ACL first.
        assert!(s.contains("u=\"${PKEXEC_UID:-}\""));
        assert!(s.contains("acl=\"u::rwx,g::-,o::-,m::x,u:$u:x\""));
        let entry_new = "setfacl -m \"$acl\" \"$d/.sandbox-helper.new\"";
        assert!(s.contains(entry_new));
        assert!(s.find("--set-file").unwrap() < s.find(entry_new).unwrap());
        assert!(s.contains("getfacl -n -p --access"));
        assert!(s.contains("f=/usr/libexec/panpak/sandbox-helper"));
        assert!(s.contains("mv -f -T -- \"$d/.sandbox-helper.new\" \"$f\""));
        assert!(s.contains("p=/etc/apparmor.d/panpak-sandbox-helper"));
        assert!(s.contains("-m 0700 \"$t/helper\""));
        // No chmod: it would set the mask to nothing before the entries are given again.
        assert!(!s.contains("chmod"));
        // Where the files are there: only the entry and the profiles of the file that is there, before the input is read.
        let only_entry = s.find("  exit 0").unwrap();
        assert!(only_entry < s.find("head -c").unwrap());
        assert!(s[..only_entry].contains("apparmor_parser -r \"$p\""));
        // No path of the user's account and no program of Panpak.
        assert!(!s.contains("/home") && !s.contains("panpak-stub") && !s.contains(".local"));
        assert_eq!(
            Path::new(panpak_core::SANDBOX_HELPER).parent(),
            Some(Path::new(HELPER_DIR))
        );
    }

    #[test]
    fn the_root_step_splits_its_input_and_refuses_a_damaged_copy() {
        // The part of the script up to the check, run as this account: two files cut from one input at their lengths, and a check that
        // fails when the input is not what the lengths and the hashes say.
        let run = |input: &[u8], helper: &[u8], profiles: &[u8]| {
            let full = script(helper, profiles);
            // From the folder of root of the step on: the case of the files already there is not this one.
            let full = &full[full.find("t=$(mktemp").unwrap()..];
            let part: String = full
                .lines()
                .take_while(|l| !l.starts_with("[ -d \"$d\" ]"))
                .map(|l| format!("{l}\n"))
                .collect();
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("panpak-root-step-{n}"));
            std::fs::create_dir_all(&dir).unwrap();
            let mut c = Command::new(SH)
                .arg("-c")
                .arg(format!(
                    "set -eu\n{part}cp \"$t/helper\" \"$t/profiles\" {}",
                    dir.display()
                ))
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(input).unwrap();
            let ok = c.wait().unwrap().success();
            let read = |n: &str| std::fs::read(dir.join(n)).unwrap_or_default();
            (ok, read("helper"), read("profiles"))
        };
        let (h, p) = (vec![7u8; 100_000], b"profile\n".to_vec());
        let whole = [h.clone(), p.clone()].concat();
        assert_eq!(run(&whole, &h, &p), (true, h.clone(), p.clone()));
        let mut bad = whole.clone();
        bad[5] = 8;
        assert!(!run(&bad, &h, &p).0);
        assert!(!run(&whole[..whole.len() - 1], &h, &p).0);
    }

    #[test]
    fn the_program_that_asks_for_the_password_runs_the_shell_by_its_name_with_the_script() {
        // `env` stands for pkexec: it runs `/bin/sh -c <script>` as this account, without `PKEXEC_UID`, and the script stops at its first
        // check with status 1, before any step.
        let e = run_with(Path::new("/usr/bin/env"), None).unwrap_err();
        assert_eq!(e.to_string(), "the step as root failed (status 1)");
        let e = run_with(Path::new("/nonexistent/pkexec"), None).unwrap_err();
        assert_eq!(e.to_string(), "start /nonexistent/pkexec");
    }
}
