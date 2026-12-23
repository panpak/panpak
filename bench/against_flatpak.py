#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Disk, bytes downloaded and installed translations of two apps: Panpak against Flatpak, on this computer.

Usage: python3 bench/against_flatpak.py [--rounds 3] [--out DIR] [--work DIR] [--iface NAME] [--every-language] FIRST.panpak SECOND.panpak

Build the release binaries first. FIRST and SECOND are two packages, best built in the same image (`panpak build`, or tests/apps/run.py
--group source, which leaves them in <work>/pkg). Each must have an app id that Flathub has too (`panpak inspect --json`, field `data.id`).

Each round runs in a new isolated HOME below the work folder ($PANPAK_AGAINST_FLATPAK_WORK, default target/against-flatpak), the language of the
session in LANG (default it_IT.UTF-8). Nothing touches your home or your Flatpak installation.
  Panpak:  the two packages served by tests/range_server.py on 127.0.0.1 and installed from that address, the first then the second. Downloaded =
           the bodies that the server sent (its log). The person's languages are what Panpak finds (LANG here).
  Flatpak: a user installation (FLATPAK_USER_DIR in the HOME), Flathub added, `languages` set to English and the language of LANG, then the two apps.
           Downloaded = the bytes received by the network interface during the command (TLS and HTTP headers included); the bytes of an idle minute
           before the round are written beside them.
  Disk:    `du -sb` of the HOME after the two apps (apparent bytes, each hard link once), and `du -sB1` (allocated).
  Translations: the `.mo` files in the trees of Panpak; the Locale extensions that Flatpak installed.
The user installation of Flatpak can use a runtime of the system installation instead of downloading it, which would make its bytes and disk too
small: the script writes what the system installation holds (`flatpak --system list`) in the log; compare it with the `list` of each round.
With --every-language one more Panpak round runs with `translations.languages "*"`, and Flatpak `remote-info` gives the installed size of the Locale
extensions of the two runtimes (they are not downloaded).
Before each install the script waits for a 1-minute load under 0.5 (at most 30 minutes). Each side writes one JSON file per round in --out.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target/x86_64-unknown-linux-musl/release'


def default_iface():
    """The interface of the default route (/proc/net/route)."""
    for line in Path('/proc/net/route').read_text().splitlines()[1:]:
        f = line.split()
        if len(f) > 1 and f[1] == '00000000':
            return f[0]
    raise SystemExit('no default route: give --iface')


def rx(iface):
    for line in Path('/proc/net/dev').read_text().splitlines():
        if line.strip().startswith(iface + ':'):
            return int(line.split(':', 1)[1].split()[0])
    raise SystemExit(f'no interface {iface}')


def wait_load(log, what, limit=0.5, minutes=30):
    start = time.monotonic()
    while True:
        load = float(Path('/proc/loadavg').read_text().split()[0])
        if load < limit:
            break
        if time.monotonic() - start > minutes * 60:
            raise SystemExit(f'load {load} still at or above {limit} after {minutes} minutes, before {what}')
        time.sleep(10)
    log.write(f'{what}: load {Path("/proc/loadavg").read_text().strip()} at {time.strftime("%F %T %Z")}\n')
    log.flush()


def du(path):
    """Apparent bytes and allocated bytes of a folder, each hard link once."""
    a = subprocess.run(['du', '-sb', str(path)], capture_output=True, text=True, check=True).stdout.split()[0]
    b = subprocess.run(['du', '-sB1', str(path)], capture_output=True, text=True, check=True).stdout.split()[0]
    return int(a), int(b)


def mo_bytes(root):
    """Number and bytes of the .mo files below root, each inode once."""
    n, total, seen = 0, 0, set()
    for dirpath, _dirs, files in os.walk(root):
        for f in files:
            if f.endswith('.mo'):
                st = os.lstat(os.path.join(dirpath, f))
                if (st.st_dev, st.st_ino) not in seen:
                    seen.add((st.st_dev, st.st_ino))
                    n += 1
                    total += st.st_size
    return n, total


def env_for(home, lang):
    home.mkdir(parents=True)
    e = {k: v for k, v in os.environ.items() if not k.startswith(('LC_', 'LANGUAGE', 'XDG_', 'FLATPAK', 'PANPAK'))}
    e.update(HOME=str(home), XDG_DATA_HOME=str(home / '.local/share'), XDG_CONFIG_HOME=str(home / '.config'),
             XDG_CACHE_HOME=str(home / '.cache'), XDG_STATE_HOME=str(home / '.local/state'), LANG=lang, LC_ALL='',
             PANPAK_NO_BACKGROUND='1')
    return e


