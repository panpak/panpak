<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# The CI in three levels

The workflow is `.github/workflows/ci.yml`; the weekly app harness is `.github/workflows/apps-harness.yml`. The decision of who runs when is made by the
`changes` job (`scripts/ci-changes.sh`) and checked at the end by the `gate` job (`scripts/ci-gate.sh`), which is the one to require in the branch rules.

## Levels

| Level | When | Jobs | Wall time |
|---|---|---|---|
| Fast | every pull request that changes more than documentation (`*.md`, `docs/**`) | changes, DCO, secrets, licenses, clippy, build-test (with `tests/app_dirs.py`, 5 s), private-bus, sway, window; repro too when `REPRODUCIBLE-HASHES.md` changes; floor when the change touches what the floor check reads; `changes` also checks, with no build, that a change of code carries the build date of its last code commit in `REPRODUCIBLE-HASHES.md` (`scripts/check-repro-date.sh`) | about 4 minutes |
| Full | every push to main, a manual run, the weekly run, a pull request with the label `full-ci` | the fast level, `tests/view.py` (the isolated view end to end, 2.5 minutes, a step of build-test), and fuzz-smoke (26 targets, 30 s each), repro (two builds, same bytes), distro (the runtime in four containers), floor | about 4 minutes (the jobs run in parallel), 32 job-minutes |
| Weekly | Monday 03:17 UTC | the full level with 300 s for each fuzz target; the workflow apps-harness builds and starts Text Editor | |

Why the split: a pull request used 63 job-minutes on a cold cache and 34 on a warm one, and 18 of them were fuzz jobs that run the same corpus on code that mostly
did not change. The fast level is 8 job-minutes. A push to main runs the full level, so main always has the fuzz, the reproducibility and the distro check, and it saves the caches that a
new pull request can restore (before, main ran only the light jobs, and the two pull requests that started cold took 8 minutes against 4 when warm; the effect of the change on a
new pull request is to be checked on the next one). When a pull
request is ready, put the label `full-ci` on it and wait for the gate: that is the check before the merge.

Docs-only pull requests run only the light jobs. Every job has a time limit. A new push to a pull request cancels the run in progress. Putting the label `full-ci` on it (or
removing a label, or reopening it) does not: the full run waits for the run in progress on the same commit, so a pull request whose fast run is still going
gets its full gate a few minutes later. A run cancelled on the same commit used to leave a failed gate there, which could block the merge (pull request 182). All actions are pinned to a
full commit with the version in a comment (`tests/ci-workflow-test.py` checks it, and that every job has a time limit).

## The floor check

The `floor` job (decision 0011, D3) runs beside `build-test` with its own release build: on a pull request only when the change touches what the
check reads (the resolution and the ELF reader in `panpak-core/src`, `panpak/src/floorcheck.rs`, the build images, the resolution of the stub,
`tools/floor`, `tests/floor`, `Cargo.lock`, the workflow; `scripts/ci-changes.sh` prints `floor`), and on every push to main. `gate` waits for it.

1. `tools/floor/prepare.py systems` installs the libraries that Panpak takes from the system (the list "only from the system", libglvnd, the Mesa
   drivers; on AlmaLinux also `glibc-gconv-extra`) in three containers fixed by digest: Ubuntu 24.04 and Debian 13 from snapshots of the archive
   (2026-12-01), AlmaLinux 10 from the repository of its release 10.3, with the versions of the list. It copies their library folders and
   library cache, and stops when the packages installed are not exactly the ones of `tools/floor/<system>.packages`. A snapshot or repository
   that does not answer stops it with "snapshot not reachable: <url>" (exit 3), not as a problem of the package. `--write-lists` writes the
   lists again, to change a snapshot or a package.
2. `prepare.py package` builds `tests/floor/probe.c` (glibc, libm, `libwayland-client`, `libEGL`) in the debian-13 build image of `panpak build`
   with the snapshot of its lock, and `prepare.py family-libc` takes `libc.so.6` from the `libc6` of debian-14, checked against its SHA-256.
   The three are kept in a cache whose key follows `prepare.py`, the lists and the program.
