# SPDX-License-Identifier: MIT OR Apache-2.0
# Sourced by build.sh, scripts/ci-local.sh, scripts/repro-build.sh, scripts/zig-cc and scripts/zig-ar: the one place that finds Zig.
# Defines zig_run (runs the Zig found) and zig_check (fails, saying what is missing and how to make it, unless it is exactly the version
# pinned in tools/requirements-zig.txt).
#
# Zig is $PANPAK_ZIG (the zig executable) when it is set. Else the first of these that is the pinned version:
#   1. the ziglang wheel in the Python venv $PANPAK_ZIG_VENV, when it is set;
#   2. `zig` on PATH;
#   3. the ziglang wheel in the venv `.venv-zig` at the root of the repository;
#   4. the ziglang wheel in the venv `target/zig-venv` at the root (the one build.sh makes);
#   5. in a linked worktree (`git worktree add`), the same two venvs at the root of the main working tree;
#   6. the ziglang wheel of `python3`.
# The Zig found is exported as PANPAK_ZIG, so the programs that a script sourcing this file starts (cargo, scripts/zig-cc) do not look again;
# a cargo started by hand runs this search at each call of scripts/zig-cc, and stops at the first place that holds the pinned version.
# Its caches live inside the build tree: $ZIG_GLOBAL_CACHE_DIR and $ZIG_LOCAL_CACHE_DIR if set, else <repo>/target/zig-cache.
PANPAK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# The version of Zig itself: the three numbers of the wheel's version ("0.17.0.post0" is a re-upload of Zig 0.17.0).
PANPAK_ZIG_PINNED="$(sed -n 's/^ziglang==\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' "$PANPAK_ROOT/tools/requirements-zig.txt")"
: "${ZIG_GLOBAL_CACHE_DIR:=$PANPAK_ROOT/target/zig-cache/global}"
: "${ZIG_LOCAL_CACHE_DIR:=$PANPAK_ROOT/target/zig-cache/local}"
export ZIG_GLOBAL_CACHE_DIR ZIG_LOCAL_CACHE_DIR
PANPAK_ZIG_MAKE="python3 -m venv .venv-zig && .venv-zig/bin/pip install --require-hashes -r tools/requirements-zig.txt (at the root of the repository)"

# The zig of the ziglang wheel of the Python `$1`, or nothing.
_panpak_zig_of_python() {
  [ -x "$1" ] || command -v "$1" >/dev/null 2>&1 || return 0
  "$1" -c 'import os, ziglang; print(os.path.join(os.path.dirname(ziglang.__file__), "zig"))' 2>/dev/null || true
}
# The root of the main working tree when the root of this repository is a linked worktree (`git worktree add`), or nothing. Only then: the
# root must be the top of its own work tree (a copy inside another repository is not one), and the git folder of the worktree must differ
# from the common one (they are the same in the main working tree). The variables of the environment that point git elsewhere (GIT_DIR,
# GIT_COMMON_DIR, GIT_WORK_TREE ...) are ignored for this call. git is asked only here, and only when it is installed.
_panpak_main_root() {
  command -v git >/dev/null 2>&1 || return 0
  # shellcheck disable=SC2046
  _panpak_g="$(unset $(git rev-parse --local-env-vars 2>/dev/null); cd "$PANPAK_ROOT" &&
    git rev-parse --path-format=absolute --show-toplevel --git-dir --git-common-dir 2>/dev/null)" || return 0
  _panpak_top="$(printf '%s\n' "$_panpak_g" | sed -n 1p)"
  _panpak_dir="$(printf '%s\n' "$_panpak_g" | sed -n 2p)"
  _panpak_common="$(printf '%s\n' "$_panpak_g" | sed -n 3p)"
  [ -n "$_panpak_common" ] && [ "$_panpak_dir" != "$_panpak_common" ] && [ "${_panpak_common##*/}" = .git ] || return 0
  [ "$(cd "$_panpak_top" 2>/dev/null && pwd -P)" = "$(cd "$PANPAK_ROOT" && pwd -P)" ] || return 0
  _panpak_main="${_panpak_common%/.git}"
  [ "$(cd "$_panpak_main" 2>/dev/null && pwd -P)" != "$(cd "$PANPAK_ROOT" && pwd -P)" ] || return 0
  printf %s "$_panpak_main"
}
# Takes the zig `$1` when none is taken yet and it is the pinned version; notes what it saw, for zig_check.
_panpak_zig_try() {
  [ -z "${PANPAK_ZIG:-}" ] && [ -n "$1" ] && [ -x "$1" ] || return 0
  _panpak_v="$("$1" version 2>/dev/null || true)"
  PANPAK_ZIG_SEEN="${PANPAK_ZIG_SEEN}
  $1: version ${_panpak_v:-unknown}"
  if [ "$_panpak_v" = "$PANPAK_ZIG_PINNED" ]; then
    PANPAK_ZIG="$1"
  fi
  return 0
}