def app_id(pkg, work):
    e = env_for(work / f'inspect-{pkg.stem}', 'C.UTF-8')
    p = subprocess.run([str(BIN / 'panpak'), 'inspect', '--json', '--', str(pkg)], env=e, capture_output=True, text=True)
    if p.returncode != 0:
        raise SystemExit(f'{pkg}: inspect failed: {p.stderr.strip()}')
    return json.loads(p.stdout)['data']['id']


def panpak_round(tag, out, work, apps, lang, log, every_language=False):
    home = work / tag
    e = env_for(home, lang)
    www = work / f'www-{tag}'
    www.mkdir()
    for pkg, _id in apps:
        shutil.copyfile(pkg, www / pkg.name)
    rlog = work / f'ranges-{tag}.jsonl'
    e['PANPAK_RANGE_LOG'] = str(rlog)
    s = socket.socket()
    s.bind(('127.0.0.1', 0))
    port = s.getsockname()[1]
    s.close()
    server = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(www), str(port), 'normal'], env=e,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    row = {'side': 'panpak', 'round': tag, 'every_language': every_language, 'lang': lang, 'apps': []}
    ok = True
    try:
        if every_language:
            p = subprocess.run([str(BIN / 'panpak'), 'config', 'set', 'translations.languages', '*'], env=e, capture_output=True, text=True)
            row['config'] = p.stdout + p.stderr
            if p.returncode != 0:
                raise SystemExit(f'{tag}: config set failed: {row["config"].strip()}')
        for pkg, aid in apps:
            wait_load(log, f'{tag} {aid}')
            before = rlog.stat().st_size if rlog.exists() else 0
            t = time.monotonic()
            p = subprocess.run([str(BIN / 'panpak'), 'install', '--yes', '--trust-first-key', '--runtime', str(BIN / 'panpak-stub'),
                                '--allow-insecure-http', f'http://127.0.0.1:{port}/{pkg.name}'], env=e, capture_output=True, text=True,
                               timeout=1800)
            secs = time.monotonic() - t
            lines = rlog.read_text()[before:].splitlines() if rlog.exists() else []
            sent = sum(json.loads(x)['bytes'] for x in lines)
            data = home / '.local/share/panpak'
            trees = data / 'trees'
            app = {'id': aid, 'package': pkg.name, 'rc': p.returncode, 'seconds': round(secs, 2), 'server_body_bytes': sent,
                   'requests': len(lines), 'package_bytes': pkg.stat().st_size, 'output': p.stdout + p.stderr,
                   'home_du': du(home), 'data_du': du(data) if data.exists() else None,
                   'mo_in_trees': mo_bytes(trees) if trees.exists() else None,
                   'langs_files': {str(f.relative_to(home)): f.read_text() for f in trees.glob('*.langs')} if trees.exists() else {}}
            row['apps'].append(app)
            log.write(f'{tag} {aid}: rc={p.returncode} sent={sent} home_du={app["home_du"]}\n')
            log.flush()
            if p.returncode != 0:
                ok = False
                break
    finally:
        server.terminate()
        server.wait()
    (out / f'{tag}.json').write_text(json.dumps(row, indent=1) + '\n')
    return ok


def flatpak(e, *args, timeout=3600):
    return subprocess.run(['flatpak', '--user', *args], env=e, capture_output=True, text=True, timeout=timeout)


def flatpak_round(tag, out, work, apps, lang, iface, log):
    home = work / tag
    e = env_for(home, lang)
    fdir = home / '.local/share/flatpak'
    e['FLATPAK_USER_DIR'] = str(fdir)
    row = {'side': 'flatpak', 'round': tag, 'lang': lang, 'iface': iface, 'steps': []}
    wait_load(log, f'{tag} idle')
    a = rx(iface)
    time.sleep(60)
    row['idle_rx_60s'] = rx(iface) - a
    langs = 'en' if lang.split('_')[0] in ('C', 'en') else f'en;{lang.split("_")[0]}'
    steps = [('remote-add', ['remote-add', '--if-not-exists', 'flathub', 'https://dl.flathub.org/repo/flathub.flatpakrepo'], False),
             ('languages', ['config', '--set', 'languages', langs], False)]
    steps += [(aid, ['install', '-y', '--noninteractive', 'flathub', aid], True) for _pkg, aid in apps]
    ok = True
    for name, args, is_app in steps:
        if is_app:
            wait_load(log, f'{tag} {name}')
        a = rx(iface)
        t = time.monotonic()
        p = flatpak(e, *args)
        secs = time.monotonic() - t
        got = rx(iface) - a
        st = {'step': name, 'rc': p.returncode, 'seconds': round(secs, 2), 'rx_bytes': got, 'output': (p.stdout + p.stderr)[-4000:],
              'home_du': du(home), 'flatpak_du': du(fdir) if fdir.exists() else None}
        row['steps'].append(st)
        log.write(f'{tag} {name}: rc={p.returncode} rx={got} home_du={st["home_du"]}\n')
        log.flush()
        if p.returncode != 0:
            ok = False
            break
    row['list'] = flatpak(e, 'list', '--columns=ref,version,size,active').stdout
    row['locale'] = {}
    for kind in ('runtime', 'app'):
        base = fdir / kind
        if base.exists():
            for ref in sorted(base.iterdir()):
                if ref.name.endswith('.Locale'):
                    row['locale'][f'{kind}/{ref.name}'] = {'du': du(ref), 'mo': mo_bytes(ref)}
    row['mo_all_deployed'] = mo_bytes(fdir) if fdir.exists() else None
    (out / f'{tag}.json').write_text(json.dumps(row, indent=1) + '\n')
    return ok, e, row['list']


