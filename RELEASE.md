# Distributing Panpak releases

This document describes the format of official releases (`panpak` +
`panpak-stub`) and how to publish/verify the signing key **on a
channel separate** from the binaries themselves.

## Format

`panpak-<version>-<target>.tar.gz` (e.g.
`panpak-1.4.0-x86_64-unknown-linux-musl.tar.gz`):

```
panpak-1.4.0-x86_64-unknown-linux-musl/
  panpak         # CLI (same arch as the target)
  panpak-stub    # runtime
  panpak-sandbox-helper  # the sandbox helper of Ubuntu
  VERSION      # "1.4.0"
```

Sidecar files (same directory, same name + suffix):

- `.sha256`: the SHA-256 of the tarball, one line in `sha256sum` format (`<hex>  <filename>`): `sha256sum -c panpak-X.Y.Z-<target>.tar.gz.sha256`
  checks a download. `install-runtime` checks the same SHA-256 before the signature (BLAKE3 is used only inside the store).
- `.sig`: the signature of the release key, a text of five lines, always in this order:

  ```
  panpak/release/v1
  version=1.4.0
  target=x86_64-unknown-linux-musl
  sha256=<64 lowercase hex: the SHA-256 of the tarball>
  signature=<128 lowercase hex: Ed25519>
  ```

  What is signed is not the tarball alone but this message: the bytes `panpak/release/v1` and a zero byte (the label), the length of the version as two bytes, least
  significant first, and the version, the same for the target, then the 32 bytes of the SHA-256. So a signature holds for one archive, one version and one target, and the
  signature of a package or of a change of key, which have labels of their own, is never good for a release, also with the same key (`panpak-core/src/signed.rs` has the list,
  and a test puts each kind in the place of every other). A signature of the tarball without the label is refused. Whoever checks a release with another program makes the
  same message first (`tests/release_tarball.py` does it in Python).

Creation (after `./build.sh --no-install`). The archive has every program that `build.sh` builds: `panpak`, `panpak-stub` and `panpak-sandbox-helper` (the sandbox helper of Ubuntu,
PANPAK-FORMAT.md §9.10). When one is missing, `panpak release` names it and makes nothing:

```sh
panpak release --official --app-package panpak-app.panpak --version 1.4.0 --secret-file release.key \
  --target x86_64-unknown-linux-musl --out-dir dist/
```

With `--official` nothing is made unless `panpak` and `panpak-stub` have the official key of the Panpak app inside (`panpak-core/panpak-app-key.txt`,
PANPAK-FORMAT.md §9.11) and `PANPAK_APP_KEY` is not set. The keys that are compared are those inside the programs, so build them all from the commit of the release. The key does not exist yet, so for now it always stops. Leave the option out for a release of your own.

An official release also needs `--app-package`, the package of the Panpak app that goes with it (docs/SOURCE-BUILD.md §3.8), because the CI does not make it: nothing is made unless it is signed with the key that is in
`panpak` and passes `tests/window_package.py --release` (its permissions, the licenses of the crates and of the standard library of Rust, and that it was made from the commit of the release). Run the command from the top of the source, at the commit of the release: the package is made after the last commit, the one of the reference hashes included.

`panpak install-runtime <tarball> --release-key <ed25519:...>`
verifies, in order: the SHA-256 (`.sha256`), the form of the signature (`.sig`), the signature
against the key (the pinned one, when there is a pin), that the target is the architecture of this computer, and that the version is not
older than the installed one.
Then it extracts to staging (only plain files below `panpak-<version>-<target>/`, no links, no `..`), checks that the `VERSION` inside is
the signed version and asks the binary for the ABI (`panpak-stub --abi-version`). If a check fails, nothing is installed
and no key is pinned. At the end it pins the key at the first use (`~/.local/share/panpak/runtimes/release-key`), writes the version in
`runtimes/release` and installs into `runtimes/<abi>/panpak-stub` and `bin/`.

An older release has a good signature too, and may have faults that were corrected since. `install-runtime` refuses it (`PANPAK-E4001`), says both
versions and installs nothing of it; `--allow-downgrade` installs it (a runtime with a higher ABI stays the one in use, and a newer `panpak`
that you still run puts itself back in the store at its next command that changes the installation: to stay on the older release, run the older `panpak`). The installed version is the
highest of `runtimes/release`, of the `panpak` in the store, which a build from the sources may have replaced, and of the `panpak` that runs the command.
The same version is accepted, to repair an installation. For this comparison the version given to `panpak release` is the one in
`panpak/Cargo.toml`, and a version before a release is written with a dot before its number (`1.4.0-rc.2`).

## Release key: separate channel

The release public key NEVER travels together with the binaries.
Planned channels (in reliability order):

1. **This repository** (`RELEASE_KEY` file, signed commit): whoever
   clones or verifies the source gets the key from the same channel as
   the code.
2. **Signed announcement**: post/announcement signed with a known
   personal key (e.g. the developer's GPG key) reporting the
   fingerprint (first 16 hex) of the release key.
3. **Explicit TOFU**: `panpak install-runtime` never does TOFU alone —
   first use requires `--release-key`. Verify the fingerprint out of
   band.

Current release key (channel no. 1 — this file):

```
ed25519:494b1e4620b480b39c3e9a569244a86825b676c7b9953b19cb571aa8cdcd5938
```

(Test key generated for development; official releases will use a
dedicated key published here before the first announcement.)

## Release-key rotation

No automatic succession exists for runtimes (unlike apps). Procedure:

1. Generate the new pair (`panpak keygen -o new.key`) and publish its public part
   on the same channels as above, with a rotation notice.
2. Sign new releases with the new key.
3. Existing users see `release key DIFFERENT from pin`: they must
   verify the new announcement and then remove the pin
   (`rm ~/.local/share/panpak/runtimes/release-key`) and reinstall with
   `--release-key <new>`. No automatism downloads new keys.

## Reproducibility check

`scripts/repro-build.sh` builds twice in different directories and compares
the hashes. The working directory is `${XDG_CACHE_HOME:-$HOME/.cache}/panpak-repro`
by default (not `/tmp`); override it with `PANPAK_REPRO_DIR`. The script never
deletes a directory that existed before it: if the default one exists, a timestamped
sibling (`panpak-repro-<date>-<time>-<pid>`) is used; if `PANPAK_REPRO_DIR`
points to an existing path, the script exits with an error. The directory that the
run itself made (about 1 GB) is removed when the script ends, with any result, and
when it is interrupted. To keep it, to look at the builds and their logs, run with
`PANPAK_REPRO_KEEP=1`; the script says where it is, and you remove it yourself.

## What is NOT guaranteed

- The first install stays TOFU on the *channel*: if the attacker
  controls repository + announcements, they can replace key and
  binaries together. Mitigation: multiple independent channels +
  short fingerprint verifiable by voice/print.
- Panpak cannot tell that a newer release exists: whoever serves the files can
  keep it hidden, and an older release is refused only by what is installed.
- `panpak install-runtime <file> --allow-unsigned` installs local
  binaries with no verification: only for your own builds, never for
  downloads.