3. For each system, the glibc that `panpak floor-check --system-glibc` reads from the copy must be the one that its `ldd --version` printed.
4. The package is packed and `panpak floor-check` checks it against the three systems, with the gconv check; the output goes to the summary.
5. `prepare.py recipe` writes a recipe that builds the same program in the debian-14 build image, and its source as a tarball; `panpak build
   --source-file` builds it (bubblewrap and user namespaces, as in `rust-tests`; the build image is not cached), so the package carries the glibc
   family and its program starts from `/t/.farm/loader`; `panpak floor-check` checks it against the three systems; the output goes to the summary.
6. The same recipe on the image `ubuntu-24.04`, for an app that can have full access (PANPAK-FORMAT.md §3.1.14): the package must carry no glibc and pass `floor-check` against the three
   systems, and its program must name the libraries of the package by itself (`DT_RUNPATH`). It is not started. `tests/image_https.py` then checks, in the image just made, that apt stops at a server whose certificate is not valid.

The packages of the two build images of steps 5 and 6 are kept in a cache, because the archives are slow on some days. Only a run on main writes it; a pull request reads it. A change of `image.rs` or `prepare.py` starts a new one from nothing. `PANPAK_BUILD_DEBS=<folder>` tells `panpak build` where they are:
each file has the name of its SHA-256, and it goes to apt only when that is the hash in the lists of the archive, which apt checked by their signature. apt itself takes a package that is in its folder already when the size is right, and does not
look at what is in it, so this check cannot be left to apt. A package that does not match is thrown away and downloaded again.
The lists of the archive are there too (`lists-<image>-<date>`): apt reads them as an archive on the disk, without the network, and checks their signature and hashes as it does with the ones that it downloads. panpak then compares what is signed with the SHA-256 of that day in `image.rs`, because apt does not stop for another day or suite; a new date needs the new hashes. One that does not match stops the
build; it is not downloaded again in silence (to start again, delete the `image-debs-v1-...` cache). When the copy of main is there, a pull request does not ask the archives for the lists or the packages of these two images; it does when `image.rs` or `prepare.py` changes, or when GitHub has removed the copy, and only then is it seen whether they answer. The job tries it with changed lists, of both images. When a step stops while an image is being made, the end of the log of the last command of apt is printed.

The `distro` job also compares the glibc that panpak reads with `ldd --version` in its four containers. The failing cases (a symbol, a version
and a library missing, a private gconv symbol, libglvnd on both sides), the rules of the Wayland family that a built package carries in
`.panpak/wayland/` (each rule of PANPAK-FORMAT.md §7.7 and the refusals of `pack`), those of the GLib family (rules 1, 2 and 3, a member
missing on the system, no GLib on the system, a package that lacks a member that its files need), those of the Enchant family (the system's
copy when it defines what the files ask, also when the package's exports more; the package's when it does not, or when the system has none; in the
view, through the real launcher and stub, `tests/enchant_view.py`, which needs `libenchant-2-2` on the runner) and those of the glibc family in `.panpak/glibc/` (its side,
the floor of the runtime, what `pack` writes and refuses) are tested on small trees in `tests/floor_check.py` (the `scripts` shard). The test package of step 4 is packed from a tree made with gcc, so it carries no family; the package of step 5 and Text Editor in the weekly
harness, built with `panpak build`, carry both, and the output has the lines of the sides.
`scripts/ci-local.sh` does not run the `floor` job (it needs containers and the network): run `tools/floor/prepare.py` and `panpak floor-check`
by hand. The weekly app harness runs `panpak floor-check` on Text Editor 48.3 against the same systems, and fails when a system lacks something.

## Times, before and after

Measured on the runs of 2026-11-08 to 2026-11-13 (seven runs, GitHub API: start and end of each job). The pull request run of this change: fast level 246 s, full
level (label) 225 s.

