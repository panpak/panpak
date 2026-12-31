#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# The checks of the CI, run here, in one command, before every push:
#
#   scripts/ci-local.sh [--full | --quick | --round[=REF]] [--print-level] [BASE]
#
# BASE is the branch the pull request goes to (default main). Run it on a clean tree, with everything committed: the checks read the commits.
#
# Levels (the line at the top of the output says which one ran and why):
#   (no flag)   automatic: when every file changed in BASE...HEAD is documentation (`scripts/ci-changes.sh`, the rule the CI uses), the level is `docs`: the static checks,
#               clippy, cargo-deny and gitleaks, and the double build only when `REPRODUCIBLE-HASHES.md` changed; no build and no test, as in the CI. Otherwise `full`.
#   --full      the full run, whatever changed. It is the one that must pass on the last commit before every push of a change that touches compiled code.
#   --quick     the static checks (with the test of `build.sh --no-install`), clippy, cargo-deny and gitleaks only. When no file changed in BASE...HEAD is compiled code (Rust, Cargo, the crates and what they
#               embed, the build scripts and the pinned Zig: see `compiled` below), it is the check before the push; otherwise it says that --full is.
#   --print-level  say the level and stop (used by the test of the levels).
#   --round[=REF]  a round of corrections (REF defaults to HEAD~1): the quick set, the debug build, `cargo test` of the crates that changed in REF..HEAD and the scripts of
#               `tests/` that changed there. It says at the end that it is not the full run. A round that touches Cargo files, scripts/, tools/ or the workflow is refused:
#               use `--full`.
# The order is the one of the CI: DCO, the static checks (SPDX header, large files, links of the documents, copies of zstd, the rules of the workflow
# itself, the test of `build.sh --no-install`), the date of the reproducible reference, formatting, clippy with `-D warnings` (musl), cargo-deny, gitleaks, then the tests (`cargo test` on musl through
# the runner with the canary, and every `tests/*.py` that the workflow runs), and last the double build of the reproducible hashes. `--quick` stops after clippy,
# cargo-deny and gitleaks.
#
# What it does NOT repeat (needs what a machine of the CI has, and is left to the CI): the `private-bus` job (a systemd user session and packages installed
# with apt), the `sway` job (a headless Sway), the `window` job (the Panpak app, with GTK: `tests/window.sh`), the `distro` matrix (containers of other distributions), the `floor` job (containers of three distributions with packages from snapshots: run `tools/floor/prepare.py` and `panpak floor-check` by hand), `fuzz-smoke` (a nightly toolchain), the weekly app
# harness, the kernel of the runner (the tests that need a newer Landlock than the host has skip here and fail there), the fresh checkout with the whole
# history and no cache, and the fetch of the RustSec database when there is no network. A failure of the infrastructure (apt locked, a download that times
# out) is written in tests/UNSTABLE.md, and the job is run again.
#
# Temporary files: the tests run with their own TMPDIR (a new folder under $PANPAK_CI_TMP_BASE, default /tmp; not under $HOME, which the view of the sandbox hides), and after every step the script lists what the step left
# there and what it left in /tmp outside it. A test that leaves a folder fails the run, unless the name matches a line of tests/ci-tmp-allowed.txt (a reason on the same line).
# The folder of the run is removed with rmdir only when it is empty; when something was left it is kept and named, to be looked at and cleaned by hand.
#
# Home: the whole run has a home of its own, an empty folder `panpak-ci-home.XXXXXX` in the real cache folder (HOME and XDG_DATA_HOME, XDG_CONFIG_HOME,
# XDG_CACHE_HOME, XDG_STATE_HOME). Not in /tmp: it may be in memory, and the sandbox leaves /tmp writable, so a test that checks that the sandbox hides
# $HOME would see it. Every panpak command brings a newer panpak and its runtime into the store of its home, so a test that gave panpak no home of its own
# replaced the real installation of the person running the checks. What the steps need from the real home is given by name: CARGO_HOME and RUSTUP_HOME,
# PYTHONUSERBASE (the Python packages of the user), GIT_CONFIG_GLOBAL (when ~/.gitconfig exists) and, for the double build, the real cache folder (its
# build trees are large: not in /tmp). A test that makes a panpak store in the home of the run fails the run; the empty folders of the home are removed
# at the end, and a home with files left is kept and named.
#
# Jobs: at most 8 jobs of cargo and 8 threads of the tests (CARGO_BUILD_JOBS, RUST_TEST_THREADS), unless the caller sets them. Zig: found by
# scripts/zig-env.sh (PANPAK_ZIG, the venv PANPAK_ZIG_VENV, `zig` on PATH, the venvs `.venv-zig` and `target/zig-venv` at the root, from a
# linked worktree the same two at the root of the main working tree, the wheel of `python3`); it must be the pinned version, checked before
# the first step.
#
# Priority limits: every heavy step runs under `nice -n 19` and `ionice -c 3`; PANPAK_LOWRUN=<wrapper> puts a wrapper in front instead (a systemd scope with a
# memory cap, made with systemd-run). Never run it from a graphical terminal's tests by hand with another environment: the runners take the
# desktop out of the environment of the tests (CONTRIBUTING.md).
set -u
cd "$(dirname "$0")/.."
mode=auto
print_level=0
round_ref=HEAD~1
base=main
for a in "$@"; do
	case "$a" in
	--quick) mode=quick ;;
	--print-level) print_level=1 ;;
	--full) mode=full ;;
	--round) mode=round ;;
	--round=*) mode=round; round_ref="${a#--round=}" ;;
	-h | --help) sed -n '2,/^set -u/p' "$0" | sed '$d'; exit 0 ;;
	*) base="$a" ;;
	esac
