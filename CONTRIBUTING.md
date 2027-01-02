# Contributing to `Panpak`

Read the [guiding principles](docs/PRINCIPLES.md) first: they are what a change is judged by.

## Principles (non negotiable)

- **No weakened checks**: every change must keep or strengthen the
  `THREAT-MODEL.md` guarantees. When in doubt, fail-closed.
- **One commit per goal**, clear message (what + why); never commit
  with broken tests or warnings.
- **A test that fails once and then passes is written down** in `tests/UNSTABLE.md`; if it fails again it is investigated before anything else is merged.
- **Green tests, zero warnings** (clean `cargo build/test`; `clippy`
  with no new warnings in the touched areas).
- **Spec before code** for the format: format changes require updating
  `PANPAK-FORMAT.md` + fixtures in `conformance/` (independent
  verifier + Rust cross-check).

## Workflow

1. Read `PANPAK-FORMAT.md`, `THREAT-MODEL.md`, `QUICKSTART.md`.
2. Open/edit the needed code (workspace: `panpak-core`,
   `panpak-stub`, `panpak`).
3. Add or update tests:
   - Rust unit tests where possible;
   - Landlock fork tests for new sandbox rules;
   - conformance fixtures (`conformance/gen.py` + `run.py`)
     for any format/verify change.
4. Run before committing:
   `cargo test --locked --target x86_64-unknown-linux-musl`,
   `cargo clippy --locked --all-targets --target x86_64-unknown-linux-musl -- -D warnings`
   (CI runs clippy on this target with warnings as errors),
   `python3 conformance/run.py --rust`,
   `python3 -m unittest discover -s tests/apps -p 'test_*.py'` (the app harness),
   `./scripts/check-spdx.sh` and `./scripts/repro-build.sh` (if you touch build or toolchain files; a change
   to the binaries needs new hashes in `REPRODUCIBLE-HASHES.md`, in a separate commit: when the pull request touches the code, run
   `./scripts/repro-build.sh --update` on your machine and commit the file it writes; the CI only checks it, it never writes it).
5. Update the docs touched by the change
   (`QUICKSTART.md`, `RELEASE.md`, `THREAT-MODEL.md`, etc.).

## Documents go with the change

A change that adds or changes a behavior updates, in the same pull request, the documents that speak of it: the specification (`PANPAK-FORMAT.md`), `docs/`, `THREAT-MODEL.md`, `docs/PRINCIPLES.md` when it applies, and the README if what a user or an author reads first changes. A pull request that changes a behavior without updating its documents is not finished.

In the description of the pull request, say which documents you updated, or why none needed to be. If the change affects what the website says, name the page.

A change adds its line at the top of `## Unreleased` in `CHANGELOG.md`. `.gitattributes` gives that file the `union` merge of git, so two pull requests that each add a line merge without a conflict and keep both lines (in `git merge`, `rebase` and `cherry-pick` on your machine; read the result, since a line that both changed is kept twice).

## Before you push

