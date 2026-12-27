#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Test that ./build.sh --no-install leaves the installation alone: the last step of build.sh (`PANPAK_REFRESH_STORE=1 panpak config`, which
# updates the copy of panpak in the store and the runtime) does not run, and --no-install is not passed to cargo. Without the option that step
# runs, so the test tells the two apart. A fake rustup, cargo and Zig stand in for the real ones, so no build is made.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/repo" "$tmp/fake"
mkdir -p "$tmp/repo/scripts"
cp "$here/build.sh" "$tmp/repo/build.sh"
cp "$here/scripts/check-no-fake-programs.sh" "$tmp/repo/scripts/"
printf '#!/bin/sh\nexit 0\n' >"$tmp/zig"
printf '#!/bin/sh\nexit 0\n' >"$tmp/fake/rustup"
# The fake cargo writes its arguments, and a fake panpak that writes how it was called (the arguments and PANPAK_REFRESH_STORE).
cat >"$tmp/fake/cargo" <<'EOS'
#!/bin/sh
echo "$@" >"$FAKE_LOG.cargo"
echo "${PANPAK_UPDATED_BY:-}" >"$FAKE_LOG.by"
rel=target/x86_64-unknown-linux-musl/release
mkdir -p "$rel"
printf '#!/bin/sh\necho "$* refresh=${PANPAK_REFRESH_STORE:-}" >>"%s.panpak"\n' "$FAKE_LOG" >"$rel/panpak"
chmod +x "$rel/panpak"
echo stub >"$rel/panpak-stub"
echo helper >"$rel/panpak-sandbox-helper"
EOS
chmod +x "$tmp/zig" "$tmp/fake/rustup" "$tmp/fake/cargo"
fail=0
run() { # $1: name of the case; the rest: the arguments of build.sh
  local name=$1; shift
  rm -rf "$tmp/repo/target" "$tmp/log-$name".*
  FAKE_LOG="$tmp/log-$name" PANPAK_ZIG="$tmp/zig" PATH="$tmp/fake:$PATH" bash "$tmp/repo/build.sh" "$@" >"$tmp/out-$name" 2>&1 ||
    { echo "FAIL: build.sh $* ended with an error:"; cat "$tmp/out-$name"; fail=1; }
}

touch "$tmp/repo/.git"
run plain --jobs 2
if ! grep -q '^config refresh=1$' "$tmp/log-plain.panpak" 2>/dev/null; then
  echo "FAIL: without --no-install, build.sh did not update the installation (the test would not tell the two apart)"; fail=1
fi

[ "$(cat "$tmp/log-plain.by")" = source ] || { echo "FAIL: a build that installs does not say that Panpak is updated from the sources"; fail=1; }

run noinst --no-install --jobs 2
[ -z "$(cat "$tmp/log-noinst.by")" ] || { echo "FAIL: a build with --no-install (a release) says that Panpak is updated from the sources"; fail=1; }
if [ -e "$tmp/log-noinst.panpak" ]; then
  echo "FAIL: with --no-install, build.sh ran panpak: $(cat "$tmp/log-noinst.panpak")"; fail=1
fi
if grep -q -- '--no-install' "$tmp/log-noinst.cargo"; then
  echo "FAIL: --no-install was passed to cargo: $(cat "$tmp/log-noinst.cargo")"; fail=1
fi
if ! grep -q -- '--jobs 2' "$tmp/log-noinst.cargo"; then
  echo "FAIL: the other options did not reach cargo: $(cat "$tmp/log-noinst.cargo")"; fail=1
fi
if ! grep -q 'were left as they are' "$tmp/out-noinst"; then
  echo "FAIL: build.sh --no-install does not say that the installation was left alone:"; cat "$tmp/out-noinst"; fail=1
fi

rm "$tmp/repo/.git"
run archive --jobs 2
[ -z "$(cat "$tmp/log-archive.by")" ] || { echo "FAIL: a build of sources without git says to run git pull"; fail=1; }

run alone --no-install
if [ -e "$tmp/log-alone.panpak" ]; then
  echo "FAIL: with --no-install alone, build.sh ran panpak"; fail=1
fi

[ "$fail" = 0 ] && echo "build --no-install PASS"
exit "$fail"