done

# The level of this run. The classification is the one of the CI (`scripts/ci-changes.sh`, fail closed: when it cannot tell, the run is full).
level=full
reason="the default"
heavy=true
repro_changed=false
if cls=$(./scripts/ci-changes.sh "$base" "$(git rev-parse HEAD)" false 2>/dev/null); then
	heavy=$(printf '%s\n' "$cls" | sed -n 's/^heavy=//p')
	repro_changed=$(printf '%s\n' "$cls" | sed -n 's/^repro=//p')
fi
case "$mode" in
quick) level=quick; reason="--quick" ;;
round) level=round; reason="--round=$round_ref" ;;
full) level=full; reason="--full" ;;
*)
	if [ "$heavy" = false ]; then
		level=docs
		reason="only documentation changed in $base...HEAD (the CI decides the same: no build and no test runs there)"
	else
		reason="code, tests or scripts changed in $base...HEAD"
	fi
	;;
esac
if [ "$level" = docs ] && git diff -z --name-only --no-renames "$base...HEAD" | tr '\0' '\n' | grep -qxE 'README\.md|docs/ERRORS\.md'; then
	level=full
	reason="README.md or docs/ERRORS.md changed: two cargo tests read them"
fi
# With --quick: is it the check before the push? Yes when no file changed in BASE...HEAD is compiled code, or changes the binaries or the reproducible
# hashes: Rust, Cargo, the crates and what they embed (po/, data/, the license files), the build scripts and the pinned Zig. This script and
# scripts/ci-changes.sh, which classify the files, count too: the script that decides does not decide on itself. So do REPRODUCIBLE-HASHES.md
# (the full run makes the double build) and README.md and docs/ERRORS.md (two cargo tests read them). In doubt (a base that is not a commit or
# has no merge base with HEAD, a diff that cannot be read) it is not, and the full run is. The names are read with -z and split on NUL before the
# shell sees them (a command substitution drops NUL bytes); a name with a newline is split in two, and each half still meets the rules of its end.
compiled=""
unreadable=false
if [ "$level" = quick ]; then
	# The list must be read for sure: a base that is not a commit, or has no merge base with HEAD, or a git diff that fails, is a doubt.
	if git rev-parse --verify --quiet "$base^{commit}" >/dev/null && git merge-base "$base" HEAD >/dev/null 2>&1 &&
		changed_all=$(set -o pipefail; git diff -z --name-only --no-renames "$base...HEAD" 2>/dev/null | tr '\0' '\n'); then
		compiled=$(printf '%s\n' "$changed_all" | grep -E '\.rs$|(^|/)(Cargo\.(toml|lock)|build\.rs|rust-toolchain\.toml|about\.toml)$|^(panpak|panpak-core|panpak-stub|panpak-icon|panpak-sandbox-helper|testsupport|fuzz|po|data|\.cargo)/|^scripts/(zig-cc|zig-ar|zig-env\.sh|code-epoch\.sh|repro-build\.sh|ci-local\.sh|ci-changes\.sh)$|^tools/requirements-zig\.txt$|^(LICENSE-APACHE|LICENSE-MIT|NOTICE|THIRD-PARTY-LICENSES|TOOLCHAIN-LICENSES|REPRODUCIBLE-HASHES\.md|README\.md|docs/ERRORS\.md)$' | head -n 1 || true)
	else
		unreadable=true
		compiled="the changed files of $base...HEAD could not be read"
	fi
	if [ "$unreadable" = true ]; then
		reason="$reason; $compiled: the check before the push is --full"
	elif [ -z "$compiled" ]; then
		reason="$reason; no compiled code changed in $base...HEAD: it is the check before the push"
	else
		reason="$reason; compiled code changed in $base...HEAD ($compiled): the check before the push is --full"
	fi