def main():
    ap = argparse.ArgumentParser(description='Disk, bytes downloaded and translations of two apps: Panpak against Flatpak.')
    ap.add_argument('packages', nargs=2, type=Path, help='the first and the second package')
    ap.add_argument('--rounds', type=int, default=3)
    ap.add_argument('--out', type=Path, default=None, help='folder of the results (default: <work>/results)')
    ap.add_argument('--work', type=Path, default=Path(os.environ.get('PANPAK_AGAINST_FLATPAK_WORK', ROOT / 'target/against-flatpak')))
    ap.add_argument('--iface', default=None, help='network interface that Flatpak downloads through (default: the one of the default route)')
    ap.add_argument('--every-language', action='store_true', help='one more Panpak round with every language, and the sizes Flathub gives')
    a = ap.parse_args()
    if a.rounds < 1:
        ap.error('--rounds must be at least 1')
    for b in ('panpak', 'panpak-stub'):
        if not (BIN / b).is_file():
            raise SystemExit(f'{BIN / b} is missing: build the release binaries first')
    if shutil.which('flatpak') is None:
        raise SystemExit('flatpak is not installed')
    work = a.work.resolve()
    if work.exists() and any(work.iterdir()):
        raise SystemExit(f'{work} is not empty: give a new --work')
    work.mkdir(parents=True, exist_ok=True)
    out = (a.out or work / 'results').resolve()
    out.mkdir(parents=True, exist_ok=True)
    iface = a.iface or default_iface()
    lang = os.environ.get('LANG') or 'it_IT.UTF-8'
    if lang in ('C', 'POSIX', 'C.UTF-8'):
        lang = 'it_IT.UTF-8'
    pkgs = [p.resolve() for p in a.packages]
    apps = [(p, app_id(p, work)) for p in pkgs]
    failed = []
    with open(out / 'log.txt', 'a') as log:
        log.write(f'start {time.strftime("%F %T %Z")}; LANG={lang}; iface={iface}; packages: '
                  + ', '.join(f'{p.name} {p.stat().st_size} ({aid})' for p, aid in apps) + '\n')
        system = subprocess.run(['flatpak', '--system', 'list', '--columns=ref'], capture_output=True, text=True).stdout
        log.write('flatpak --system list:\n' + system)
        e = None
        for r in range(1, a.rounds + 1):
            if not panpak_round(f'panpak-{r}', out, work, apps, lang, log):
                failed.append(f'panpak-{r}')
            ok, e, listing = flatpak_round(f'flatpak-{r}', out, work, apps, lang, iface, log)
            if not ok:
                failed.append(f'flatpak-{r}')
        if a.every_language:
            if not panpak_round('panpak-1-all', out, work, apps, lang, log, every_language=True):
                failed.append('panpak-1-all')
            # The Locale extensions of the runtimes that the last Flatpak round installed, as Flathub gives them (not downloaded).
            refs = sorted({'runtime/' + x.split()[0] for x in listing.splitlines()
                           if x.split() and x.split()[0].split('/')[0].endswith('.Locale')})
            info = {}
            for ref in refs:
                p = flatpak(e, 'remote-info', 'flathub', ref)
                info[ref] = p.stdout + p.stderr
            (out / 'flatpak-locale-remote-info.json').write_text(json.dumps(info, indent=1) + '\n')
        log.write(f'done {time.strftime("%F %T %Z")}\n')
    print(f'results in {out}')
    if failed:
        raise SystemExit('these rounds failed: ' + ', '.join(failed))


if __name__ == '__main__':
    main()