PANPAK_ZIG_SEEN=""
PANPAK_ZIG_VENV_BAD=""
# A venv named by PANPAK_ZIG_VENV must hold the wheel, also when PANPAK_ZIG is given (as ci-local.sh exports it to its steps).
_panpak_z=""
if [ -n "${PANPAK_ZIG_VENV:-}" ]; then
  _panpak_z="$(_panpak_zig_of_python "$PANPAK_ZIG_VENV/bin/python")"
  [ -n "$_panpak_z" ] || PANPAK_ZIG_VENV_BAD=1
fi
if [ -n "${PANPAK_ZIG:-}" ]; then
  PANPAK_ZIG_GIVEN=1
else
  PANPAK_ZIG_GIVEN=""
  PANPAK_ZIG=""
  # Each place is looked at only while none of the pinned version is found.
  _panpak_zig_try "$_panpak_z"
  [ -n "$PANPAK_ZIG" ] || _panpak_zig_try "$(command -v zig 2>/dev/null || true)"
  [ -n "$PANPAK_ZIG" ] || _panpak_zig_try "$(_panpak_zig_of_python "$PANPAK_ROOT/.venv-zig/bin/python")"
  [ -n "$PANPAK_ZIG" ] || _panpak_zig_try "$(_panpak_zig_of_python "$PANPAK_ROOT/target/zig-venv/bin/python")"
  if [ -z "$PANPAK_ZIG" ]; then
    _panpak_m="$(_panpak_main_root)"
    if [ -n "$_panpak_m" ]; then
      _panpak_zig_try "$(_panpak_zig_of_python "$_panpak_m/.venv-zig/bin/python")"
      [ -n "$PANPAK_ZIG" ] || _panpak_zig_try "$(_panpak_zig_of_python "$_panpak_m/target/zig-venv/bin/python")"
    fi
  fi
  [ -n "$PANPAK_ZIG" ] || _panpak_zig_try "$(_panpak_zig_of_python python3)"
fi
export PANPAK_ZIG

zig_run() {
  if [ ! -x "${PANPAK_ZIG:-}" ]; then
    zig_check
    return 127
  fi
  "$PANPAK_ZIG" "$@"
}

zig_check() {
  if [ -z "$PANPAK_ZIG_PINNED" ]; then
    echo "error: no ziglang version found in tools/requirements-zig.txt." >&2
    return 1
  fi
  if [ -n "$PANPAK_ZIG_VENV_BAD" ]; then
    echo "PANPAK_ZIG_VENV=$PANPAK_ZIG_VENV: no Python venv with the ziglang wheel there (make it with: python3 -m venv <folder> && <folder>/bin/pip install --require-hashes -r tools/requirements-zig.txt)." >&2
    return 1
  fi
  if [ -n "$PANPAK_ZIG_GIVEN" ]; then
    have="$("$PANPAK_ZIG" version 2>/dev/null || true)"
    [ "$have" = "$PANPAK_ZIG_PINNED" ] && return 0
    echo "error: Zig ${PANPAK_ZIG_PINNED} is required (tools/requirements-zig.txt), found '${have:-none}' (PANPAK_ZIG=$PANPAK_ZIG)." >&2
    echo "Unset PANPAK_ZIG to let the other places be searched, or make the pinned one with: $PANPAK_ZIG_MAKE" >&2
    return 1
  fi
  [ -n "$PANPAK_ZIG" ] && return 0
  if [ -z "$PANPAK_ZIG_SEEN" ]; then
    echo "Zig was not found: looked at PANPAK_ZIG, PANPAK_ZIG_VENV, \`zig\` on PATH, the venvs .venv-zig and target/zig-venv at the root of the repository (and at the root of its main working tree, from a git worktree), and the ziglang wheel of python3." >&2
  else
    echo "error: Zig ${PANPAK_ZIG_PINNED} is required (tools/requirements-zig.txt), found only other versions:${PANPAK_ZIG_SEEN}" >&2
  fi
  echo "Make it with: $PANPAK_ZIG_MAKE" >&2
  return 1
}
