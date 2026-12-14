#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The translations by language (PANPAK-FORMAT.md section 7.8): only the languages of the person, and English, are written and downloaded.

A package has the translations of four languages at the root (`share/locale/<L>/LC_MESSAGES/app.mo`: en, eo, pt_BR, tlh). The person uses eo
(`LANGUAGE`). Checked:
- an install from a file writes en and eo, not pt and tlh, and lists them in `trees/<root>.langs`; `verify` does not count the others as missing;
- an install from an address does not download the files of pt and tlh;
- the setting `translations.languages` adds pt, and `repair` downloads only its file;
- the background job adds a language that the person uses now (tlh), from the address of the app; a language that the package does not
  translate (fr) downloads nothing and does not make the tree again;
- an update downloads only the translations of the languages that the tree has;
- a written translation that is damaged is still found by `verify`, and so is a changed file of a language that the list does not name.
Build release binaries BEFORE invoking this test. Uses an isolated HOME/store.
"""
import json
import os
from pathlib import Path
import random
import socket
import subprocess
import sys
import tempfile
import time

import isolation
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/x86_64-unknown-linux-musl/release"
MO = 100000
OWN = 40000
LANGS = ("en", "eo", "pt_BR", "tlh")
APP = "org.example.langs"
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


def mo(lang, version):
    return data(f"{lang}-{version}", MO)


def package(tmp, env, version, port):
    tree = tmp / f"tree-{version}"
    tree.mkdir()
    (tree / "hello").write_text("#!/bin/sh\nexit 0\n")
    (tree / "hello").chmod(0o755)
    (tree / "own").write_bytes(data(f"own-{version}", OWN))
    (tree / "panpak.toml").write_text(f'[app]\nid="{APP}"\nname="Langs"\nversion="{version}"\nentry="hello"\n[update]\nkey="ed25519:{PUBLIC}"\n')
    for lang in LANGS:
        d = tree / "share/locale" / lang / "LC_MESSAGES"
        d.mkdir(parents=True)
        (d / "app.mo").write_bytes(mo(lang, version))
    out = tmp / f"langs-{version}.panpak"
    run([BIN / "panpak", "pack", tree, "--stub", BIN / "panpak-stub", "--secret-file", tmp / "secret.key", "-o", tmp / "packed.panpak"], env)
    revision = int(version.split(".")[-1]) + 1
    run([BIN / "panpak", "resign", tmp / "packed.panpak", "--secret-file", tmp / "secret.key", "--id", APP, "--version", version,
         "--revision", str(revision), "--update-url", f"http://127.0.0.1:{port}/langs.panpak", "-o", out], env)
    return out


def downloaded(log):
    rows = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
    log.unlink(missing_ok=True)
    return sum(r["bytes"] for r in rows)


def tree_of(store):
    rec = (store / f"apps/{APP}/current").resolve()
    return store / "trees" / rec.read_bytes()[-32:].hex()


def written(store):
    tree = tree_of(store)
    return sorted(lang for lang in LANGS if (tree / "share/locale" / lang / "LC_MESSAGES/app.mo").exists())


def listed(store):
    """The groups in `trees/<root>.langs` of the test's languages (the language of the system of this computer may be there too)."""
    tree = tree_of(store)
    groups = (tree.parent / f"{tree.name}.langs").read_text().strip().split(",")
    return ",".join(g for g in groups if g in ("en", "eo", "pt", "tlh"))


def serve(tmp, env):
    server = subprocess.Popen([sys.executable, ROOT / "tests/range_server.py", tmp / "www", env["PORT"], "normal"], env=env,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(0.3)
    return server


def fresh_home(tmp, name, port, log):
    home = tmp / name
    home.mkdir()
    isolation.require_isolated_home(home, tmp)
    env = dict(os.environ, HOME=str(home), XDG_CACHE_HOME=str(home / 'cache'), XDG_DATA_HOME=str(home / "data"), XDG_CONFIG_HOME=str(home / "config"), PANPAK_NO_BACKGROUND="1",
               PANPAK_RANGE_LOG=str(log), PORT=str(port), LANGUAGE="eo", LANG="C.UTF-8")
    for k in ("LC_ALL", "LC_MESSAGES"):
        env.pop(k, None)
    return env, home / "data/panpak"


def install_url(env):
    return run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", "--allow-insecure-http", "--timeout", "5",
                f"http://127.0.0.1:{env['PORT']}/langs.panpak"], env)