fi
echo "ci-local: level $level ($reason)"
# At most 8 jobs of cargo and 8 threads of the tests (heat and memory of a work machine); a value set by the caller wins.
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-8}" RUST_TEST_THREADS="${RUST_TEST_THREADS:-8}"
echo "ci-local: $CARGO_BUILD_JOBS jobs of cargo (CARGO_BUILD_JOBS), $RUST_TEST_THREADS threads of the tests (RUST_TEST_THREADS)"
[ "$print_level" = 1 ] && [ "$level" != round ] && exit 0
changed=""
if [ "$level" = round ]; then
	git rev-parse --verify --quiet "$round_ref^{commit}" >/dev/null || { echo "ci-local: '$round_ref' is not a commit." >&2; exit 2; }
	changed=$(git diff -z --name-only --no-renames "$(git rev-parse "$round_ref^{commit}")" HEAD | tr '\0' '\n')
	if printf '%s\n' "$changed" | grep -qE '^"|(^|/)(Cargo\.(toml|lock)|build\.rs|deny\.toml|about\.toml|rust-toolchain\.toml)$|^(scripts|tools|\.github|\.cargo)/'; then
		echo "This round touches a Cargo file, a build.rs, deny.toml, scripts/, tools/ or the workflow (or a file with an unusual name): the build or the CI itself changed. Use --full." >&2
		exit 2
	fi
fi
[ "$print_level" = 1 ] && exit 0
# Every level runs clippy, which builds the C of the dependencies with `scripts/zig-cc` (panpak/assets/nochown.c too): every level needs the pinned
# Zig. Without it --quick failed far down, in clippy, with an error of the C compiler.
need_zig=true

# The Zig that builds for musl: scripts/zig-env.sh finds it (the order of the places is written there), exports it as PANPAK_ZIG for every
# step, and says what is missing before the first step, not at a step far down.
if [ "$need_zig" = true ]; then
	# zig-env.sh finds the root from $0: give it the path of this script from the root (the folder is already the root).
	if ! PANPAK_ZIG=$(bash -c '. scripts/zig-env.sh && zig_check && printf %s "$PANPAK_ZIG"' "$PWD/scripts/ci-local.sh"); then
		echo "Every level needs it: clippy builds C with scripts/zig-cc." >&2
		exit 2
	fi
	export PANPAK_ZIG
fi

lowrun() {
	if [ -n "${PANPAK_LOWRUN:-}" ]; then
		"$PANPAK_LOWRUN" "$@"
	else
		nice -n 19 ionice -c 3 "$@" 2>/dev/null || nice -n 19 "$@"
	fi
}

