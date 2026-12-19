# SPDX-License-Identifier: MIT OR Apache-2.0
"""The tests make AppImages from a squashfs image: the image goes after a runtime, an ELF whose table of section headers ends where the image
starts (PANPAK-FORMAT.md §7.9, "The image of the AppImage"). The runtime here is the smallest such ELF: a 64-byte header of an ELF64 with no section, which ends at 64."""
from pathlib import Path
import struct


def header():
    h = bytearray(64)
    h[0:4] = b'\x7fELF'
    h[4], h[5], h[6] = 2, 1, 1  # ELF64, little-endian, version 1
    struct.pack_into('<QHH', h, 0x28, 64, 0, 0)  # e_shoff 64 ...
    struct.pack_into('<HH', h, 0x3a, 64, 0)  # e_shentsize 64, e_shnum 0: the ELF ends at 64
    return bytes(h)


def wrap(image):
    """Put the runtime in front of the squashfs image at `image`, in place."""
    p = Path(image)
    p.write_bytes(header() + p.read_bytes())
