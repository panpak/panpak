#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# The exception for RUSTSEC-2026-0620 in deny.toml holds only while no build of Panpak has the AVX-512 backend of curve25519-dalek 4.1.3. In 4.1.3
# that backend is compiled only under `cfg(nightly)`: build.rs prints `cargo:rustc-cfg=nightly` only when the channel of rustc is Nightly (build.rs
# lines 38-44), `src/backend/vector/mod.rs` has `#[cfg(nightly)] pub mod ifma;`, and each of the five specialised modules of
# `src/backend/vector/scalar_mul/` is marked `conditional("avx512ifma,avx512vl", nightly)` (for example `straus.rs` lines 14-17). The advisory says
# the same for these versions: "4.0.0-4.1.3: The crate must be compiled with nightly and the CPU it's being run on must have avx512ifma and
# avx512vl", workaround "compile on stable" or the serial backend. From 4.2 the backend is switched on in other ways (from 5.0.0 also on a stable
# rustc), so this reasoning holds for 4.1.x only, and the check refuses any other version, and two versions in one lock file.
#
# Two builds, two modes:
# - the release build (default; stable rustc): curve25519-dalek 4.1.x in Cargo.lock, a stable toolchain pinned by number, no `nightly` cfg in the
#   output of the build script, and no AVX-512 symbol in the library (with the AVX2 ones there, so that the check can see symbols at all; the symbols
#   also catch a `--cfg nightly` given by hand);
# - `--serial` for the fuzz build (Nightly, so `cfg(nightly)` is set): the crate is built with the serial backend, the way its README documents
#   (`RUSTFLAGS='--cfg curve25519_dalek_backend="BACKEND"'`, README.md lines 105-113; build.rs lines 54-57 take it), so no vector code is compiled at
#   all: the build script gives `curve25519_dalek_backend="serial"` and the library holds no AVX2 and no AVX-512 symbol (with serial ones there).
# Usage: scripts/check-dalek-backend.sh [--serial] [--lock <Cargo.lock>] [target folder]
#        (defaults: Cargo.lock and target/x86_64-unknown-linux-musl/release)
set -eu
serial=0
lock=Cargo.lock
while [ "$#" -gt 0 ]; do
  case "$1" in
    --serial) serial=1; shift ;;
    --lock) lock=$2; shift 2 ;;
    *) break ;;
  esac
done
dir=${1:-target/x86_64-unknown-linux-musl/release}
fail() {
  echo "FAIL  $*"
  exit 1
}
[ -f "$lock" ] || fail "no lock file $lock"
versions=$(awk '/^name = "curve25519-dalek"$/ { getline; sub(/^version = "/, ""); sub(/"$/, ""); print }' "$lock")
count=$(printf '%s\n' "$versions" | grep -c . || true)
[ "$count" -eq 1 ] || fail "$lock has $count versions of curve25519-dalek ($(echo $versions)): the exception of RUSTSEC-2026-0620 holds for one 4.1.x copy only; look at it again"
case "$versions" in
  4.1.*) ;;
  *) fail "$lock has curve25519-dalek \"$versions\", not 4.1.x: the reason of the exception of RUSTSEC-2026-0620 in deny.toml holds for 4.1.x only; look at it again (from 5.1 the exception goes)" ;;
esac
# Two layouts of the build folder: `build/<crate>-<hash>/output` with the libraries in `deps/` (stable 1.99.1), and
# `build/<crate>/<hash>/run/stdout` with the library in `build/<crate>/<hash>/out/` (the newer layout of the Nightly of the fuzz job).
outs=$(ls "$dir"/build/curve25519-dalek-*/output "$dir"/build/curve25519-dalek/*/run/stdout 2>/dev/null || true)
[ -n "$outs" ] || fail "no output of the build script of curve25519-dalek in $dir/build: build first"
libs=$(ls "$dir"/deps/libcurve25519_dalek-*.rlib "$dir"/build/curve25519-dalek/*/out/libcurve25519_dalek-*.rlib 2>/dev/null || true)
[ -n "$libs" ] || fail "no libcurve25519_dalek rlib in $dir/deps"
if [ "$serial" = 1 ]; then
  for o in $outs; do
    grep -qx 'cargo:rustc-cfg=curve25519_dalek_backend="serial"' "$o" || fail "$o does not give the serial backend: $(grep backend "$o" | tr '\n' ' ')"
  done
  for l in $libs; do
    ser=$(nm -C "$l" 2>/dev/null | grep -c 'backend::serial' || true)
    vec=$(nm -C "$l" 2>/dev/null | grep -ci 'avx2\|avx512\|ifma\|backend::vector' || true)
    [ "$ser" -gt 0 ] || fail "$l: no symbol of the serial backend, so this check cannot see the backends"
    [ "$vec" -eq 0 ] || fail "$l holds $vec symbol(s) of the vector backends (RUSTSEC-2026-0620)"
    echo "ok    $l: $ser serial symbols, no AVX2 or AVX-512 symbol"
  done
  echo "ok    curve25519-dalek $versions ($lock) built with the serial backend only"
  exit 0
fi
channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
echo "$channel" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail "rust-toolchain.toml pins \"$channel\", not a stable release by number"
release=$(rustc -vV | sed -n 's/^release: //p')
[ "$release" = "$channel" ] || fail "rustc is $release, not the pinned $channel"
for o in $outs; do
  if grep -q 'rustc-cfg=nightly' "$o"; then
    fail "$o sets cfg nightly: the AVX-512 backend of curve25519-dalek is compiled (RUSTSEC-2026-0620)"
  fi
done
for l in $libs; do
  avx2=$(nm -C "$l" 2>/dev/null | grep -c 'avx2' || true)
  avx512=$(nm -C "$l" 2>/dev/null | grep -ci 'avx512\|ifma' || true)
  [ "$avx2" -gt 0 ] || fail "$l: no AVX2 symbol, so this check cannot see the backends"
  [ "$avx512" -eq 0 ] || fail "$l holds $avx512 AVX-512 symbol(s) (RUSTSEC-2026-0620)"
  echo "ok    $l: $avx2 AVX2 symbols, no AVX-512 symbol"
done
echo "ok    curve25519-dalek $versions; rustc $release (stable, pinned); the build script of curve25519-dalek gave no nightly cfg"
