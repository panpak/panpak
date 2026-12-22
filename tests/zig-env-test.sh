#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Test of the search of scripts/zig-env.sh from a linked worktree (`git worktree add`): with no venv of its own, it finds the venv of the main
# working tree; the venv of the worktree comes first; without any, zig_check names the main working tree among the places it looked at.
# A fake Python and a fake Zig stand in for the real ones, so nothing is downloaded or built.
set -euo pipefail
# git must act on the repositories of the test only, never on one that the environment names (a hook exports GIT_DIR).
# shellcheck disable=SC2046
unset $(git rev-parse --local-env-vars)
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
pinned=$(sed -n 's/^ziglang==\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' "$here/tools/requirements-zig.txt")
[ -n "$pinned" ] || { echo "FAIL no ziglang version in tools/requirements-zig.txt"; exit 1; }
main="$tmp/main"
mkdir -p "$main/scripts" "$main/tools"
cp "$here/scripts/zig-env.sh" "$main/scripts/"
cp "$here/tools/requirements-zig.txt" "$main/tools/"
git -C "$main" init -q
git -C "$main" add scripts tools
git -C "$main" -c user.name=test -c user.email=test@example.invalid commit -q -m init
git -C "$main" worktree add -q "$tmp/wt" 2>/dev/null
# A fake venv at <root>/<venv>: its python prints the path of its zig, which prints the pinned version.
fake_venv() { # $1: folder of the venv
  mkdir -p "$1/bin" "$1/zig"
  printf '#!/bin/sh\necho %s\n' "$pinned" >"$1/zig/zig"
  printf '#!/bin/sh\necho %s\n' "$1/zig/zig" >"$1/bin/python"
  chmod +x "$1/zig/zig" "$1/bin/python"
}
# The search as a script runs it: the root comes from $0. A PATH of the system only, so no zig of the machine is taken before the venvs.
search() { # $1: root
  env -u PANPAK_ZIG -u PANPAK_ZIG_VENV PATH=/usr/bin:/bin bash -c '. "$1/scripts/zig-env.sh" && zig_check && printf %s "$PANPAK_ZIG"' "$1/scripts/x" "$1" 2>&1
}
fail=0
check() { # $1: name; $2: expected text; $3: what was found
  case "$3" in
    *"$2"*) echo "ok   $1" ;;
    *) echo "FAIL $1: expected '$2', got: $3"; fail=1 ;;
  esac
}
# Without any venv: when the machine itself has no zig for python3, the message names the main working tree.
out=$(search "$tmp/wt" || true)
if [ "${out#/}" = "$out" ]; then
  check "no venv: the message names the main working tree" "main working tree" "$out"
else
  if [ "${PANPAK_CI:-}" = 1 ]; then
    echo "FAIL no venv: this machine has a Zig of its own ($out), so the case cannot run, and the CI skips nothing"; fail=1
  else
    echo "not run, no venv: this machine has a Zig of its own ($out)"
  fi
fi
fake_venv "$main/target/zig-venv"
check "a worktree finds the venv of the main working tree" "$main/target/zig-venv/zig/zig" "$(search "$tmp/wt")"
fake_venv "$tmp/wt/.venv-zig"
check "the venv of the worktree comes first" "$tmp/wt/.venv-zig/zig/zig" "$(search "$tmp/wt")"
check "the main working tree finds its own venv" "$main/target/zig-venv/zig/zig" "$(search "$main")"
not_taken() {
  local got
  got=$(search "$3" || true)
  if [ "$got" = "$2" ]; then echo "FAIL $1 (took $got)"; fail=1; else echo "ok   $1"; fi
}
# A copy that is not a repository of its own, inside another repository with a venv at its root: not a worktree, the venv is not taken.
outer="$tmp/outer"
mkdir -p "$outer/copy/scripts" "$outer/copy/tools"
cp "$here/scripts/zig-env.sh" "$outer/copy/scripts/"
cp "$here/tools/requirements-zig.txt" "$outer/copy/tools/"
git -C "$outer" init -q
fake_venv "$outer/.venv-zig"
out=$(search "$outer/copy" || true)
case "$out" in
  "$outer/.venv-zig/zig/zig") echo "FAIL a copy inside another repository took the venv of that repository"; fail=1 ;;
  *) echo "ok   a copy inside another repository does not take the venv of that repository" ;;
esac
# Each of the two conditions alone, so that the test fails when either is removed.
# A copy in a subfolder of the worktree: the git folders differ, but the root is not the top of the work tree.
mkdir -p "$tmp/wt/sub/copy/scripts" "$tmp/wt/sub/copy/tools"
cp "$here/scripts/zig-env.sh" "$tmp/wt/sub/copy/scripts/"
cp "$here/tools/requirements-zig.txt" "$tmp/wt/sub/copy/tools/"
not_taken "a copy inside a worktree does not take the venv of the main working tree" "$main/target/zig-venv/zig/zig" "$tmp/wt/sub/copy"
# A repository whose git folder is elsewhere (--separate-git-dir): the root is the top, but the git folder is the common one.
mkdir -p "$tmp/sep/scripts" "$tmp/sep/tools" "$tmp/gitdirs/x"
cp "$here/scripts/zig-env.sh" "$tmp/sep/scripts/"
cp "$here/tools/requirements-zig.txt" "$tmp/sep/tools/"
git init -q --separate-git-dir="$tmp/gitdirs/x/.git" "$tmp/sep"
fake_venv "$tmp/gitdirs/x/.venv-zig"
not_taken "a repository with its git folder elsewhere is not a worktree" "$tmp/gitdirs/x/.venv-zig/zig/zig" "$tmp/sep"
if [ "$fail" = 0 ]; then echo "zig-env PASS"; else echo "zig-env FAIL"; exit 1; fi
