#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak install <address>` by ranges, and no blob that the store has is downloaded again (PANPAK-FORMAT.md section 6.3).

Two apps share three large files (as two GTK apps of one image share GTK, GLib and their translations). Checked:
- an install from an address makes the app as an install from the file does, and does not download the program at the start of the package;
- a second app from an address downloads only what the store does not have (its own file), not the shared files;
- the same files and version published again (another revision): a record of its own, as from a file;
- a blob of the store that is damaged: the install downloads the chunks of that file and makes it right (never worse than a whole download);
- an update does not download a file that another app has put in the store, and makes it right when that blob is damaged;
- a package of another key than the expected one: nothing is written in the store;
- a server without ranges: nothing is installed;
- the question of full access is named at the end, and only for an app that can have it.
Build release binaries BEFORE invoking this test. Uses an isolated HOME/store.
"""
import json
import os
from pathlib import Path
import random
import re
import socket
import subprocess
import sys
import tempfile
import time

import isolation
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/x86_64-unknown-linux-musl/release"
SHARED = 300000
OWN = 40000
PUBLIC = Ed25519PrivateKey.from_private_bytes(bytes([41]) * 32).public_key().public_bytes_raw().hex()


def run(args, env, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=60)
    if ok:
        assert p.returncode == 0, p.stdout + p.stderr
    else:
        assert p.returncode != 0, p.stdout
    return p


def data(seed, n):
    """Bytes that do not compress, the same for the same seed."""
    return random.Random(seed).randbytes(n)


def package(tmp, env, app, version, port, files, more=""):
    """A package of `app` with `files` (name -> bytes), signed with the test key, its update address on `port`."""
    tree = tmp / f"tree-{app}-{version}"
    tree.mkdir()
    (tree / "hello").write_text("#!/bin/sh\nexit 0\n")
    (tree / "hello").chmod(0o755)
    (tree / "panpak.toml").write_text(f'[app]\nid="org.example.{app}"\nname="{app}"\nversion="{version}"\nentry="hello"\n'
                                       f'[update]\nkey="ed25519:{PUBLIC}"\n{more}')
    for name, body in files.items():
        (tree / name).write_bytes(body)
    out = tmp / f"{app}-{version}.panpak"
    run([BIN / "panpak", "pack", tree, "--stub", BIN / "panpak-stub", "--secret-file", tmp / "secret.key", "-o", tmp / "packed.panpak"], env)
    revision = int(version.split(".")[-1]) + 1
    run([BIN / "panpak", "resign", tmp / "packed.panpak", "--secret-file", tmp / "secret.key", "--id", f"org.example.{app}", "--version", version,
         "--revision", str(revision), "--update-url", f"http://127.0.0.1:{port}/{app}.panpak", "-o", out], env)
    return out


def downloaded(log):
    rows = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
    log.unlink(missing_ok=True)
    return sum(r["bytes"] for r in rows)


def install_url(env, app, ok=True, mode_note=""):
    return run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", "--allow-insecure-http", "--timeout", "5",
                f"http://127.0.0.1:{env['PORT']}/{app}.panpak"], env, ok=ok)


def tree_of(store, app):
    rec = (store / f"apps/org.example.{app}/current").resolve()
    return store / "trees" / rec.read_bytes()[-32:].hex()


def serve(tmp, env, mode):
    server = subprocess.Popen([sys.executable, ROOT / "tests/range_server.py", tmp / "www", env["PORT"], mode], env=env,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(0.3)
    return server


def fresh_home(tmp, name, port, log):
    home = tmp / name
    home.mkdir()
    isolation.require_isolated_home(home, tmp)
    return dict(os.environ, HOME=str(home), XDG_CONFIG_HOME=str(home / 'config'), XDG_CACHE_HOME=str(home / 'cache'), XDG_DATA_HOME=str(home / "data"), PANPAK_NO_BACKGROUND="1", PANPAK_RANGE_LOG=str(log), PORT=str(port)), home / "data/panpak"


def main():
    with tempfile.TemporaryDirectory(prefix="panpak-install-url-") as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        sock = socket.socket()
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        sock.close()
        log = tmp / "ranges.jsonl"
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / "data"), PANPAK_NO_BACKGROUND="1")
        (tmp / "secret.key").write_text((bytes([41]) * 32).hex() + "\n")
        (tmp / "secret.key").chmod(0o600)
        shared = {f"shared{i}": data(i, SHARED) for i in range(3)}
        extra = data(99, SHARED)
        www = tmp / "www"
        www.mkdir()
        a1 = package(tmp, env, "a", "1.0", port, dict(shared, own_a=data(10, OWN)))
        b1 = package(tmp, env, "b", "1.0", port, dict(shared, own_b=data(11, OWN), extra=extra))
        a2 = package(tmp, env, "a", "1.1", port, dict(shared, own_a=data(10, OWN), extra=extra))
        for src, name in ((a1, "a"), (b1, "b")):
            (www / f"{name}.panpak").write_bytes(src.read_bytes())
        results = {}

        # 1. The first app from an address, on an empty store: as from the file, without the program at the start of the package.
        server = serve(tmp, dict(env, PORT=str(port), PANPAK_RANGE_LOG=str(log)), "normal")
        try:
            env1, store1 = fresh_home(tmp, "one", port, log)
            out = install_url(env1, "a")
            got = downloaded(log)
            results["first_app_downloaded"] = got
            results["first_app_package"] = a1.stat().st_size
            assert got < a1.stat().st_size, (got, a1.stat().st_size)
            assert got > 3 * SHARED + OWN, got
            assert re.search(r"^downloaded \d+ of \d+ \(\d+ files were already on this computer\)$", out.stdout, re.M), out.stdout
            tree = tree_of(store1, "a")
            assert (tree / ".complete").exists()
            assert (tree / "shared1").read_bytes() == shared["shared1"]
            assert (tree / "own_a").read_bytes() == data(10, OWN)
            assert not (store1 / "staging").exists() or not any((store1 / "staging").iterdir()), "the download folder is gone"
            run([BIN / "panpak", "verify", "org.example.a"], env1)

            # 2. The second app from an address: only its own files come, the shared ones are taken from the store.
            install_url(env1, "b")
            got = downloaded(log)
            results["second_app_downloaded"] = got
            results["second_app_package"] = b1.stat().st_size
            assert got < 2 * OWN + SHARED + 20000, got
            assert got > SHARED + OWN, got
            tb = tree_of(store1, "b")
            assert (tb / "shared0").stat().st_ino == (tree / "shared0").stat().st_ino, "one blob for the two apps"
            assert (tb / "extra").read_bytes() == extra
            run([BIN / "panpak", "verify", "org.example.b"], env1)

            # 2b. The same files and version published again with a higher revision: another record, beside the first one, which stays as it is (the installed
            # version must follow the manifest that was accepted, and only a link moves).
            rec = (store1 / "apps/org.example.b/current").resolve()
            old_rec = rec.read_bytes()
            run([BIN / "panpak", "resign", b1, "--secret-file", tmp / "secret.key", "--id", "org.example.b", "--version", "1.0", "--revision", "7",
                 "--update-url", f"http://127.0.0.1:{port}/b.panpak", "-o", www / "b.panpak"], env)
            install_url(env1, "b")
            downloaded(log)
            now = (store1 / "apps/org.example.b/current").resolve()
            assert now != rec and now.name.startswith(rec.name.removesuffix(".rec") + "@"), now
            assert rec.read_bytes() == old_rec and (store1 / "apps/org.example.b/previous").resolve() == rec, "the version before, unchanged"
            assert b"revision = 7" in now.read_bytes(), "the manifest that was accepted"
            run([BIN / "panpak", "verify", "org.example.b"], env1)
            (www / "b.panpak").write_bytes(b1.read_bytes())

            # 3. A damaged blob of the store: the install of an app that needs it downloads the chunks of that file and makes it right.
            env3, store3 = fresh_home(tmp, "three", port, log)
            install_url(env3, "a")
            downloaded(log)
            victim = tree_of(store3, "a") / "shared2"
            original = victim.read_bytes()
            victim.chmod(0o644)
            victim.write_bytes(bytes([original[0] ^ 255]) + original[1:])
            victim.chmod(0o444)
            install_url(env3, "b")
            got = downloaded(log)
            results["second_app_with_a_damaged_blob"] = got
            assert got > 2 * SHARED, got
            assert (tree_of(store3, "b") / "shared2").read_bytes() == shared["shared2"]
            run([BIN / "panpak", "verify", "org.example.b"], env3)
        finally:
            server.terminate()
            server.wait(timeout=5)

        # 4. An update does not download a file that another app has put in the store (`extra`, of b, is new in a 1.1).
        env4, store4 = fresh_home(tmp, "four", port, log)
        run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", a1], env4)
        run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", b1], env4)
        (www / "a.panpak").write_bytes(a2.read_bytes())
        server = serve(tmp, dict(env4, PANPAK_RANGE_LOG=str(log)), "normal")
        try:
            out = run([BIN / "panpak", "update", "--allow-insecure-http", "--timeout", "5", "org.example.a"], env4)
            got = downloaded(log)
            results["update_with_the_file_of_another_app"] = got
            assert got < SHARED, got
            assert "files were already on this computer" in out.stdout, out.stdout
            assert (tree_of(store4, "a") / "extra").read_bytes() == extra
            # 4b. The same, with the blob of `extra` damaged in the tree of b: the update downloads the chunks of `extra` and makes it right.
            env4b, store4b = fresh_home(tmp, "four-b", port, log)
            (www / "a.panpak").write_bytes(a1.read_bytes())
            run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", a1], env4b)
            run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", b1], env4b)
            (www / "a.panpak").write_bytes(a2.read_bytes())
            victim = tree_of(store4b, "b") / "extra"
            victim.chmod(0o644)
            victim.write_bytes(bytes([extra[0] ^ 255]) + extra[1:])
            victim.chmod(0o444)
            downloaded(log)
            run([BIN / "panpak", "update", "--allow-insecure-http", "--timeout", "5", "org.example.a"], env4b)
            got = downloaded(log)
            results["update_with_a_damaged_blob_of_another_app"] = got
            assert got > SHARED, got
            assert (tree_of(store4b, "a") / "extra").read_bytes() == extra
            run([BIN / "panpak", "verify", "org.example.a"], env4b)
        finally:
            server.terminate()
            server.wait(timeout=5)

        # 5. A package from an address whose key is not the expected one: refused before anything is written in the store.
        (www / "b.panpak").write_bytes(b1.read_bytes())
        envk, storek = fresh_home(tmp, "wrong-key", port, log)
        server = serve(tmp, dict(envk, PANPAK_RANGE_LOG=str(log)), "normal")
        try:
            other = "ed25519:" + "ab" * 32
            run([BIN / "panpak", "install", "--yes", "--expect-key", other, "--runtime", BIN / "panpak-stub", "--allow-insecure-http", "--timeout", "5",
                 f"http://127.0.0.1:{port}/b.panpak"], envk, ok=False)
            for d in ("packages", "trees", "staging", "blobs"):
                assert not (storek / d).exists() or not any((storek / d).iterdir()), d
            assert not (storek / "apps/org.example.b/current").exists()
        finally:
            server.terminate()
            server.wait(timeout=5)

        # 6. A server that does not answer ranges: nothing is installed.
        env5, store5 = fresh_home(tmp, "five", port, log)
        server = serve(tmp, dict(env5, PANPAK_RANGE_LOG=str(log)), "norange")
        try:
            install_url(env5, "b", ok=False)
            assert not (store5 / "apps/org.example.b/current").exists()
            assert not any((store5 / "packages").glob("*")) if (store5 / "packages").exists() else True
        finally:
            server.terminate()
            server.wait(timeout=5)

        # 7. An app that asks for full access: from an address its programs are looked at when they are there, and the question is named only where it comes.
        (tmp / "loader.c").write_text("int main(void) { return 0; }\n")
        subprocess.run(["gcc", "-Wl,--dynamic-linker=/t/lib/ld-linux-x86-64.so.2", "-o", tmp / "loader", tmp / "loader.c"], check=True)
        full = '[permissions]\nhost = "always"\n'
        for app, files in (("plain", {}), ("loader", {"prog": (tmp / "loader").read_bytes()})):
            (www / f"{app}.panpak").write_bytes(package(tmp, env, app, "1.0", port, files, full).read_bytes())
        env7, _ = fresh_home(tmp, "seven", port, log)
        server = serve(tmp, dict(env7, PANPAK_RANGE_LOG=str(log)), "normal")
        try:
            for app in ("plain", "loader"):
                said = install_url(env7, app).stdout
                assert "Asks to run with full access" in said, said
                before, _, after = said.partition("installed: org.example.")
                assert "Panpak will ask you" not in before and "To give it" not in before, said
                named = "Panpak will ask you" in after or "panpak allow" in after
                assert named == (app == "plain"), said
            # Again over the installed app: the person has answered already, or will be asked as before.
            run([BIN / "panpak", "allow", "org.example.plain"], env7)
            said = install_url(env7, "plain").stdout
            assert "installed: org.example.plain" in said and "Panpak will ask you" not in said, said
        finally:
            server.terminate()
            server.wait(timeout=5)
        print(json.dumps(results, indent=2))
        print("PASS")


if __name__ == "__main__":
    main()