failed=()
skipped=()
timings=()
leftovers=()
started=$(date +%s)
# Not under $HOME: the view of the sandbox puts an empty tmpfs on it, so the tests could not see their own files.
ci_tmp_base="${PANPAK_CI_TMP_BASE:-/tmp}"
mkdir -p "$ci_tmp_base"
ci_tmp=$(mktemp -d "$ci_tmp_base/ci.XXXXXX") || { echo "Cannot make a temporary folder in $ci_tmp_base (PANPAK_CI_TMP_BASE)." >&2; exit 2; }
export TMPDIR="$ci_tmp"
trap 'rmdir "$ci_tmp" 2>/dev/null' EXIT
# The home of the run (see the top of this file). What the steps need from the real home is named first, while HOME is still the real one.
real_home="$HOME"
real_cache="${XDG_CACHE_HOME:-$real_home/.cache}"
export CARGO_HOME="${CARGO_HOME:-$real_home/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$real_home/.rustup}"
export PYTHONUSERBASE="${PYTHONUSERBASE:-$real_home/.local}"
if [ -z "${GIT_CONFIG_GLOBAL:-}" ] && [ -f "$real_home/.gitconfig" ]; then
	export GIT_CONFIG_GLOBAL="$real_home/.gitconfig"
fi
mkdir -p "$real_cache"
ci_home=$(mktemp -d "$real_cache/panpak-ci-home.XXXXXX") || { echo "Cannot make the home of the run in $real_cache." >&2; exit 2; }
export HOME="$ci_home" XDG_DATA_HOME="$ci_home/.local/share" XDG_CONFIG_HOME="$ci_home/.config" XDG_CACHE_HOME="$ci_home/.cache" XDG_STATE_HOME="$ci_home/.local/state"
export PANPAK_CI_REAL_CACHE="$real_cache"
trap 'rmdir "$ci_tmp" 2>/dev/null; find "$ci_home" -depth -type d -empty -delete 2>/dev/null' EXIT
echo "ci-local: home of the run $ci_home (the real home is not used by the steps)"
allowed="tests/ci-tmp-allowed.txt"
# The names in the run's TMPDIR and the names in /tmp (outside it) that are not the ones of other users of the machine: one per line, sorted.
tmp_listing() {
	ls -A "$ci_tmp" 2>/dev/null | sed 's|^|T:|'
	ls -A /tmp 2>/dev/null | grep -E '^(panpak|\.panpak)' | sed 's|^|/tmp:|'
}
is_allowed() { # is_allowed NAME: a line of the allow-list (a glob, then a reason) matches it
	[ -f "$allowed" ] || return 1
	local pat
	while read -r pat _; do
		case "$pat" in '' | '#'*) continue ;; esac
		# shellcheck disable=SC2254
		case "$1" in $pat) return 0 ;; esac
	done <"$allowed"
	return 1
}
step() { # step "name" command...
	local name="$1"
	shift
	printf '\n=== %s\n' "$name"
	local t0 t1 before after n
	before=$(tmp_listing | LC_ALL=C sort)
	t0=$(date +%s)
	if "$@"; then
		printf 'ok   %s\n' "$name"
	else
		printf 'FAIL %s\n' "$name"
		failed+=("$name")
	fi
	t1=$(date +%s)
	timings+=("$((t1 - t0)) s  $name")
	after=$(tmp_listing | LC_ALL=C sort)
	while read -r n; do
		[ -n "$n" ] || continue
		is_allowed "${n#*:}" && continue
		printf 'LEFT %s (after the step "%s")\n' "$n" "$name"
		leftovers+=("$n  <- $name")
	done < <(LC_ALL=C comm -13 <(printf '%s\n' "$before") <(printf '%s\n' "$after"))
}
skip() {
	printf '\n=== %s\nskip %s\n' "$1" "$2"
	skipped+=("$1: $2")
}

if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
	echo "The tree has changes that are not committed: the checks read the commits (the date of the reference, the DCO). Commit first." >&2
	exit 2
fi
head=$(git rev-parse HEAD)

