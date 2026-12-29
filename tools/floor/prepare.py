#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Prepare what the floor check of the CI needs (decision 0011, D3): the libraries of the floor systems, the package to check and the libc.so.6 of
the glibc family. Only preparation: the check itself is `panpak floor-check`, which runs the code of the start.

  prepare.py systems <out>         the floor systems, one folder each (<out>/<name>), with what <out>/<name>.meta holds: the installed packages
                                   and the first line of `ldd --version`
  prepare.py systems <out> --write-lists
                                   the same, and write the lists of installed packages next to this script (to change a snapshot or a package)
  prepare.py package <out>         the tree of the test package (tests/floor/probe.c built in the debian-13 build image), to pack
  prepare.py family-libc <out>     <out>/libc.so.6 of debian-14, from the libc6 package checked against its SHA-256
  prepare.py recipe <out>          <out>/recipe/panpak.toml, a recipe that builds tests/floor/probe.c in the debian-14 build image (or --image), and
                                   <out>/probe.tar.gz, its source, for `panpak build --source-file` (the family and the interpreters are made
                                   by panpak build, PANPAK-FORMAT.md §7.4 and §7.7)

Every floor system is a container image fixed by its digest; its packages come from a snapshot of the archive at a fixed date (Ubuntu and Debian)
or from the repository of a fixed AlmaLinux release, and the packages installed must be exactly the ones of the list kept here. A snapshot that
does not answer is said as such ("snapshot not reachable: <url>", exit 3), not as a problem of the package. Needs docker; the programs whose output is
read run with LC_ALL=C.
"""
import argparse
import gzip
import hashlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import urllib.request

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ENV = dict(os.environ, LC_ALL='C')
# The certificates of the machine, given to the containers: the images have none, and apt needs them for the snapshots (https).
CA = '/etc/ssl/certs/ca-certificates.crt'

# The libraries that Panpak takes from the system (the list "only from the system" and libglvnd, PANPAK-FORMAT.md §7) with the Mesa drivers.
APT_PACKAGES = [
    'libc6', 'libdrm2', 'libdrm-amdgpu1', 'libdrm-intel1', 'libdrm-nouveau2', 'libdrm-radeon1', 'libgbm1', 'libvulkan1', 'libwayland-client0',
    'libwayland-cursor0', 'libwayland-egl1', 'libxcb-dri3-0', 'libegl1', 'libgl1', 'libgles1', 'libgles2', 'libglx0', 'libopengl0', 'libglvnd0',
    'libgl1-mesa-dri', 'libegl-mesa0', 'libglx-mesa0', 'mesa-vulkan-drivers',
]
DNF_PACKAGES = [
    'glibc', 'glibc-gconv-extra', 'libdrm', 'mesa-libgbm', 'vulkan-loader', 'libwayland-client', 'libwayland-cursor', 'libwayland-egl', 'libxcb',
    'libglvnd-egl', 'libglvnd-glx', 'libglvnd-gles', 'libglvnd-opengl', 'mesa-dri-drivers', 'mesa-libEGL', 'mesa-libGL', 'mesa-vulkan-drivers',
]
APT_SNAPSHOT = '20261201T000000Z'
ALMA = 'https://repo.almalinux.org/almalinux/10.3'
SYSTEMS = {
    'ubuntu-24.04': {
        'image': 'ubuntu:24.04@sha256:24737cef17f4e22b1977df7d9a05e77c4e28b7da5b8911f8d8ccda136bf3573c',
        'kind': 'apt',
        'probe': f'https://snapshot.ubuntu.com/ubuntu/{APT_SNAPSHOT}/dists/noble/InRelease',
    },
    'debian-13': {
        'image': 'debian:13@sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2',
        'kind': 'apt',
        'probe': f'https://snapshot.debian.org/archive/debian/{APT_SNAPSHOT}/dists/trixie/InRelease',
    },
    'almalinux-10': {
        'image': 'almalinux:10@sha256:ccf217024b3d5e268cc208d1edb384a1edee6359370cf6ea1ecbc42254e57375',
        'kind': 'dnf',
        'probe': f'{ALMA}/BaseOS/x86_64/os/repodata/repomd.xml',
    },
}
# What is copied of a floor system: the library cache, the library folders and the links to them.
COPY = ['etc/ld.so.cache', 'etc/ld.so.conf', 'etc/ld.so.conf.d', 'usr/lib/x86_64-linux-gnu', 'usr/lib64', 'lib', 'lib64']

# The build image debian-13 of `panpak build` (panpak/src/source/image.rs) and the snapshot of its lock.
BUILD_IMAGE = 'debian@sha256:7378260c0a098d27ac206225db5e7d92b8c7c84ea7afccc86eeb513756bbd392'
BUILD_SNAPSHOT = '20261107T000000Z'
BUILD_PACKAGES = ['gcc', 'libc6-dev', 'libwayland-dev', 'libegl-dev']

# libc6 of the debian-14 build image: the snapshot of its lock (image.rs), the file and its SHA-256 from the index of that snapshot.
FAMILY_DEB = 'https://snapshot.debian.org/archive/debian/20261119T000000Z/pool/main/g/glibc/libc6_2.43-7_amd64.deb'
FAMILY_SHA256 = '5c71715c51103beb4fbba9fe9f8dff604af6610dfa71c70bff342f54a7860803'


def reachable(url):
    """Stop with exit 3 when the snapshot or the repository does not answer: a fault of the network, not of the package."""
    try:
        with urllib.request.urlopen(urllib.request.Request(url, method='HEAD'), timeout=60):
            return
    except Exception as e:  # noqa: BLE001: any failure means the same here
        print(f'snapshot not reachable: {url} ({e})', file=sys.stderr)
        sys.exit(3)


def docker(image, script, mounts=()):
    """Run `script` with sh in a new container of `image`; returns its standard output (bytes)."""
    args = ['docker', 'run', '--rm', '-v', f'{CA}:{CA}:ro']
    for src, dst in mounts:
        args += ['-v', f'{src}:{dst}:ro']
    p = subprocess.run(args + [image, 'sh', '-c', script], env=ENV, capture_output=True, timeout=1800)
    if p.returncode != 0:
        sys.stderr.write(p.stderr.decode(errors='replace')[-4000:])
        sys.exit(f'{image}: the container ended with {p.returncode}')
    return p.stdout


def apt_install(snapshot, packages):
    # A snapshot is old by design: the date until which its index is valid has passed.
    o = f'-o Acquire::https::CAInfo={CA} -o Acquire::Retries=3 -o Acquire::Check-Valid-Until=false --snapshot {snapshot}'
    return (f'apt-get -q {o} update >&2 && DEBIAN_FRONTEND=noninteractive apt-get -q -y --no-install-recommends {o} install '
            + ' '.join(packages) + ' >&2')


def system_script(spec, pinned):
    """The script that installs the libraries in a floor system and writes the tar of what is copied, with the metadata, on its output."""
    if spec['kind'] == 'apt':
        install = apt_install(APT_SNAPSHOT, APT_PACKAGES)
        listing = "dpkg-query -W -f '${Package} ${Version}\\n'"
    else:
        repos = ''.join(
            f'printf "[{r}]\\nname={r}\\nbaseurl={ALMA}/{r}/x86_64/os/\\ngpgcheck=1\\ngpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-AlmaLinux-10\\n" '
            f'> /etc/yum.repos.d/{r}.repo; ' for r in ('BaseOS', 'AppStream'))
        # The versions of the list when there is one, so that a newer build in the repository changes nothing.
        names = [f'{n}-{pinned[n]}' if n in pinned else n for n in DNF_PACKAGES]
        install = (f'rm -f /etc/yum.repos.d/*.repo; {repos}dnf -q -y --setopt=install_weak_deps=False install ' + ' '.join(names) + ' >&2')
        listing = "rpm -qa --qf '%{NAME} %{EVR}.%{ARCH}\\n' | grep -v '^gpg-pubkey '"
    copy = ' '.join(COPY)
    return (f'set -e; {install}; mkdir -p /tmp/floor-meta; {listing} | LC_ALL=C sort > /tmp/floor-meta/packages; '
            'LC_ALL=C ldd --version 2>&1 | head -1 > /tmp/floor-meta/ldd; '
            f'cd /; set --; for p in {copy}; do if [ -e "$p" ] || [ -L "$p" ]; then set -- "$@" "$p"; fi; done; '
            'tar -cf - tmp/floor-meta "$@"')


def unpack(data, dest):
    dest.mkdir(parents=True)
    with tarfile.open(fileobj=io.BytesIO(data)) as t:
        t.extractall(dest, filter='tar')


def read_list(path):
    return dict(line.split(' ', 1) for line in path.read_text().splitlines() if line) if path.is_file() else {}


def systems(out, write_lists):
    out.mkdir(parents=True, exist_ok=True)
    failed = False
    for name, spec in SYSTEMS.items():
        reachable(spec['probe'])
        listed = HERE / f'{name}.packages'
        pinned = read_list(listed)
        dest = out / name
        unpack(docker(spec['image'], system_script(spec, pinned)), dest)
        meta = out / f'{name}.meta'
        (dest / 'tmp/floor-meta').rename(meta)
        (dest / 'tmp').rmdir()
        got = (meta / 'packages').read_text()
        print(f'{name}: {len(got.splitlines())} packages, {(meta / "ldd").read_text().strip()}')
        if write_lists:
            listed.write_text(got)
        elif not listed.is_file() or listed.read_text() != got:
            want = set(listed.read_text().splitlines()) if listed.is_file() else set()
            have = set(got.splitlines())
            print(f'the packages of {name} differ from {listed.relative_to(ROOT)}:', file=sys.stderr)
            for line in sorted(want - have):
                print(f'  - {line}', file=sys.stderr)
            for line in sorted(have - want):
                print(f'  + {line}', file=sys.stderr)
            failed = True
    if failed:
        sys.exit(1)


def package(out):
    """The tree of the test package: the program in bin/, built in the debian-13 build image from the snapshot of its lock."""
    reachable(f'https://snapshot.debian.org/archive/debian/{BUILD_SNAPSHOT}/dists/trixie/InRelease')
    src = ROOT / 'tests/floor'
    script = ('set -e; ' + apt_install(BUILD_SNAPSHOT, BUILD_PACKAGES)
              + '; mkdir -p /tmp/tree/bin; gcc -O2 -o /tmp/tree/bin/floor-probe /src/probe.c -lwayland-client -lEGL -lm >&2; '
              'cd /tmp/tree; tar -cf - bin')
    unpack(docker(BUILD_IMAGE, script, mounts=[(src, '/src')]), out)
    (out / 'panpak.toml').write_text('[app]\nid = "org.panpak.FloorProbe"\nname = "Floor probe"\nversion = "1"\nentry = "bin/floor-probe"\n')
    # The links that pack asks for next to the programs (PANPAK-FORMAT.md §7.1): `.panpak-lib-` and 8 hex digits of the BLAKE3 of the id, as
    # pack names them in its message.
    link = '.panpak-lib-3dea679f'
    (out / link).symlink_to('.')
    (out / 'bin' / link).symlink_to('..')
    print(f'package tree: {out}')


def family_libc(out):
    reachable(FAMILY_DEB)
    with urllib.request.urlopen(FAMILY_DEB, timeout=300) as r:
        data = r.read()
    got = hashlib.sha256(data).hexdigest()
    if got != FAMILY_SHA256:
        sys.exit(f'{FAMILY_DEB}: SHA-256 {got}, expected {FAMILY_SHA256}')
    out.mkdir(parents=True, exist_ok=True)
    deb = out / 'libc6.deb'
    deb.write_bytes(data)
    subprocess.run(['dpkg-deb', '-x', str(deb), str(out / 'x')], env=ENV, check=True)
    (out / 'x/usr/lib/x86_64-linux-gnu/libc.so.6').rename(out / 'libc.so.6')
    print(f'family libc.so.6: {out / "libc.so.6"}')


def recipe(out, image):
    """A recipe for `panpak build`: tests/floor/probe.c built in a build image, debian-14 when none is named (on ubuntu-24.04 with the permission that this image is for). The source is a tarball made here, the same bytes
    every time (fixed dates and names), whose SHA-256 the recipe names; `source.url` is never fetched (`--source-file`)."""
    data = (ROOT / 'tests/floor/probe.c').read_bytes()
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode='w', format=tarfile.USTAR_FORMAT) as t:
        info = tarfile.TarInfo('floor-probe/probe.c')
        info.size, info.mtime, info.mode = len(data), 1764547200, 0o644
        t.addfile(info, io.BytesIO(data))
    tarball = gzip.compress(buf.getvalue(), mtime=0)
    (out / 'recipe').mkdir(parents=True, exist_ok=True)
    (out / 'probe.tar.gz').write_bytes(tarball)
    packages = ', '.join(f'"{p}"' for p in BUILD_PACKAGES)
    (out / 'recipe/panpak.toml').write_text(f'''[app]
id = "org.panpak.FloorProbe"
name = "Floor probe"
version = "1"
entry = "bin/floor-probe"

[source]
url = "https://example.invalid/floor-probe.tar.gz"
sha256 = "{hashlib.sha256(tarball).hexdigest()}"

[build]
image = "{image}"
system = "custom"
packages = [{packages}]
jobs = 2
steps = [
  ["mkdir", "-p", "/out/usr/bin"],
  ["gcc", "-O2", "-o", "/out/usr/bin/floor-probe", "/src/probe.c", "-lwayland-client", "-lEGL", "-lm"],
]
''' + ('\n[permissions]\nhost = "on-request"\n' if image == 'ubuntu-24.04' else ''))
    print(f'recipe: {out / "recipe"}, source: {out / "probe.tar.gz"}')


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('what', choices=['systems', 'package', 'family-libc', 'recipe'])
    ap.add_argument('out', type=Path)
    ap.add_argument('--write-lists', action='store_true')
    ap.add_argument('--image', default='debian-14', help='the build image of the recipe')
    a = ap.parse_args()
    {'systems': lambda: systems(a.out, a.write_lists), 'package': lambda: package(a.out), 'family-libc': lambda: family_libc(a.out), 'recipe': lambda: recipe(a.out, a.image)}[a.what]()


if __name__ == '__main__':
    main()
