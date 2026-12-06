#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Test scripts/ci-changes.sh in a throw-away repository.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
git init -q -b main .
git config user.email test@example.invalid
git config user.name test
mkdir docs src
echo a >README.md
echo a >src/lib.rs
echo a >REPRODUCIBLE-HASHES.md
git add -A
git commit -q -m base
base=$(git rev-parse HEAD)

fail=0
# expect <name> <heavy> <hashes> [floor]: the last commit is compared with $base, without and with the full level. Without it only
# build-test and private-bus (heavy) run, repro runs only for a change of the reference hashes, and floor only for a file the floor check
# depends on (the fourth argument, default false); with it fuzz, distro and floor run when heavy, and repro when heavy or the hashes changed.
expect() {
  local out want or=false fl="${4:-false}" flfull
  if [ "$2" = true ] || [ "$3" = true ]; then or=true; fi
  flfull="$fl"; if [ "$2" = true ]; then flfull=true; fi
  out=$("$here/scripts/ci-changes.sh" "$base" HEAD)
  want=$'heavy='"$2"$'\nfuzz=false\ndistro=false\nrepro='"$3"$'\nfloor='"$fl"
  if [ "$out" != "$want" ]; then echo "FAIL $1: got $(tr '\n' ' ' <<<"$out")"; fail=1; else echo "ok   $1"; fi
  out=$("$here/scripts/ci-changes.sh" "$base" HEAD true)
  want=$'heavy='"$2"$'\nfuzz='"$2"$'\ndistro='"$2"$'\nrepro='"$or"$'\nfloor='"$flfull"
  if [ "$out" != "$want" ]; then echo "FAIL $1 (full): got $(tr '\n' ' ' <<<"$out")"; fail=1; else echo "ok   $1 (full)"; fi
}
reset() { git reset -q --hard "$base"; }

reset; mkdir -p docs; echo b >README.md; echo b >docs/x.txt; git add -A; git commit -q -m t
expect "docs only" false false
reset; echo b >REPRODUCIBLE-HASHES.md; git add -A; git commit -q -m t
expect "reference hashes only" false true
reset; echo b >src/lib.rs; git add -A; git commit -q -m t
expect "code" true false
reset; echo b >README.md; echo b >src/lib.rs; git add -A; git commit -q -m t
expect "docs and code" true false
reset; git mv src/lib.rs src/lib.md; git add -A; git commit -q -m t
expect "code renamed to .md" true false
reset; git commit -q --allow-empty -m t
expect "empty change list" true false true
reset; mkdir -p .github/workflows; echo b >.github/workflows/ci.yml; git add -A; git commit -q -m t
expect "workflow" true false true
for f in panpak-core/src/lib.rs panpak/src/floorcheck.rs panpak/src/source/image.rs panpak-stub/src/resolution.rs tools/floor/prepare.py tests/floor/probe.c Cargo.lock; do
  reset; mkdir -p "$(dirname "$f")"; echo b >"$f"; git add -A; git commit -q -m t
  expect "$f (the floor check)" true false true
done
reset; mkdir -p panpak-core/src; echo b >panpak-core/src/notes.md; git add -A; git commit -q -m t
expect "markdown next to the resolution" false false
reset; mkdir -p docs; echo b >docs/deep.md; mkdir -p src/notes; echo b >src/notes/n.md; git add -A; git commit -q -m t
expect "markdown in a source directory" false false

for f in bench/make_charts.py tests/view.py fuzz/fuzz_targets/x.rs scripts/repro-build.sh conformance/run.py tools/requirements-zig.txt newdir/file.txt; do
  reset; mkdir -p "$(dirname "$f")"; echo b >"$f"; git add -A; git commit -q -m t
  expect "$f" true false
done
reset; mkdir -p docs/bench-data; echo b >docs/bench-data/delta.svg; echo b >docs/bench-data/a.csv; git add -A; git commit -q -m t
expect "docs/bench-data only" false false
reset; mkdir -p docs/bench-data bench; echo b >docs/bench-data/a.csv; echo b >bench/inputs.py; git add -A; git commit -q -m t
expect "bench data and bench code" true false

# The CI case: a pull request that changes only a workflow. The job checks the repository out
# with full history (fetch-depth 0) in a fresh clone and passes the base and head commits of the
# pull request, which are not the checked-out merge commit.
reset; mkdir -p .github/workflows; echo b >.github/workflows/ci.yml; git add -A; git commit -q -m t
head=$(git rev-parse HEAD)
git checkout -q -b other "$base"; echo c >README.md; git commit -q -am other; git checkout -q main
git merge -q --no-ff -m "merge of the pull request" "$head" 2>/dev/null || true
ci="$tmp-ci"
git clone -q --no-local "$tmp" "$ci"
out=$(cd "$ci" && "$here/scripts/ci-changes.sh" "$base" "$head")
rm -rf "$ci"
if [ "$out" = $'heavy=true\nfuzz=false\ndistro=false\nrepro=false\nfloor=true' ]; then echo "ok   pull request with a changed workflow, fresh full clone"; else echo "FAIL pull request with a changed workflow: got $(tr '\n' ' ' <<<"$out")"; fail=1; fi
reset

if "$here/scripts/ci-changes.sh" nosuchrev HEAD 2>/dev/null; then
  echo "FAIL unknown revision accepted"
  fail=1
else
  echo "ok   unknown revision refused"
fi
# Not a pull request: nothing to compare, everything on for the full level.
[ "$("$here/scripts/ci-changes.sh" "" "" true)" = $'heavy=true\nfuzz=true\ndistro=true\nrepro=true\nfloor=true' ] && echo "ok   push or manual run" || { echo "FAIL push or manual run"; fail=1; }
exit "$fail"