def main():
    with tempfile.TemporaryDirectory(prefix="panpak-languages-") as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        sock = socket.socket()
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        sock.close()
        log = tmp / "ranges.jsonl"
        env = dict(os.environ, HOME=str(tmp), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / "data"), XDG_CONFIG_HOME=str(tmp / "config"), PANPAK_NO_BACKGROUND="1")
        (tmp / "secret.key").write_text((bytes([41]) * 32).hex() + "\n")
        (tmp / "secret.key").chmod(0o600)
        v1 = package(tmp, env, "1.0", port)
        v2 = package(tmp, env, "1.1", port)
        www = tmp / "www"
        www.mkdir()
        (www / "langs.panpak").write_bytes(v1.read_bytes())
        results = {"package": v1.stat().st_size}

        # 1. From a file: en and eo are written, the others are not, and are not missing for `verify`.
        envf, storef = fresh_home(tmp, "file", port, log)
        run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", v1], envf)
        assert written(storef) == ["en", "eo"], written(storef)
        assert listed(storef) == "en,eo", listed(storef)
        assert (tree_of(storef) / "own").read_bytes() == data("own-1.0", OWN)
        run([BIN / "panpak", "verify", APP], envf)
        # 1b. A written translation that is damaged is still found.
        victim = tree_of(storef) / "share/locale/eo/LC_MESSAGES/app.mo"
        victim.chmod(0o644)
        victim.write_bytes(b"x" + victim.read_bytes()[1:])
        out = run([BIN / "panpak", "verify", APP], envf, ok=False)
        assert "app.mo" in out.stdout + out.stderr, out.stdout + out.stderr

        # 1c. A file of a group that the list does not name, but that is there: checked like any other (the list is not signed).
        envc, storec = fresh_home(tmp, "file-extra", port, log)
        run([BIN / "panpak", "install", "--yes", "--trust-first-key", "--runtime", BIN / "panpak-stub", v1], envc)
        tree = tree_of(storec)
        extra = tree / "share/locale/tlh/LC_MESSAGES"
        assert extra.is_dir() and not (extra / "app.mo").exists(), "the folders are written, the file is not"
        extra.chmod(0o755)
        (extra / "app.mo").write_bytes(mo("tlh", "1.0"))
        run([BIN / "panpak", "verify", APP], envc)
        (extra / "app.mo").write_bytes(b"x" + mo("tlh", "1.0")[1:])
        out = run([BIN / "panpak", "verify", APP], envc, ok=False)
        assert "tlh" in out.stdout + out.stderr, out.stdout + out.stderr

        server = serve(tmp, dict(env, PORT=str(port), PANPAK_RANGE_LOG=str(log)))
        try:
            # 2. From an address: the files of pt and tlh are not downloaded.
            envu, storeu = fresh_home(tmp, "url", port, log)
            install_url(envu)
            got = downloaded(log)
            results["install_from_an_address"] = got
            assert written(storeu) == ["en", "eo"], written(storeu)
            assert 2 * MO + OWN < got < 3 * MO + OWN, got
            run([BIN / "panpak", "verify", APP], envu)

            # 3. A language set by the person: `repair` downloads only its file.
            run([BIN / "panpak", "config", "set", "translations.languages", "eo;pt"], envu)
            out = run([BIN / "panpak", "repair", "--allow-insecure-http", "--timeout", "5", APP], envu)
            assert "Langs: translations added for pt\n" in out.stdout, out.stdout
            got = downloaded(log)
            results["repair_adds_a_language"] = got
            assert "translations" in out.stdout, out.stdout
            assert written(storeu) == ["en", "eo", "pt_BR"], written(storeu)
            assert listed(storeu) == "en,eo,pt", listed(storeu)
            assert MO <= got < 2 * MO, got
            run([BIN / "panpak", "verify", APP], envu)
            run([BIN / "panpak", "config", "set", "translations.languages", "default"], envu)

            # 4. The background job adds a language that the person uses now.
            envb = dict(envu, LANGUAGE="tlh:eo")
            run([BIN / "panpak", "background", "--force", "--allow-insecure-http", APP], envb)
            got = downloaded(log)
            results["background_adds_a_language"] = got
            assert written(storeu) == ["en", "eo", "pt_BR", "tlh"], written(storeu)
            assert MO <= got < 2 * MO + 20000, got
            run([BIN / "panpak", "verify", APP], envb)

            # 4b. A language that the package does not translate is not missing: nothing is downloaded, the tree is not made again.
            envn = dict(envu, LANGUAGE="fr:tlh:eo")
            before = tree_of(storeu).stat().st_ino
            out = run([BIN / "panpak", "repair", "--allow-insecure-http", "--timeout", "5", APP], envn)
            assert "nothing to repair" in out.stdout, out.stdout
            run([BIN / "panpak", "background", "--force", "--allow-insecure-http", APP], envn)
            assert downloaded(log) < 20000
            assert tree_of(storeu).stat().st_ino == before, "the tree is the same"

            # 5. An update downloads only the translations of the languages of the tree (en and eo here, every file changed).
            envd, stored = fresh_home(tmp, "update", port, log)
            install_url(envd)
            downloaded(log)
            (www / "langs.panpak").write_bytes(v2.read_bytes())
            run([BIN / "panpak", "update", "--yes", "--allow-insecure-http", "--timeout", "5", APP], envd)
            got = downloaded(log)
            results["update"] = got
            assert written(stored) == ["en", "eo"], written(stored)
            assert (tree_of(stored) / "share/locale/eo/LC_MESSAGES/app.mo").read_bytes() == mo("eo", "1.1")
            assert 2 * MO + OWN < got < 3 * MO + OWN, got
            run([BIN / "panpak", "verify", APP], envd)
        finally:
            server.terminate()
            server.wait(timeout=5)
        print(json.dumps(results, indent=2))
        print("PASS")


if __name__ == "__main__":
    main()