- **Run the checks of the CI here first, with one command: `scripts/ci-local.sh`.** It has levels, and the first line of its output says which one ran and why:
  - **no flag**: when every file changed in `BASE...HEAD` is documentation (the rule of `scripts/ci-changes.sh`, the same that the CI uses) the level is `docs`: the static checks, clippy,
    cargo-deny and gitleaks, and the double build only when `REPRODUCIBLE-HASHES.md` changed; no build and no test (the CI runs none either for such a change). Otherwise the level is `full`.
  - **`--full`**: the full run. **It is the one that must pass on the last commit before every push of a change that touches compiled code**: Rust (any `.rs`),
    a `Cargo.toml`, `Cargo.lock`, `build.rs`, `rust-toolchain.toml` or `about.toml`, the folders of the crates (`panpak`, `panpak-core`, `panpak-stub`, `panpak-icon`,
    `panpak-sandbox-helper`, `testsupport`, `fuzz`) and what they embed (`po/`, `data/`, `LICENSE-APACHE`, `LICENSE-MIT`, `NOTICE`, `THIRD-PARTY-LICENSES`, `TOOLCHAIN-LICENSES`), `.cargo/`, and what changes the
    binaries or the reproducible hashes (`scripts/zig-cc`, `scripts/zig-ar`, `scripts/zig-env.sh`, `scripts/code-epoch.sh`, `scripts/repro-build.sh`,
    `tools/requirements-zig.txt`). A change to `scripts/ci-local.sh` or `scripts/ci-changes.sh`, which classify the files, counts too: the script that
    decides does not decide on itself. So do `REPRODUCIBLE-HASHES.md` (the full run makes the double build) and `README.md` and `docs/ERRORS.md` (two cargo
    tests read them).
  - **`--round[=REF]`**: for a round of corrections after a review, between two full runs: the quick set, the debug build, `cargo test` of the crates that changed in `REF..HEAD` (default `HEAD~1`)
    and the scripts of `tests/` that changed there. It prints that it is not the full run. It is refused when the round touches a `Cargo.toml`, `Cargo.lock` or `build.rs` (in any folder), `deny.toml`, `about.toml`, `rust-toolchain.toml`, or anything under `scripts/`, `tools/`, `.github/` or `.cargo/`: use `--full`.
  - **`--quick`**: the static checks (with the test of `build.sh --no-install`, whose fake cargo writes every binary that `build.sh` checks), clippy, cargo-deny and gitleaks only (no build of the binaries; it needs the pinned Zig, as every level does, because clippy builds C with `scripts/zig-cc`). **For a change that touches no compiled code**
    (documents, Python scripts, the workflow of the CI, `bench/`, lists and configurations) it is the check before the push: its first line and its last say so.
    When a file of `BASE...HEAD` is compiled code it names that file, and when the list of changed files cannot be read for sure (a base that is not a commit
    or has no merge base with `HEAD`) it says so; in both cases it says that the check before the push is `--full`. The GitHub CI with the label `full-ci` runs on every pull request before the merge, whatever the level here.
  - The full run is the CI in one command: the DCO check, SPDX headers, large files, copies of zstd, the rules of the workflow, the test of `build.sh --no-install`, the date of `REPRODUCIBLE-HASHES.md`, formatting (`cargo fmt --check`, also in `--round` and `--quick`; it fails when rustfmt is not installed),
    clippy with `-D warnings`, cargo-deny, gitleaks, `cargo test` on musl through the runner of the CI, the scripts of `tests/` that the workflow runs, the check that curve25519-dalek is built without its AVX-512 backend (`scripts/check-dalek-backend.sh`, the condition of the exception of RUSTSEC-2026-0620 in `deny.toml`), and the double build of the reproducible hashes, under `nice` and `ionice`
    (`PANPAK_LOWRUN=<wrapper>` puts your own wrapper, for example a systemd scope with a memory cap, in front; Zig is found by `scripts/zig-env.sh`, the one place that looks for it for every script: `PANPAK_ZIG`, the venv `PANPAK_ZIG_VENV`, `zig` on `PATH`, the venvs `.venv-zig` and `target/zig-venv` (the one `build.sh` makes) at the root, then, from a git worktree, the same two venvs at the root of the main working tree, the `ziglang` wheel of `python3`, the first of the pinned version; it is checked before the first step, and when it is missing the run says where it looked and the command that makes it; it runs at most 8 jobs of cargo and 8 threads of the tests unless `CARGO_BUILD_JOBS` or `RUST_TEST_THREADS` is set). If it fails here, do not push.
  - Limits of the shorter levels. `docs` runs no test, but two tests read documents (`README.md`, the permissions table; `docs/ERRORS.md`, the table of codes): a change to either file gets the level `full`. A round tests only the crates whose folder changed (not the crates that depend on them), and prints the changed files that no step tested (a helper of `tests/` such as `isolation.py` is listed: no script runs for it); a change to `README.md` or `docs/ERRORS.md` adds `panpak-core`; a round that changes `po/`, `testsupport/` or `data/` tests every crate.
