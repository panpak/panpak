#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Rewrite, in a copy of libc.so.6, the compiled gconv folder and the path of its cache to another folder, padded with NUL (the file keeps its size).
Usage: rewrite_gconv.py IN OUT NEWDIR. For the test of remedy B only; NEWDIR must be at most as long as the old folder."""
import sys
src, dst, new = sys.argv[1], sys.argv[2], sys.argv[3].encode()
data = bytearray(open(src, 'rb').read())
old = b'/usr/lib/x86_64-linux-gnu/gconv'
for o, n in ((old + b'/gconv-modules.cache\0', new + b'/gconv-modules.cache'), (old + b'\0', new)):
    assert len(n) < len(o), (n, o)
    i = data.find(o)
    assert i >= 0 and data.find(o, i + 1) < 0, o
    data[i:i + len(o)] = n + b'\0' * (len(o) - len(n))
    print(f'{o[:-1].decode()} -> {n.decode()} at {i}')
open(dst, 'wb').write(data)
