#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# The exception for RUSTSEC-2026-0620 in deny.toml holds only while curve25519-dalek 4.1.3 is built without its AVX-512 backend. In 4.1.3 that
# backend is compiled only under `cfg(nightly)`: build.rs prints `cargo:rustc-cfg=nightly` only when the channel of rustc is Nightly (build.rs
# lines 38-44), `src/backend/vector/mod.rs` has `#[cfg(nightly)] pub mod ifma;`, and each of the five specialised modules of
# `src/backend/vector/scalar_mul/` is marked `conditional("avx512ifma,avx512vl", nightly)` (for example `straus.rs` lines 14-17). The advisory says the same for these versions: "4.0.0-4.1.3: The crate must be compiled with nightly and the CPU it's being run on
# must have avx512ifma and avx512vl", workaround "compile on stable". From 4.2 the backend is switched on in other ways (from 5.0.0 also on a stable
# rustc), so this reasoning holds for 4.1.x only, and the check refuses any other version: the exception is then looked at again. This check, run
# after a release build, shows that the build has none of it: curve25519-dalek 4.1.x in Cargo.lock, a stable toolchain pinned by number, no
# `nightly` cfg in the output of the build script, and no AVX-512 symbol in the library (with the AVX2 ones there, so that the check can see
# symbols at all; the symbols also catch a `--cfg nightly` given by hand).
# Usage: scripts/check-dalek-backend.sh [target folder]   (default target/x86_64-unknown-linux-musl/release)
set -eu
dir=${1:-target/x86_64-unknown-linux-musl/release}
fail() {
  echo "FAIL  $*"
  exit 1
}
locked=$(awk '/^name = "curve25519-dalek"$/ { getline; sub(/^version = "/, ""); sub(/"$/, ""); print }' Cargo.lock)
case "$locked" in
  4.1.*) ;;
  *) fail "Cargo.lock has curve25519-dalek \"$locked\", not 4.1.x: the reason of the exception of RUSTSEC-2026-0620 in deny.toml holds for 4.1.x only; look at it again (from 5.1 the exception goes)" ;;
esac
channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
echo "$channel" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail "rust-toolchain.toml pins \"$channel\", not a stable release by number"
release=$(rustc -vV | sed -n 's/^release: //p')
[ "$release" = "$channel" ] || fail "rustc is $release, not the pinned $channel"
outs=$(ls "$dir"/build/curve25519-dalek-*/output 2>/dev/null || true)
[ -n "$outs" ] || fail "no output of the build script of curve25519-dalek in $dir/build: build first"
for o in $outs; do
  if grep -q 'rustc-cfg=nightly' "$o"; then
    fail "$o sets cfg nightly: the AVX-512 backend of curve25519-dalek is compiled (RUSTSEC-2026-0620)"
  fi
done
libs=$(ls "$dir"/deps/libcurve25519_dalek-*.rlib 2>/dev/null || true)
[ -n "$libs" ] || fail "no libcurve25519_dalek rlib in $dir/deps"
for l in $libs; do
  avx2=$(nm -C "$l" 2>/dev/null | grep -c 'avx2' || true)
  avx512=$(nm -C "$l" 2>/dev/null | grep -ci 'avx512\|ifma' || true)
  [ "$avx2" -gt 0 ] || fail "$l: no AVX2 symbol, so this check cannot see the backends"
  [ "$avx512" -eq 0 ] || fail "$l holds $avx512 AVX-512 symbol(s) (RUSTSEC-2026-0620)"
  echo "ok    $l: $avx2 AVX2 symbols, no AVX-512 symbol"
done
echo "ok    curve25519-dalek $locked; rustc $release (stable, pinned); the build script of curve25519-dalek gave no nightly cfg"