- **A test leaves nothing behind.** `scripts/ci-local.sh` runs the steps with their own `TMPDIR` (a new folder `ci.XXXXXX` in `/tmp`, or under `PANPAK_CI_TMP_BASE`; not under `$HOME`, which the view of the
  sandbox hides) and after every step lists what the step left there and what it left in `/tmp` with a name that starts with `panpak`. A leftover fails the run, unless its name is in `tests/ci-tmp-allowed.txt`
  with the reason (the list is empty on purpose: fix the test). Every Rust test binary includes `testsupport/testtmp.rs`: it gives the process its own folder (`panpak-t<pid>`), points `TMPDIR` to it and removes it when the
  process ends; `PANPAK_KEEP_TEST_TMP=1` leaves it in place, to look at a failure. A Python test that must write in `/tmp` itself removes what it wrote, in a `finally` or with `atexit`, and does not reuse the name of the variable.
- It does not repeat what needs a machine of the CI: the `private-bus` job (a systemd user session), `sway` (a headless Sway), `window` (the Panpak app in `gui/`: `cargo test` there and `tests/window.sh`, with GTK 4.14 and libadwaita 1.5 or later), the `distro` matrix, `fuzz-smoke` (nightly), the app harness, the kernel of the
  runner (a test that needs a newer Landlock than yours skips here and fails there), and a fresh checkout with no cache.
- **`REPRODUCIBLE-HASHES.md` is made after the last commit of code, and committed alone**: commit the code, run `scripts/repro-build.sh --update`, commit the file. The build date in it is the date of the last
  commit that touches the code; a code commit that comes after it, or a file made before the code was committed, fails `changes` and `repro`.
- A failure of the infrastructure (apt locked, a download that times out) is not a failure of the change: run the job again, and write it in `tests/UNSTABLE.md`; if it repeats, it is fixed there.
- One pull request at a time: the next one is opened when the one in progress is merged, or waits for review with a green CI.

## Rules for tests and builds

- A test that creates or deletes files runs in an isolated HOME inside its own work folder and uses
  `tests/isolation.py`. It never touches your real home or store.
