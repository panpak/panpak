# SPDX-License-Identifier: MIT OR Apache-2.0
"""The builds that read a folder of fake programs (`PANPAK_TEST_TOOLS_DIR`, the feature `test-fake-programs`, panpak_core::hostprog).

Panpak takes the programs that it runs outside the sandbox (xdg-open, ldconfig, the dialogs) only from the folders of the system, never from
`PATH`. A test that gives it a fake one needs a build for the tests, which first looks in the folder named by `PANPAK_TEST_TOOLS_DIR`. That
folder, and each fake program in it, must belong to the user who runs the tests and be writable by that user only: `folder()` makes one so.

- `RELEASE`: a release build with the feature, in its own target folder (`RELEASE_BUILD` makes it).
- `DEBUG`: the debug build, which the workflow and ci-local build with the feature.
"""
import os
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
FEATURES = 'panpak/test-fake-programs,panpak-stub/test-fake-programs'
RELEASE = ROOT / 'target/fake-programs/x86_64-unknown-linux-musl/release'
DEBUG = ROOT / 'target/x86_64-unknown-linux-musl/debug'
RELEASE_BUILD = ('cargo build --locked --release --target x86_64-unknown-linux-musl --target-dir target/fake-programs '
                 f'--features {FEATURES} -p panpak -p panpak-stub')
DEBUG_BUILD = f'cargo build --locked --target x86_64-unknown-linux-musl --features {FEATURES} -p panpak -p panpak-stub'


def require(bin_dir):
    """`bin_dir` when its panpak and panpak-stub read the folder of fake programs; else the test stops and says how to build them."""
    build = RELEASE_BUILD if Path(bin_dir) == RELEASE else DEBUG_BUILD
    for name in ('panpak', 'panpak-stub'):
        f = Path(bin_dir) / name
        if not f.is_file() or b'PANPAK_TEST_TOOLS_DIR' not in f.read_bytes():
            sys.exit(f'{f} is not a build that reads a folder of fake programs; make it with: {build}')
    return Path(bin_dir)


def folder(path):
    """A folder for fake programs at `path`: made if missing, owned by this user, writable by this user only."""
    path = Path(path)
    path.mkdir(parents=True, exist_ok=True)
    os.chmod(path, 0o755)
    return path


def program(path, text):
    """A fake program at `path` with the script `text`, executable and writable by this user only."""
    path = Path(path)
    path.write_text(text)
    os.chmod(path, 0o755)
    return path