| Job | Level | Before (median, max) | After |
|---|---|---|---|
| changes, dco, secrets, licenses | fast | 4 to 22 s | the same |
| clippy (and `cargo fmt --check`) | fast | 36 s (49) | 31 to 36 s (measured before the `cargo fmt --check` step) |
| build-test (build, tests, conformance, view tests) | fast | 246 s (460, cold cache) | 195 s |
| private-bus (new: the private bus against a systemd user session) | fast | 164 s (186) | 157 to 228 s |
| repro | full (fast when the hashes change) | 212 s (381) | 188 s |
| distro (4 containers) | full | 6 to 14 s | 10 s |
| fuzz-smoke (26 targets) | full | 76 to 136 s (474, cold cache) | 80 s |
| gate | always | 5 s | 5 s |
| Pull request, wall time | | 250 s warm, 477 s cold | 246 s (fast), 225 s (full) |
| Pull request, job-minutes | | 34 warm, 63 cold | 8.4 (fast), 32 (full) |

The wall time was already under ten minutes: the jobs run in parallel. What changes is the cost of a run (a quarter of it for the fast level), and that main now
fills the caches.

## build-test in two jobs, and rust-tests in four shards

`build-test` was one job of 707 s at the full level (531 to 633 s at the fast level), and everything else ended in under four minutes, so it set the length of every run. It is two jobs that run at the same time, with the same set-up (checkout, caches, toolchain, Zig, packages, bubblewrap): `rust-tests` (the unit and integration tests of the workspace, the release build, the test points with the failpoints build, the blob visibility, the lock files of a signal and the icons of an update) and `build-test` (the release build, the conformance, the scripts of `tests/`, `view.py` at the full level, the artifact for the distro matrix). Each does its own release build (about 50 s), which is the price of running beside the other. `gate` needs both (`scripts/ci-gate.sh`, tested by `tests/ci-gate-test.sh`); the rule of `main` requires only `gate`, so there is nothing to change in the settings of the repository. No test was removed, skipped or moved to another level: every step of the old job is in one of the two.

`rust-tests` is itself a matrix of four shards that run at the same time (`strategy.matrix.shard`, `fail-fast: false`), each with the same preparation and its own steps (an `if:` on `matrix.shard`): `unit` (`cargo test -p panpak-core -p panpak-icon -p panpak-stub -p panpak-sandbox-helper`), `cli` (`cargo test -p panpak`), `scripts` (the test scripts that use the debug and release builds) and `points` (the release build, the test points with the failpoints build, and the confirmation of the domain of an author, which reads that build). The job id stays `rust-tests`, so `gate` reads the result of the matrix as a whole and the required check is unchanged; the checks in the list of a pull request are named `rust-tests (unit)` and so on. `tests/ci-workflow-test.py` checks that every member of the workspace is in a shard, that every step after the preparation names its shard, and that a script that reads `target/failpoints` runs in `points`. Before the split `rust-tests` took 497 to 716 s on `main` and a run of a code PR 528 to 565 s; after it, the first run of a code PR took 336 s (`points` 317 s, `build-test` 293 s, `cli` 252 s, `scripts` 213 s, `unit` 104 s), with the same 766 tests.

## Nothing fails or is left out without being seen

- **No step and no job is optional.** `continue-on-error` shows a failure as a success: the full run of `tests/dbus_filter.py` was optional from the day it was added (2026-11-08) and failed in every run that was looked at, unseen, until 2026-12-22. `tests/ci-workflow-test.py` refuses the key, and an `|| true` after a test.
- **A test that cannot run says so in one way**: `testsupport/skip.rs` in Rust, `isolation.skip` (a whole test) and `isolation.skip_part` (a part) in Python. With `PANPAK_CI=1` it fails, unless [`tests/allowed-skips.txt`](../tests/allowed-skips.txt) names it, with the job, the reason and where it runs instead. The last step of each job (`tests/check_skips.py`) also fails for a line of that list that the job did not use: when the runner can do what it could not, the line has to go.
- **The same script looks for tests that leave something out in silence**: a bare `return` in a Rust test needs the shared skip beside it, or a comment `// Not a skip: <why>`; a test that prints "skipped" or "not checked" by itself is refused. It reads the text of the tests, so it finds the usual ways, not every possible one.
- **Every `#[ignore]` is in that list too** (job `ignored`), with who runs it.
- **The cost of a start** (`tests/startup_budget.py`) fails the run when it is over the budget twice in a row: a runner that is busy for a moment gets one more measure.