step "DCO (every commit of $base..HEAD is signed off)" ./scripts/check-dco.sh "$base" "$head"
step "SPDX headers" ./scripts/check-spdx.sh
step "large files" ./scripts/check-large-files.sh
step "no tracked file names a private folder" ./scripts/check-private-paths.sh
step "copies of zstd" ./scripts/check-zstd-copies.sh
step "the rules of the workflow, and every test in a level of the CI" python3 -I tests/ci-workflow-test.py
# The test of `build.sh --no-install` (a step of the job `licenses`): its fake cargo must write every binary that build.sh checks, so a binary
# added to build.sh is caught before the push.
step "build.sh --no-install leaves the installation alone (tests/build-no-install-test.sh)" ./tests/build-no-install-test.sh
# The search of Zig from a git worktree (a step of the job `licenses` too): fake venvs, no download.
step "scripts/zig-env.sh finds the venv of the main working tree from a worktree (tests/zig-env-test.sh)" ./tests/zig-env-test.sh
if [ "$level" = round ]; then
	skip "the date of REPRODUCIBLE-HASHES.md" "the hashes commit comes last: the full run checks it"
else
	step "the date of REPRODUCIBLE-HASHES.md is the one of the last code commit" ./scripts/check-repro-date.sh "$base" "$head"
fi
if cargo fmt --version >/dev/null 2>&1; then
	step "formatting (cargo fmt --check, the workspace and fuzz/)" sh -c 'cargo fmt --all --check && cargo fmt --all --check --manifest-path fuzz/Cargo.toml'
else
	step "formatting: rustfmt is not installed (rustup component add rustfmt, for the toolchain of rust-toolchain.toml); the CI checks it" false
fi
step "clippy, zero warnings (musl)" lowrun cargo clippy --locked --all-targets --target x86_64-unknown-linux-musl -- -D warnings
if command -v cargo-deny >/dev/null 2>&1; then
	step "cargo-deny (licenses, bans, sources, advisories)" cargo deny check
	step "cargo-deny of the Panpak app (gui/)" cargo deny --manifest-path gui/Cargo.toml --config gui/deny.toml check
else
	skip "cargo-deny" "not installed"
fi
if command -v gitleaks >/dev/null 2>&1; then
	step "gitleaks" gitleaks detect --no-banner --config .gitleaks.toml --redact
else
	skip "gitleaks" "not installed"
fi

