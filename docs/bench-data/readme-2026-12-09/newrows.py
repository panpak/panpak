#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""README round (2026-12-09), the three new rows, Panpak against Flatpak on this computer:
1. disk use after installing Text Editor and qBittorrent (Flatpak: with their runtimes);
2. bytes downloaded for the first app and for the second app (Panpak: two packages built in the same image, installed from an address);
3. the weight of the installed translations (the person's languages, English and Italian here) against every language.

Panpak: the packages that tests/apps/run.py built on main 93ccf9a (run.sh, harness-source), served by tests/range_server.py on 127.0.0.1; the
bytes are the bodies that the server sent (its log), and the line that panpak prints. Flatpak 1.16 of the host, a user installation in an isolated
HOME, from Flathub; the bytes are the bytes received by the network interface (TLS and HTTP headers included), with the noise of an idle minute
written next to them. Each install waits for a 1-minute load under 0.5 (tools/wait-load.sh). Three rounds per side, each in a new HOME.
Usage: newrows.py <results folder> <scratch folder> <rounds>"""
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import time

D = Path("<work>")
W = D / "wt-readme-93ccf9a"
BIN = W / "target/x86_64-unknown-linux-musl/release"
IFACE = "enp1s0"
APPS = [("text-editor", "org.gnome.TextEditor"), ("qbittorrent", "org.qbittorrent.qBittorrent")]
LANG = "it_IT.UTF-8"


def rx():
    for line in Path("/proc/net/dev").read_text().splitlines():
        if line.strip().startswith(IFACE + ":"):
            return int(line.split(":", 1)[1].split()[0])
    raise SystemExit("no interface " + IFACE)


def wait(log, what):
    p = subprocess.run([str(D / "tools/wait-load.sh"), "0.5", "30"], capture_output=True, text=True)
    log.write(f"{what}: {(p.stdout + p.stderr).strip()} loadavg {Path('/proc/loadavg').read_text().strip()}\n")
    log.flush()
    if p.returncode != 0:
        raise SystemExit(f"load time-out before {what}")


def du(path):
    """Apparent bytes and allocated bytes of a folder, each hard link once (one du call)."""
    a = subprocess.run(["du", "-sb", str(path)], capture_output=True, text=True, check=True).stdout.split()[0]
    b = subprocess.run(["du", "-sB1", str(path)], capture_output=True, text=True, check=True).stdout.split()[0]
    return int(a), int(b)


def mo_bytes(root):
    n, total = 0, 0
    seen = set()
    for dirpath, _dirs, files in os.walk(root):
        for f in files:
            if f.endswith(".mo"):
                st = os.lstat(os.path.join(dirpath, f))
                if (st.st_dev, st.st_ino) in seen:
                    continue
                seen.add((st.st_dev, st.st_ino))
                n += 1
                total += st.st_size
    return n, total


def env_for(home):
    home.mkdir(parents=True)
    e = {k: v for k, v in os.environ.items() if not k.startswith(("LC_", "LANGUAGE", "XDG_", "FLATPAK", "PANPAK"))}
    e.update(HOME=str(home), XDG_DATA_HOME=str(home / ".local/share"), XDG_CONFIG_HOME=str(home / ".config"),
             XDG_CACHE_HOME=str(home / ".cache"), XDG_STATE_HOME=str(home / ".local/state"), LANG=LANG,
             PANPAK_NO_BACKGROUND="1")
    return e


def panpak_round(r, out, scratch, pkgs, log, every_language=False):
    tag = f"panpak-{r}" + ("-all" if every_language else "")
    home = scratch / tag
    e = env_for(home)
    www = scratch / f"www-{tag}"
    www.mkdir()
    for name, _id in APPS:
        shutil.copyfile(pkgs[name], www / f"{name}.panpak")
    rlog = scratch / f"ranges-{tag}.jsonl"
    e["PANPAK_RANGE_LOG"] = str(rlog)
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    server = subprocess.Popen([sys.executable, str(W / "tests/range_server.py"), str(www), str(port), "normal"], env=e,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    row = {"side": "panpak", "round": r, "every_language": every_language, "lang": LANG, "apps": []}
    try:
        if every_language:
            p = subprocess.run([str(BIN / "panpak"), "config", "set", "translations.languages", "*"], env=e, capture_output=True, text=True)
            row["config"] = p.stdout + p.stderr
        for name, app_id in APPS:
            wait(log, f"{tag} {name}")
            before = rlog.stat().st_size if rlog.exists() else 0
            t = time.monotonic()
            p = subprocess.run([str(BIN / "panpak"), "install", "--yes", "--trust-first-key", "--runtime", str(BIN / "panpak-stub"),
                                "--allow-insecure-http", f"http://127.0.0.1:{port}/{name}.panpak"], env=e, capture_output=True, text=True,
                               timeout=1800)
            secs = time.monotonic() - t
            lines = rlog.read_text()[before:].splitlines() if rlog.exists() else []
            sent = sum(json.loads(x)["bytes"] for x in lines)
            data = home / ".local/share/panpak"
            trees = data / "trees"
            app = {"app": name, "id": app_id, "rc": p.returncode, "seconds": round(secs, 2), "server_body_bytes": sent,
                   "requests": len(lines), "package_bytes": pkgs[name].stat().st_size, "output": p.stdout + p.stderr,
                   "home_du": du(home), "data_du": du(data)}
            app["mo_in_trees"] = mo_bytes(trees) if trees.exists() else None
            app["langs_files"] = {str(f.relative_to(home)): f.read_text() for f in trees.glob("*.langs")} if trees.exists() else {}
            row["apps"].append(app)
            log.write(f"{tag} {name}: rc={p.returncode} sent={sent} du={app['data_du']}\n")
            log.flush()
            if p.returncode != 0:
                break
    finally:
        server.terminate()
        server.wait()
    (out / f"{tag}.json").write_text(json.dumps(row, indent=1) + "\n")


def flatpak(e, *args, timeout=3600):
    return subprocess.run(["flatpak", "--user", *args], env=e, capture_output=True, text=True, timeout=timeout)


def flatpak_round(r, out, scratch, log):
    tag = f"flatpak-{r}"
    home = scratch / tag
    e = env_for(home)
    e["FLATPAK_USER_DIR"] = str(home / ".local/share/flatpak")
    row = {"side": "flatpak", "round": r, "lang": LANG, "steps": []}
    wait(log, f"{tag} idle")
    a = rx()
    time.sleep(60)
    row["idle_rx_60s"] = rx() - a
    steps = [("remote-add", ["remote-add", "--if-not-exists", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo"]),
             ("languages", ["config", "--set", "languages", "en;it"])]
    steps += [(name, ["install", "-y", "--noninteractive", "flathub", app_id]) for name, app_id in APPS]
    for name, args in steps:
        if name in dict(APPS):
            wait(log, f"{tag} {name}")
        a = rx()
        t = time.monotonic()
        p = flatpak(e, *args)
        secs = time.monotonic() - t
        got = rx() - a
        st = {"step": name, "rc": p.returncode, "seconds": round(secs, 2), "rx_bytes": got, "output": (p.stdout + p.stderr)[-4000:],
              "home_du": du(home), "flatpak_du": du(home / ".local/share/flatpak") if (home / ".local/share/flatpak").exists() else None}
        row["steps"].append(st)
        log.write(f"{tag} {name}: rc={p.returncode} rx={got} du={st['home_du']}\n")
        log.flush()
        if p.returncode != 0:
            break
    fdir = home / ".local/share/flatpak"
    row["list"] = flatpak(e, "list", "--columns=ref,version,size,active").stdout
    row["locale"] = {}
    for kind in ("runtime", "app"):
        base = fdir / kind
        if base.exists():
            for ref in sorted(base.iterdir()):
                if ref.name.endswith(".Locale"):
                    row["locale"][f"{kind}/{ref.name}"] = {"du": du(ref), "mo": mo_bytes(ref)}
    row["mo_all_deployed"] = mo_bytes(fdir) if fdir.exists() else None
    (out / f"{tag}.json").write_text(json.dumps(row, indent=1) + "\n")
    return e


def main():
    out, scratch, rounds = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
    scratch.mkdir(parents=True, exist_ok=True)
    pkgdir = scratch / "harness-source/pkg"
    pkgs = {}
    for name, _id in APPS:
        found = sorted(pkgdir.glob(f"{name}-*.panpak"))
        if len(found) != 1:
            raise SystemExit(f"{name}: {len(found)} packages in {pkgdir}")
        pkgs[name] = found[0]
    new = scratch / "new"
    new.mkdir()
    with open(out / "newrows-log.txt", "a") as log:
        log.write(f"start {time.strftime('%F %T %Z')}; packages: " + ", ".join(f"{k}={v.name} {v.stat().st_size}" for k, v in pkgs.items()) + "\n")
        for k in ("/etc/default/locale", "/etc/locale.conf", f"/var/lib/AccountsService/users/{os.environ.get('USER', '')}"):
            try:
                log.write(f"{k}: " + " | ".join(x for x in Path(k).read_text().splitlines() if "Lang" in x or "LANG" in x) + "\n")
            except OSError as err:
                log.write(f"{k}: {err.strerror}\n")
        e = None
        for r in range(1, rounds + 1):
            panpak_round(r, out, new, pkgs, log)
            e = flatpak_round(r, out, new, log)
        panpak_round(1, out, new, pkgs, log, every_language=True)
        # Every language, Flatpak: the installed size of each Locale extension as Flathub gives it (not downloaded).
        info = {}
        for ref in ("runtime/org.gnome.Platform.Locale/x86_64/51", "runtime/org.kde.Platform.Locale/x86_64/6.11",
                    "runtime/org.gnome.TextEditor.Locale/x86_64/stable", "runtime/org.qbittorrent.qBittorrent.Locale/x86_64/stable"):
            p = flatpak(e, "remote-info", "flathub", ref)
            info[ref] = p.stdout + p.stderr
        (out / "flatpak-locale-remote-info.json").write_text(json.dumps(info, indent=1) + "\n")
        log.write(f"done {time.strftime('%F %T %Z')}\n")


if __name__ == "__main__":
    main()