## The Sway job and the caches of the fixed downloads

- `sway` (the Wayland security context against a real Sway) is a job of its own, with its own release build, so it runs beside the others; `gate` waits for it (it was advisory until 2026-12-22, and had passed in every run that was looked at). It was a step of `build-test`, where it took 7 to 284 s, most of it `apt`.
- `window` (the Panpak app, `gui/`) has the GTK of Ubuntu 24.04 (4.14, libadwaita 1.5), the oldest that the app is written for. It checks the format, the lints and the tests of `gui/`, and that the recipe of its package asks for what was decided and no more and carries the licenses of the crates (`tests/window_package.py`; with a package as its argument, by hand, it reads the package), then opens the window on a headless Sway
  (`tests/window.sh`) with a `panpak` made of the examples in `conformance/json/`, and reads each page: the list, an app, no app, Panpak missing, too old, or without an answer, a copy that cannot manage apps, and an answerer that stopped or ended. Then it clicks with a real pointer (`tests/virtual_pointer.py`) on what announces something to a screen reader, without the bus of the screen readers and with one where a small registry listens. `gate` waits for it. It has no cache: the build is done each time.
  `licenses` checks the libraries of the app apart (`gui/deny.toml`), because `gui/` is not in the workspace.
- In `build-test` the Rust toolchain is cached with a key that holds what it is, `rustup-<toolchain>-minimal-rustfmt-musl`. A cache is never trusted for what it holds: the step still runs `rustup toolchain install` (a no-op when the cache is right). Measured: the toolchain took 10 to 21 s, with the cache 3 s (restore 2 s, step 1 s). The Zig wheel was cached too and taken out again: with the cache the two steps took 7 s against 6 to 8 s without it, so there was nothing to save.

## Time limits, the package mirror, and the stores of the tests

- **Every step has a time limit** (`timeout-minutes`), about three times the longest time seen in 25 successful runs (two minutes at least for a script, one more minute than the script's own limit so that the script's message comes first). A job already had a limit of 5 to 40 minutes; a step that hangs now ends in minutes.
- **Every script of `tests/` that a step runs goes through `tests/with_timeout.py <seconds> <script>`**: after the limit the whole process group is stopped and the log says `TIMEOUT: <the command> was still running after N s` (exit status 124), so the log names the test and not only the job. It is tested by `tests/with_timeout_test.py`. A command that moves to a session of its own escapes the group; the limit of the step is the second net. The steps of `cargo test` have the limit of the step only (the log names the step).
- **`scripts/apt-install.sh`** installs the packages of every job with 180 s for the first attempt and, if it does not finish or fails, replaces the mirror of the runner image (`azure.archive.ubuntu.com`) by `archive.ubuntu.com` and tries again with 180 s, then once more with 900 s. The mirror took 23 s in most runs and 518 to 716 s in others (`private-bus`, 2026-11-18); on 2026-11-19 both mirrors were slow at the same time and the version with two attempts of 180 s turned a slow step that works into a red `main` (the third attempt is the fix: a slow mirror must never become a failure; the downloads of the first attempts are kept by apt). apt reads only the sources of Ubuntu: the script gives it a folder of its own with a link to each (`Dir::Etc::sourceparts`), so a source that the runner image adds
  (`packages.microsoft.com`, which answered 403 on 2026-12-11 and 2026-12-14) is never updated or installed from. It is tested by `tests/apt_install_test.py` with a
  fake `apt-get`.