if [ "$level" = round ]; then
	step "build for the tests that start the programs (debug, musl, with the fake programs of the tests)" lowrun cargo build --locked --target x86_64-unknown-linux-musl --features panpak/test-fake-programs,panpak-stub/test-fake-programs -p panpak -p panpak-stub
	crates=()
	for c in panpak-core panpak-stub panpak panpak-icon panpak-sandbox-helper; do
		# po/ is compiled into panpak-core, testsupport/ and data/ into every test binary.
		printf '%s\n' "$changed" | grep -qE "^($c|po|testsupport|data)/" && crates+=(-p "$c")
	done
	# Two tests of panpak-core read README.md (the permissions table) and docs/ERRORS.md (the table of codes).
	if printf '%s\n' "$changed" | grep -qxE 'README\.md|docs/ERRORS\.md' && ! printf '%s ' "${crates[@]}" | grep -q -- '-p panpak-core '; then
		crates+=(-p panpak-core)
	fi
	if [ "${#crates[@]}" -gt 0 ]; then
		step "cargo test of the changed crates (${crates[*]}) (musl, with the canary bus)" lowrun python3 tests/with_timeout.py 600 cargo test --locked --no-fail-fast --target x86_64-unknown-linux-musl "${crates[@]}"
	fi
	# The release build that reads a folder of fake programs (tests/fake_programs.py), for the scripts that give the programs fakes.
	if printf '%s\n' "$changed" | grep -q '^tests/.*\.py$'; then
		step "build for the tests with fake programs (release, musl, target/fake-programs)" lowrun cargo build --locked --release --target x86_64-unknown-linux-musl --target-dir target/fake-programs --features panpak/test-fake-programs,panpak-stub/test-fake-programs -p panpak -p panpak-stub
	fi
	if printf '%s\n' "$changed" | grep -qx 'tests/remove_race.py'; then
		step "debug build of panpak, for tests/remove_race.py" lowrun cargo build --locked -p panpak
	fi
	# The scripts of tests/ that changed in the round, each as the workflow runs it (its own timeout).
	ran=""
	for t in $(grep -oE 'python3 tests/with_timeout\.py [0-9]+ tests/[a-z_0-9]+\.py' .github/workflows/ci.yml | awk '{print $3" "$4}' | awk '!seen[$2]++' | tr ' ' ':'); do
		secs=${t%%:*}
		script=${t##*:}
		printf '%s\n' "$changed" | grep -qx "$script" || continue
		ran="$ran$script"$'\n'
		case "$script" in
		tests/failpoints.py | tests/domain_confirm.py | tests/panpak_app.py | tests/window_channel.py | tests/window_question.py | tests/apps/*) skip "$script" "needs the build with test points, run by the CI" ;;
		tests/privbus.py | tests/dbus_filter.py | tests/wayland_sway.py | tests/gtk_filechooser.py) skip "$script" "needs a bus, portals or a Sway of its own: the jobs private-bus and sway" ;;
		*) step "$script" lowrun python3 tests/with_timeout.py "$secs" "$script" ;;
		esac
	done
	# What the round did not test: the full run does.
	untested=$(printf '%s\n' "$changed" | grep -vE '^(panpak-core|panpak-stub|panpak|panpak-icon|panpak-sandbox-helper|po|testsupport|data)/|\.md$|^docs/|^tests/apps/' | grep -vxF -f <(printf '%s' "$ran") || true)
	[ -z "$untested" ] || echo "ci-local: changed and not tested by this round: $(printf '%s' "$untested" | tr '\n' ' ')" >&2
	# The scripts and tests of the app harness that changed.
	if printf '%s\n' "$changed" | grep -q '^tests/apps/'; then
		step "python3 -m unittest discover -s tests/apps -p 'test_*.py'" python3 -m unittest discover -s tests/apps -p 'test_*.py'
	fi
fi
if [ "$level" = docs ] && [ "$repro_changed" = true ]; then
	step "reproducible build: the reference is what the script makes (REPRODUCIBLE-HASHES.md changed)" bash -c 'export XDG_CACHE_HOME="$PANPAK_CI_REAL_CACHE"; lowrun() { "$@"; }; out=$(./scripts/repro-build.sh --update); printf "%s\n" "$out" >&2; printf "%s\n" "$out" | grep -q IDENTICAL && git diff --exit-code -- REPRODUCIBLE-HASHES.md'
fi
if [ "$level" = full ]; then
	step "build for the tests that start the programs (debug, musl, with the fake programs of the tests)" lowrun cargo build --locked --target x86_64-unknown-linux-musl --features panpak/test-fake-programs,panpak-stub/test-fake-programs -p panpak -p panpak-stub
	step "cargo test (musl, with the canary bus)" lowrun python3 tests/with_timeout.py 600 cargo test --locked --no-fail-fast --target x86_64-unknown-linux-musl
	step "release build" lowrun cargo build --locked --release --target x86_64-unknown-linux-musl
	step "a release never reads a folder of fake programs; the build for the tests does" bash -c './scripts/check-no-fake-programs.sh target/x86_64-unknown-linux-musl/release/panpak target/x86_64-unknown-linux-musl/release/panpak-stub target/x86_64-unknown-linux-musl/release/panpak-sandbox-helper && ./scripts/check-no-fake-programs.sh --expect target/x86_64-unknown-linux-musl/debug/panpak target/x86_64-unknown-linux-musl/debug/panpak-stub'
	step "build for the tests with fake programs (release, musl, target/fake-programs)" lowrun cargo build --locked --release --target x86_64-unknown-linux-musl --target-dir target/fake-programs --features panpak/test-fake-programs,panpak-stub/test-fake-programs -p panpak -p panpak-stub
	step "curve25519-dalek without its AVX-512 backend (the exception of RUSTSEC-2026-0620)" ./scripts/check-dalek-backend.sh
	# tests/remove_race.py needs the debug panpak of the host target (its test hook); the workflow builds it in the step before the script.
	step "debug build of panpak, for tests/remove_race.py" lowrun cargo build --locked -p panpak
	# The scripts that the workflow runs through the runner, in the order of the file, each once. The ones that need a tool this machine has not skip by themselves
	# (the CI sets PANPAK_CI=1 and forbids that).
	for t in $(grep -oE 'python3 tests/with_timeout\.py [0-9]+ tests/[a-z_0-9]+\.py' .github/workflows/ci.yml | awk '{print $3" "$4}' | awk '!seen[$2]++' | tr ' ' ':'); do
		secs=${t%%:*}
		script=${t##*:}
		case "$script" in
		tests/failpoints.py | tests/domain_confirm.py | tests/panpak_app.py | tests/window_channel.py | tests/window_question.py | tests/apps/*) skip "$script" "needs the build with test points, run by the CI" ;;
		tests/privbus.py | tests/dbus_filter.py | tests/wayland_sway.py | tests/gtk_filechooser.py) skip "$script" "needs a bus, portals or a Sway of its own: the jobs private-bus and sway" ;;
		*) step "$script" lowrun python3 tests/with_timeout.py "$secs" "$script" ;;
		esac
	done
	# The unit tests of the app harness (tests/apps), which the workflow runs with `unittest discover` (a table of the harness that must be the one of the Rust code is checked there).
	for cmd in $(grep -oE "python3 -m unittest discover -s [a-z/]+ -p 'test_\*\.py'" .github/workflows/ci.yml | sort -u | tr ' ' '|'); do
		line=$(echo "$cmd" | tr '|' ' ')
		step "$line" bash -c "$line"
	done
	# The reference of the reproducible build, last: the double build starts from nothing and takes the longest. It is compared with the committed file.
	step "reproducible build: the reference is what the script makes" bash -c 'export XDG_CACHE_HOME="$PANPAK_CI_REAL_CACHE"; lowrun() { "$@"; }; out=$(./scripts/repro-build.sh --update); printf "%s\n" "$out" >&2; printf "%s\n" "$out" | grep -q IDENTICAL && git diff --exit-code -- REPRODUCIBLE-HASHES.md'
fi

printf '\n--------\n'
printf 'times (seconds):\n'
printf '  %s\n' "${timings[@]}"
printf '  total %d s\n' "$(($(date +%s) - started))"
for s in "${skipped[@]:-}"; do [ -n "$s" ] && printf 'skipped: %s\n' "$s"; done
if rmdir "$ci_tmp" 2>/dev/null; then :; else
	printf 'The temporary folder of this run was kept, it is not empty: %s\n' "$ci_tmp"
fi
if [ -e "$ci_home/.local/share/panpak" ]; then
	printf 'A step made a panpak store in the home of the run (a test runs panpak without a home of its own): %s\n' "$ci_home/.local/share/panpak"
	failed+=("a panpak store in the home of the run")
fi
find "$ci_home" -depth -type d -empty -delete 2>/dev/null
if [ -d "$ci_home" ]; then
	printf 'The home of this run was kept, it is not empty: %s\n' "$ci_home"
fi
if [ "${#leftovers[@]}" -gt 0 ]; then
	printf 'LEFT BEHIND (%d), T: is in the folder of the run, /tmp: is in /tmp:\n' "${#leftovers[@]}"
	printf '  %s\n' "${leftovers[@]}"
	failed+=("temporary files left by the steps")
fi
if [ "${#failed[@]}" -gt 0 ]; then
	printf 'FAILED (%d):\n' "${#failed[@]}"
	printf '  %s\n' "${failed[@]}"
	echo "Do not push. If a step failed in the infrastructure (a download, apt), say so in tests/UNSTABLE.md."
	exit 1
fi
case "$level" in
full) echo "all the checks that can be run here passed: push." ;;
docs) echo "all the checks of a documentation-only change passed (level docs: no build and no test, as in the CI): push." ;;
quick)
	if [ -z "$compiled" ]; then
		echo "the quick checks passed, and no compiled code changed in $base...HEAD: push. The GitHub CI with the label full-ci runs the rest before the merge."
	else
		if [ "$unreadable" = true ]; then
			echo "the quick checks passed. This is NOT the full run, and $compiled: run scripts/ci-local.sh --full on the last commit before the push."
		else
			echo "the quick checks passed. This is NOT the full run, and compiled code changed ($compiled): run scripts/ci-local.sh --full on the last commit before the push."
		fi
	fi
	;;
round) echo "the round of corrections passed. This is NOT the full run: run scripts/ci-local.sh --full on the last commit before the push." ;;
esac
