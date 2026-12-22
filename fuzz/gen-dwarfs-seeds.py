#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Generate the seeds of fuzz_dwarfs and the DwarFS fixtures of tests/convert_dwarfs.py.

Every image is made by mkdwarfs from small text files that this script writes, as gen-seeds.py does with mksquashfs: no third-party
binary is copied into the repository. mkdwarfs is not packaged by Debian, Ubuntu or Fedora: the seeds in the repository were made with
the static release of DwarFS 0.15.10 (dwarfs-universal-0.15.10-Linux-x86_64, sha256
197ca64cd0e6d3a84b76991bdf237d24aaeaee148821a27743b39e10e7c57c1a, the digest of the GitHub release), run in a throwaway VM.

Usage: python3 fuzz/gen-dwarfs-seeds.py <mkdwarfs command> <output folder>
  e.g. python3 gen-dwarfs-seeds.py "./dwarfs-universal --tool=mkdwarfs" out
The command is split on spaces. The output folder gets one .dwarfs file per seed and a SHA256SUMS.
"""

import hashlib
import os
import shlex
import subprocess
import sys
import tempfile


def tree(root, files, links=(), dirs=()):
    for d in dirs:
        os.makedirs(os.path.join(root, d), exist_ok=True)
    for path, data, mode in files:
        p = os.path.join(root, path)
        os.makedirs(os.path.dirname(p) or root, exist_ok=True)
        with open(p, "wb") as f:
            f.write(data)
        os.chmod(p, mode)
    for path, target in links:
        p = os.path.join(root, path)
        os.makedirs(os.path.dirname(p) or root, exist_ok=True)
        os.symlink(target, p)
    # Fixed times, so that the images do not depend on when they were made.
    for dirpath, dirnames, filenames in os.walk(root, topdown=False):
        for n in filenames + dirnames:
            os.utime(os.path.join(dirpath, n), (1700000000, 1700000000), follow_symlinks=False)
    os.utime(root, (1700000000, 1700000000))


def text(seed, n):
    # Text that compresses but is not all alike, so that the blocks hold several chunks.
    out = bytearray()
    x = seed
    while len(out) < n:
        x = (x * 1103515245 + 12345) & 0x7FFFFFFF
        out += b"line %d of seed %d: %08x\n" % (len(out), seed, x)
    return bytes(out[:n])


APP = dict(
    files=[
        ("AppRun", b"#!/bin/sh\nexec \"$APPDIR/usr/bin/app\" \"$@\"\n", 0o755),
        ("app.desktop", b"[Desktop Entry]\nType=Application\nName=Dwarfs Test\nExec=AppRun\nIcon=app\n", 0o644),
        ("usr/bin/app", b"#!/bin/sh\necho dwarfs-app-ok\n", 0o755),
        ("usr/share/doc/app/README", text(1, 3000), 0o644),
        ("usr/share/doc/app/empty", b"", 0o644),
        ("usr/lib/data.bin", text(2, 40000), 0o644),
    ],
    links=[("usr/lib/data.link", "data.bin"), ("usr/bin/app2", "app")],
    dirs=["usr/share/empty-folder"],
)

# Issue #6 of dwarfs-rs: three files with one content, two pairs, and a unique one; a packed shared_files_table.
SHARED = dict(
    files=[("three/a1", b"A\n", 0o644), ("three/a2", b"A\n", 0o644), ("three/a3", b"A\n", 0o644), ("three/u1", b"U\n", 0o644),
           ("pairs/a1", b"A2\n", 0o644), ("pairs/a2", b"A2\n", 0o644), ("pairs/b1", b"B2\n", 0o644), ("pairs/b2", b"B2\n", 0o644),
           ("pairs/u1", b"U2\n", 0o644)],
)

# Issue #5 of dwarfs-rs: a name that is not UTF-8 (the reader must refuse the image, not panic).
NON_UTF8 = dict(files=[(os.fsdecode(b"caf\xe9.txt"), b"x\n", 0o644), ("plain.txt", b"y\n", 0o644)])

SEEDS = [
    # name, tree, options of mkdwarfs
    ("app-default", APP, []),
    ("app-pack-all", APP, ["--pack-metadata=all,force"]),
    ("app-pack-none", APP, ["--pack-metadata=none"]),
    ("app-small-blocks", APP, ["-S", "12", "--pack-metadata=all,force"]),
    ("app-null", APP, ["-C", "null"]),
    # Nothing compressed, the metadata included: the fuzzer changes the metadata itself, not a zstd stream around it.
    ("app-all-null-packed", APP, ["-C", "null", "--metadata-compression=null", "--schema-compression=null", "--pack-metadata=all,force"]),
    ("app-all-null-unpacked", APP, ["-C", "null", "--metadata-compression=null", "--schema-compression=null", "--pack-metadata=none"]),
    ("shared-all-null-packed", SHARED, ["-C", "null", "--metadata-compression=null", "--schema-compression=null",
                                        "--pack-metadata=shared_files,force"]),
    ("shared-packed", SHARED, ["--pack-metadata=shared_files,force"]),
    ("shared-unpacked", SHARED, ["--pack-metadata=none"]),
    ("non-utf8-name", NON_UTF8, ["--pack-metadata=none"]),
    ("non-utf8-name-packed", NON_UTF8, ["--pack-metadata=all,force"]),
]


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    mk = shlex.split(sys.argv[1])
    out = sys.argv[2]
    os.makedirs(out, exist_ok=True)
    sums = []
    for name, spec, opts in SEEDS:
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "in")
            os.mkdir(root)
            tree(root, spec.get("files", ()), spec.get("links", ()), spec.get("dirs", ()))
            img = os.path.join(out, name + ".dwarfs")
            # zstd unless the seed says otherwise; one worker and fixed options, so that the image is the same at every run.
            cmd = mk + ["-i", root, "-o", img, "--force", "--no-progress", "-N", "1", "--set-owner", "0", "--set-group", "0",
                        "--no-create-timestamp", "--no-history", "--no-metadata-version-history",
                        "--set-time", "1700000000", "--log-level=error"]
            if "-C" not in opts:
                cmd += ["-C", "zstd:level=3"]
            subprocess.run(cmd + opts, check=True)
        with open(img, "rb") as f:
            sums.append("%s  %s\n" % (hashlib.sha256(f.read()).hexdigest(), name + ".dwarfs"))
    with open(os.path.join(out, "SHA256SUMS"), "w") as f:
        f.writelines(sums)
    print("".join(sums), end="")


if __name__ == "__main__":
    main()