- **The packages of `private-bus` are kept with actions/cache** (since 2026-12-08: the mirrors failed that job on pull request 179, `tests/UNSTABLE.md`). With `APT_DEB_CACHE=<folder>`, `apt-install.sh` downloads into the folder and writes the list beside the packages; the job saves the folder under a key made of the image of the runner (`ImageOS`, `ImageVersion`), the list and the script. The next run with the same key installs the packages from the folder with `dpkg -i`, asks no mirror, and checks that every package of the list is installed; when that fails, the mirrors are asked as before, with `-f` so that a package left unpacked by dpkg does not stop apt; a folder that holds another list is not used, and the mirrors are asked as before. A folder that does not install stays under its key until the next image of the runner (actions/cache does not save again a key that it found): those runs ask the mirrors, as before. A new image of the runner makes a new key, filled by the first run that succeeds. The packages were checked by apt against the signing keys when they were downloaded; the folder is trusted as the cache of the workflow is (a pull request from a fork cannot write the cache of the base branch). The other jobs do not use it yet.
- **`PANPAK_TEST_LINK_STORE`** (a debug build only) makes `install` put a hard link of the debug `panpak` in the store instead of a copy of 100 MB. Five more test files set it (`install_paths`, `ext_alias`, `convert_icons`, `pack_checks`, `permissions_cli`): locally 115 s became 36 s. `desktop.rs` must not set it: its tests write into the stored `panpak` in place, which with a link is the debug binary itself (found when a first try overwrote it).
- **`PANPAK_TEST_PROBE_TIMEOUT_MS`** shortens the time limit of the probe of a start script (PANPAK-FORMAT.md §7.5, 20 s) to that many milliseconds; a longer value is ignored. Read in release builds too, since `tests/env_record.py` runs the release binaries: it can only make the probes fail sooner, which turns the fast start off until `panpak doctor --fix`.
- **The fake programs of the tests** (`PANPAK_TEST_TOOLS_DIR`, the cargo feature `test-fake-programs`). Panpak runs the programs of the system outside the sandbox only from the folders of the system (THREAT-MODEL.md §2.7), so a test cannot give it a fake `xdg-open`, `ldconfig` or dialog through `PATH`. A build with the feature first looks in the folder that `PANPAK_TEST_TOOLS_DIR` names, when that folder and the program belong to the user who runs the tests and only that user can write them (otherwise no program is run at all); for the dialogs and notifications of `remove` and `open`, only there, so that a real window never opens. `cargo test` turns it on for the tests of `panpak` (a dev-dependency), the debug build of the workflow and of ci-local has it, and the scripts that need a release build use `target/fake-programs` (`tests/fake_programs.py`, built in `build-test` and `private-bus`). A release never has it: `scripts/check-no-fake-programs.sh` fails on a binary that holds it, and `build.sh`, `scripts/repro-build.sh` and the `points` shard run it (the shard also checks with `--expect` that the debug build has it, so the check can see it).
- **A shared release build** (an artifact made by one job and used by the others) was measured on paper and not done: the other jobs would wait for the job that builds (about 75 s with its set-up) to save a build of 37 to 54 s, so each of them would end later, not sooner. `distro` uses the artifact of `build-test` because it has nothing else to do while it waits.

## Every test runs in a level

Every file of `tests/` runs in at least one level of the CI, or is listed in `tests/ci-coverage.txt` with its kind (`helper`: not a test; `manual`: needs a VM, a desktop session or a real app) and the reason. `tests/ci-workflow-test.py` fails for a file that is in neither place, and for a listed file that is also in a workflow.

**The power-loss tests are not in the CI.** `tests/power_loss_vm.py` needs a virtual machine that it kills again and again (`virsh destroy`), and `tests/power_loss_dmlog.py`
needs root and `dm-log-writes` in a VM; `tests/power_loss_packs.py` makes their packages. Nothing runs them by itself, so they are run by hand: `tests/power_loss_vm.py`
with 30 cycles before every pull request that touches durability (the store, `panpak-core/src/durable.rs`, and the writes of the steps that the test runs: `install`,
`update`, `update --stage`, `apply`, `rollback` and `remove`; `gc` and `repair` are not in its loop), and both tests before the beta. How to run them, and their last results: docs/POWER-LOSS.md. A manual test can
break without anyone seeing it: from step 9 PR 4 (keys that can be recovered) to 2026-12-05 `panpak pack` refused the test key of these scripts (it had no recovery commitment), so they stopped
before the first cycle.
