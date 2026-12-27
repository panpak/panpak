#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Build Panpak: the programs `panpak`, `panpak-stub` and `panpak-sandbox-helper` in target/x86_64-unknown-linux-musl/release/.
#
#   ./build.sh [--no-install] [extra options for cargo build]
#
# --no-install builds and stops there: the panpak and the runtime installed for this user are left as they are (a build for tests).
#
# What it does, in order: checks that the tools it needs are there (and says which are missing); prepares Zig, the C compiler and linker of the
# build, of the version pinned in tools/requirements-zig.txt (the one scripts/zig-env.sh finds, else the wheel installed in a Python environment
# in target/zig-venv, with the hashes checked); adds the Rust
# target x86_64-unknown-linux-musl; builds with `cargo build --locked --release`. Nothing is installed outside this folder, except what rustup keeps (the
# Rust toolchain of rust-toolchain.toml, and the musl target) and the cargo registry. Zig can also be given: PANPAK_ZIG=/path/to/zig (the version in
# tools/requirements-zig.txt is required).
set -euo pipefail
cd "$(dirname "$0")"
TARGET=x86_64-unknown-linux-musl
install=1
args=()
for a in "$@"; do
  if [ "$a" = --no-install ]; then install=0; else args+=("$a"); fi
done
VENV=target/zig-venv

fail() {
  echo "build.sh: $*" >&2
  exit 1
}

# 1. The system and the tools.
[ "$(uname -s)" = Linux ] || fail "Panpak is built for Linux only (this is $(uname -s))."
[ "$(uname -m)" = x86_64 ] || fail "only x86-64 is supported for now (this is $(uname -m))."
missing=()
command -v python3 >/dev/null 2>&1 || missing+=("python3 (to install Zig)")
command -v rustup >/dev/null 2>&1 || missing+=("rustup (https://rustup.rs: it installs the Rust toolchain that rust-toolchain.toml names; a Rust from the distribution cannot add the musl target)")
command -v cargo >/dev/null 2>&1 || missing+=("cargo (comes with rustup)")
if [ -z "${PANPAK_ZIG:-}" ] && command -v python3 >/dev/null 2>&1; then
  python3 -c 'import venv, ensurepip' >/dev/null 2>&1 || missing+=("the Python modules venv and ensurepip (Debian and Ubuntu: apt install python3-venv)")
fi
if [ "${#missing[@]}" -gt 0 ]; then
  echo "build.sh: these are missing:" >&2
  printf '  - %s\n' "${missing[@]}" >&2
  exit 1
fi

# 2. Zig: the pinned one where scripts/zig-env.sh finds it (the one place that looks for it; it finds the root from $0, so it gets the path
# of a script in scripts/), else the wheel installed in $VENV.
if [ -z "${PANPAK_ZIG:-}" ]; then
  PANPAK_ZIG=$(bash -c '. scripts/zig-env.sh && zig_check 2>/dev/null && printf %s "$PANPAK_ZIG"' "$PWD/scripts/build.sh") || PANPAK_ZIG=""
fi
if [ -z "${PANPAK_ZIG:-}" ]; then
  if [ ! -x "$VENV/bin/python" ] || ! "$VENV/bin/python" -c 'import ziglang' >/dev/null 2>&1; then
    echo "build.sh: preparing Zig in $VENV (the wheel of tools/requirements-zig.txt, hashes checked; needs network access to PyPI)"
    rm -rf "$VENV"
    python3 -m venv "$VENV" || fail "cannot make a Python environment in $VENV."
    "$VENV/bin/pip" install --quiet --disable-pip-version-check --require-hashes -r tools/requirements-zig.txt ||
      fail "cannot install Zig from PyPI (no network access, or the hashes do not match): see the message above."
  fi
  PANPAK_ZIG="$("$VENV/bin/python" -c 'import os, ziglang; print(os.path.join(os.path.dirname(ziglang.__file__), "zig"))')"
fi
export PANPAK_ZIG
[ -x "$PANPAK_ZIG" ] || fail "Zig not found at $PANPAK_ZIG."

# 3. The Rust target (the toolchain itself is installed by rustup on first use, from rust-toolchain.toml).
echo "build.sh: adding the Rust target $TARGET (the first time it also installs the toolchain of rust-toolchain.toml)"
rustup target add "$TARGET" >/dev/null 2>&1 || rustup target add "$TARGET" || fail "cannot add the Rust target $TARGET (no network access?)."

# 4. The build.
echo "build.sh: building (the first time takes a few minutes)"
# What Panpak says when it has to be updated ("git pull"). Only a build that installs, in a checkout of git, is known to be updated from here: one with
# --no-install may become a release, and sources from an archive have no git.
if [ "$install" = 1 ] && [ -e .git ]; then export PANPAK_UPDATED_BY="${PANPAK_UPDATED_BY:-source}"; fi
cargo build --locked --release --target "$TARGET" -p panpak -p panpak-stub -p panpak-sandbox-helper ${args[@]+"${args[@]}"}
bin="$PWD/target/$TARGET/release"
# A build for the tests (the feature test-fake-programs, passed as an extra option) is never one that users run or that is installed.
./scripts/check-no-fake-programs.sh "$bin/panpak" "$bin/panpak-stub" "$bin/panpak-sandbox-helper" >/dev/null ||
  fail "this build reads a folder of fake programs (the feature test-fake-programs, for the tests only): build without it."
echo
echo "built: $bin/panpak and $bin/panpak-stub"
echo "and $bin/panpak-sandbox-helper (the sandbox helper of Ubuntu, installed by root as /usr/libexec/panpak/sandbox-helper: PANPAK-FORMAT.md §9.10)"
echo "put them on the PATH to use them:  export PATH=\"$bin:\$PATH\""
if [ "$install" = 0 ]; then
  echo "build.sh: --no-install: the panpak and the runtime installed for this user were left as they are"
  exit 0
fi
# One cheap command: when a store exists and this build is newer than its copy, the copy that the background jobs run and the runtime are updated now
# (the check that every command that changes the installation does; `config` only reads, so it is asked for by PANPAK_REFRESH_STORE=1; nothing is written
# when there is no store or the build is not newer, but for a sandbox helper that the copy of this same build lost).
PANPAK_REFRESH_STORE=1 "$bin/panpak" config >/dev/null || echo "build.sh: note: 'panpak config' failed; the copy in the store is updated by the next panpak command that changes the installation"
echo "(the runtime that comes with panpak, and the copy that the background jobs run, are updated now when a store exists and this build is newer, else by the first install; a line above says so when the installed runtime stays)"
