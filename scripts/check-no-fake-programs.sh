#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# A release binary must not read the folder of fake programs of the test builds (the feature test-fake-programs, panpak_core::hostprog): the
# name of its environment variable and the message about an unsafe folder.
# Usage: scripts/check-no-fake-programs.sh <binary>...            fails (1) if one of them holds any
#        scripts/check-no-fake-programs.sh --expect <binary>...   fails (1) if one of them holds none: proves that the check can see them
set -eu
mode=absent
if [ "${1:-}" = "--expect" ]; then
  mode=present
  shift
fi
[ "$#" -ge 1 ] || { echo "usage: $0 [--expect] <binary>..." >&2; exit 2; }
status=0
for f in "$@"; do
  [ -f "$f" ] || { echo "error: no such file: $f" >&2; exit 2; }
  n=0
  # The words are split so that this script does not hold them as one string.
  for w in "PANPAK_TEST_""TOOLS_DIR" "only this user ""can change: no program is run"; do
    if grep -aqF -- "$w" "$f"; then
      n=$((n + 1))
    fi
  done
  if [ "$mode" = absent ] && [ "$n" -gt 0 ]; then
    echo "FAIL  $f reads a folder of fake programs ($n marker(s)): it was built with the feature test-fake-programs, which is for the tests only"
    status=1
  elif [ "$mode" = present ] && [ "$n" -eq 0 ]; then
    echo "FAIL  $f holds no marker of the fake programs, so this check could not see one"
    status=1
  else
    echo "ok    $f ($n marker(s), expected $mode)"
  fi
done
exit $status
