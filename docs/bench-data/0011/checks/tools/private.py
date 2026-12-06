#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Which symbols of version GLIBC_PRIVATE (and which GLIBC_ versions) the gconv modules of one glibc ask of libc.so.6, and whether another libc.so.6 defines them.
Usage: private.py GCONV_DIR LIBC_SO. Runs readelf with LC_ALL=C."""
import os, subprocess, sys
from collections import defaultdict
ENV = dict(os.environ, LC_ALL='C')
def syms(path):
    out = subprocess.run(['readelf', '-W', '--dyn-syms', path], env=ENV, capture_output=True, text=True).stdout
    und, defs = [], set()
    for line in out.splitlines():
        f = line.split()
        if len(f) < 8 or not f[0].endswith(':'):
            continue
        name = f[7].split(' (')[0]
        sym, _, ver = name.replace('@@', '@').partition('@')
        (und.append((sym, ver)) if f[6] == 'UND' else defs.add((sym, ver)))
    return und, defs
gdir, libc = sys.argv[1], sys.argv[2]
_, have = syms(libc)
asked = defaultdict(set)
mods = sorted(m for m in os.listdir(gdir) if m.endswith('.so'))
for m in mods:
    und, _ = syms(os.path.join(gdir, m))
    for s, v in und:
        if v.startswith('GLIBC_'):
            asked[(s, v)].add(m)
print(f'modules: {len(mods)} in {gdir}\nlibc: {libc}')
versions = sorted({v for _, v in asked})
print('versions asked:', ', '.join(versions))
missing = 0
for (s, v), ms in sorted(asked.items()):
    ok = (s, v) in have
    missing += not ok
    if v == 'GLIBC_PRIVATE' or not ok:
        print(f'  {s}@{v}: asked by {len(ms)} modules; {"defined" if ok else "MISSING"} in the other libc')
print(f'symbols asked: {len(asked)}; missing in the other libc: {missing}')
