#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The source and the recipe of the package of the Panpak app, from the last commit: `gui/package/make.py <new folder>`.

`panpak build` gives no network to the steps, so the source has the crates inside (`cargo vendor`, at the versions of gui/Cargo.lock). The same commit gives the same bytes with the same cargo and Python.
Then: `panpak build <folder> --source-file <folder>/panpak-app.tar.gz --secret-file <key>`, with the key that is built into panpak (docs/SOURCE-BUILD.md).
"""
import gzip
import hashlib
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tomllib

GUI = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(GUI / 'package'))
import licenses  # noqa: E402


def git(*args):
    return subprocess.run(['git', '-C', GUI, *args], check=True, capture_output=True).stdout


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    if git('status', '--porcelain', '--', '.'):
        sys.exit('gui/ has changes that are not committed: the package is made from a commit')
    out = Path(sys.argv[1])
    out.mkdir(parents=True)
    commit, when = git('log', '-1', '--format=%H %ct').decode().split()
    files = {n: git('show', f'HEAD:./{n}') for n in git('ls-files', '-z', '--', '.').decode().split('\0') if n and not n.startswith('package/')}
    files['LICENSE-MIT'], files['LICENSE-APACHE'] = git('show', 'HEAD:LICENSE-MIT'), git('show', 'HEAD:LICENSE-APACHE')
    files[licenses.NAME] = licenses.text().encode()
    vendor = out / 'vendor'
    config = subprocess.run(['cargo', 'vendor', '--locked', '--manifest-path', GUI / 'Cargo.toml', vendor], check=True, stdout=subprocess.PIPE).stdout.decode()
    files['.cargo/config.toml'] = config.replace(str(vendor), 'vendor').encode()
    for p in sorted(vendor.rglob('*')):
        if p.is_symlink():
            sys.exit(f'{p} is a link: a crate has none')
        if p.is_file():
            files[f'vendor/{p.relative_to(vendor)}'] = p.read_bytes()
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode='w', format=tarfile.PAX_FORMAT) as tar:
        for name in sorted(files):
            info = tarfile.TarInfo(f'panpak-app/{name}')
            info.size, info.mtime, info.mode = len(files[name]), int(when), 0o644
            tar.addfile(info, io.BytesIO(files[name]))
    source = gzip.compress(raw.getvalue(), 6, mtime=0)
    (out / 'panpak-app.tar.gz').write_bytes(source)
    recipe = (GUI / 'package/panpak.toml').read_text()
    version = tomllib.loads(files['Cargo.toml'].decode())['package']['version']
    for mark, value in (('@VERSION@', version), ('@COMMIT@', commit), ('@SHA256@', hashlib.sha256(source).hexdigest()), ('@EPOCH@', when)):
        assert mark in recipe, mark
        recipe = recipe.replace(mark, value)
    (out / 'panpak.toml').write_text(recipe)
    print(f'{out}: the source ({len(source) >> 20} MiB) and the recipe of commit {commit[:12]}')


if __name__ == '__main__':
    main()
