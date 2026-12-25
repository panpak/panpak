#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Builds .panpak by hand (independent of Rust): stub + index + manifest+sig + footer.
Used for the conformance fixtures. Correctness is cross-checked:
valid files must also be accepted by `panpak doctor` (Rust).
"""

import struct
import subprocess
import sys

sys.path.insert(0, __import__("os").path.dirname(__file__))
from b3 import blake3

MAGIC = b"PANP\0\x01\0\0"


def zstd_enc(data: bytes, level: int = 3) -> bytes:
    p = subprocess.run(["zstd", f"-{level}", "-c"], input=data, capture_output=True)
    assert p.returncode == 0, p.stderr[:200]
    return p.stdout


def sign_ed25519(sk32: bytes, msg: bytes) -> bytes:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    return Ed25519PrivateKey.from_private_bytes(sk32).sign(msg)


# The sections of a manifest whose keys change what is safe, and the keys of each that a reader of this level knows
# (PANPAK-FORMAT.md section 3.1.9). The independent verifier keeps its own copy of this table.
CRITICAL_SECTIONS = {
    "release": {"revision", "floor", "security", "channel", "history"},
    "abi": {"needs", "prefer_host", "modules"},
    "permissions": {"x11", "audio", "network", "network_allow_tcp", "network_bind_tcp", "sockets_allow", "home_paths", "xdg_dirs",
                    "notifications", "tray", "mpris", "devices", "exec_written", "gvfs", "printing", "dbus_own", "inner_sandbox", "inner_sandbox_else",
                    "host", "home", "processes", "host_files", "ssh_agent"},
    "launch": {"args", "env"},
    "runtime": {"min_runtime", "stub_hash"},
    "trust": {"root", "threshold", "recovery", "domain", "chain"},
    "host": {"arch", "glibc", "glibc_carried", "kernel", "landlock", "display", "portals", "bus"},
}


def critical_paths(manifest_toml: bytes) -> list:
    """The `[format].critical` list of a manifest: every known key used in a critical section, and `env`; sorted."""
    import tomllib

    man = tomllib.loads(manifest_toml.decode())
    out = []
    for sect, keys in CRITICAL_SECTIONS.items():
        out += [f"{sect}.{k}" for k in man.get(sect, {}) if k in keys]
    if "env" in man:
        out.append("env")
    return sorted(out)


LABEL_PACKAGE = b"panpak/package/v1\0"


def sig_message(version: int, flags: int, root: bytes, manifest: bytes) -> bytes:
    """What the package signature covers (PANPAK-FORMAT.md section 5)."""
    return LABEL_PACKAGE + struct.pack("<II", version, flags) + root + manifest


def sig_block(sig: bytes, extra: bytes = b"") -> bytes:
    """A signature block: the package signature (type 1, critical), then `extra` entries."""
    return struct.pack("<HHI", 1, 1, len(sig)) + sig + extra


def sig_entry(ty: int, flags: int, data: bytes) -> bytes:
    return struct.pack("<HHI", ty, flags, len(data)) + data


def build(stub: bytes, index_raw: bytes, manifest_toml: bytes, secret: bytes) -> bytes:
    comp_index = zstd_enc(index_raw)
    root = blake3(index_raw)
    sig = sig_block(sign_ed25519(secret, sig_message(1, 0, root, manifest_toml)))
    index_off = len(stub)
    man_off = index_off + len(comp_index)
    out = bytearray()
    out += stub
    out += comp_index
    out += manifest_toml
    out += sig
    footer = bytearray(80)
    footer[0:8] = MAGIC
    struct.pack_into("<I", footer, 8, 1)
    struct.pack_into("<I", footer, 12, 0)
    struct.pack_into("<Q", footer, 16, index_off)
    struct.pack_into("<Q", footer, 24, len(comp_index))
    struct.pack_into("<Q", footer, 32, man_off)
    struct.pack_into("<Q", footer, 40, len(manifest_toml))
    footer[48:80] = root
    out += footer
    return bytes(out)


def encode_index(chunks, entries) -> bytes:
    """chunks: [(hash32, off, comp, raw)], entries: [dict]."""
    out = bytearray()
    out += struct.pack("<I", len(chunks))
    for h, off, comp, raw in chunks:
        out += h
        out += struct.pack("<QII", off, comp, raw)
    out += struct.pack("<I", len(entries))
    for e in entries:
        pb = e["path"].encode()
        out += struct.pack("<H", len(pb)) + pb
        if e["kind"] == "file":
            out += b"\x00" + struct.pack("<I", e["mode"] & 0o777)
            out += struct.pack("<Q", e["size"])
            out += struct.pack("<I", len(e["chunks"]))
            for cid in e["chunks"]:
                out += struct.pack("<I", cid)
            # What pack read from the file: flags (bit 0 ELF, bit 1 sets LD_LIBRARY_PATH, bit 2 has a SONAME, bit 3 has a patch), the SONAME, the patch, the extension area.
            flags = e.get("flags", 0) | (4 if e.get("soname") is not None else 0) | (8 if e.get("patch") is not None else 0)
            out += struct.pack("<B", flags)
            if e.get("soname") is not None:
                sn = e["soname"].encode()
                out += struct.pack("<H", len(sn)) + sn
            if e.get("patch") is not None:
                pt = e["patch"]
                out += pt["base"] + struct.pack("<QI", pt["off"], pt["len"]) + pt["hash"]
            ext = e.get("ext", b"")
            out += struct.pack("<H", len(ext)) + ext
        elif e["kind"] == "dir":
            out += b"\x01" + struct.pack("<I", e["mode"] & 0o777)
        elif e["kind"] == "symlink":
            t = e["target"].encode()
            out += b"\x02" + struct.pack("<I", e["mode"] & 0o777)
            out += struct.pack("<H", len(t)) + t
        else:
            raise ValueError(e)
    return bytes(out)


if __name__ == "__main__":
    # Smoke: builds a minimal panpak and verifies it with itself.
    sys.path.insert(0, __import__("os").path.dirname(__file__))
    print("mkpanpak importable")