- On your computer a script that imports `tests/isolation.py` runs inside limits of memory (6 GB), swap, processes and time (2 hours), and it is
  stopped when less than 4 GB of the computer are free (`tests/limits.py`; it needs the user's systemd). A second one is refused at once. Put `python3 tests/limits.py --` in
  front of a build or of `cargo test` for the same, and with its options in front of a script that needs others. Status 125: a limit was reached; 75: another heavy command runs,
  there is too little free memory, or the name of `--unit` is taken. When it ends, also by Ctrl-C, what it started is killed, known by the parents of each program (not what it asked the user's systemd to start); an app of Panpak that came meanwhile and is not surely of it, such as one that
  you opened, is left open and named. The app of a test never starts itself or its own launcher: each copy would start another.
- `scripts/ci-local.sh` gives the whole run a home of its own (`HOME` and the `XDG_*` folders point to an empty folder `panpak-ci-home.XXXXXX` in
  your cache folder, on disk), so a test that forgets its own home cannot reach your installation: every panpak command that changes the installation brings a newer panpak and its runtime into
  the store of its home. Cargo, rustup, your Python packages, your git settings and the cache of the double build are given to the steps by name.
  A step that makes a panpak store in that home fails the run.
- Graphical tests run on a virtual X server or a headless Sway, never on your own session. Tests of
  D-Bus use a private bus (`tests/dbus_lab.py`), never your session bus.
- **No test can reach your desktop, even by mistake.** The runners take it out of the environment: `scripts/test-runner.sh` (the `runner` of cargo, set in `.cargo/config.toml`, for every
  test binary), `tests/with_timeout.py` (the CI) and `tests/isolation.py` (imported by every script of `tests/`, so a script run by hand is covered too) remove `DISPLAY`,
  `WAYLAND_DISPLAY`, `WAYLAND_SOCKET` and `XAUTHORITY`, give `DBUS_SESSION_BUS_ADDRESS` an address that leads nowhere (or the canary of the CI) and `XDG_RUNTIME_DIR` a folder of the test's own.
  A test that needs a display, a bus or a runtime folder makes its own (Xvfb, headless Sway, `tests/dbus_lab.py`) and puts it in the environment it hands to the program. A test of a window runs
  with the window tool stand-in (`PANPAK_TEST_TOOLS_DIR`, debug builds only), never with the real `zenity` or `kdialog`. `tests_run_without_the_desktop_of_the_person` fails when the runner did not run.
- A test ends the processes it started by their process id, never by name.
- A test passes in any language of the environment. A unit test of `panpak-core` that checks an English sentence of the program
  gets it with `crate::i18n::in_english` (English on the test's own thread). The CI and `scripts/ci-local.sh` do not set a language,
  so the tests run in the language of whoever runs them.
- Builds of programs from source (`panpak build`, `tests/apps/run.py`) are heavy: run one at a time, and
  give the run its limits (`python3 tests/limits.py --memory 10240 --swap 6144 --seconds 36000 -- ...`). See `docs/APP-HARNESS.md`.
- Test data is made for the repository and declared in `docs/TEST-DATA.md`. Do not add files of third
  parties, secrets, personal paths or user names.
- Do not publish packages made with this code: there is no registry yet (see the status in `README.md`).

## Style

- Rust code is formatted with `cargo fmt` (the defaults of rustfmt, no `rustfmt.toml`), on the workspace and on `fuzz/`:
  `cargo fmt --all && cargo fmt --all --manifest-path fuzz/Cargo.toml`. Install it for the toolchain of `rust-toolchain.toml` with
  `rustup component add rustfmt`. The CI (job `clippy`) and `scripts/ci-local.sh` fail on code that is not formatted.
- The commit that formatted the whole code once is listed in `.git-blame-ignore-revs`. To make `git blame` skip it:
  `git config blame.ignoreRevsFile .git-blame-ignore-revs`.
- Clear error messages, in English like the rest of the project,
  telling what to do (`reinstall`, `update`, `use --flag`).
- Never silent fallbacks: every degradation requires explicit consent
  or a hard error.
- No new dependencies without a reason documented in the commit.

## License of contributions

The code is licensed under `MIT OR Apache-2.0` and the documentation under
CC BY 4.0 (see `README.md`). By contributing you agree that your contribution
is provided under those licenses. Every new source file must start with the
SPDX header (`// SPDX-License-Identifier: MIT OR Apache-2.0`, or `#` for
Python, shell, YAML and TOML); `./scripts/check-spdx.sh --fix` adds it.

## Developer Certificate of Origin (DCO)

Every commit MUST carry a `Signed-off-by` line with the name you are known by
in the project (a legal name is not required) and an email address you can be
reached at:

```
Signed-off-by: Jane Developer <jane@example.org>
```

Add it with `git commit -s`. The line certifies the Developer Certificate of
Origin, version 1.1:

> By making a contribution to this project, I certify that:
>
> (a) The contribution was created in whole or in part by me and I have the
> right to submit it under the open source license indicated in the file; or
>
> (b) The contribution is based upon previous work that, to the best of my
> knowledge, is covered under an appropriate open source license and I have
> the right under that license to submit that work with modifications,
> whether created in whole or in part by me, under the same open source
> license (unless I am permitted to submit under a different license), as
> indicated in the file; or
>
> (c) The contribution was provided directly to me by some other person who
> certified (a), (b) or (c) and I have not modified it.
>
> (d) I understand and agree that this project and the contribution are
> public and that a record of the contribution (including all personal
> information I submit with it, including my sign-off) is maintained
> indefinitely and may be redistributed consistent with this project or the
> open source license(s) involved.

CI checks the sign-off on every commit of a pull request
(`scripts/check-dco.sh`). Commits authored by Dependabot are exempt from the
sign-off. To fix missing sign-offs:
`git rebase --signoff <base>` and force-push your branch.

## Name and trademark

The code is free; the name "Panpak" is covered by `TRADEMARKS.md`. Do not
use it for modified forks or products in a way that suggests endorsement.
