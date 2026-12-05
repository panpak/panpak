#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Night of 4/12 (one-sync prototype): local copy of pclean.py of the update profile. Changes: --no-drop (the host has no sudo rule: warm caches, said
in each row), --idle seconds (60 by default), --one-sync puts PANPAK_PROTO_ONE_SYNC=1 in the environment of the update only, and each row says which.
Earlier: local copy for the update profile (2026-12-02, from the copy of the end of 9e): PROFILE_WRAP puts a prefix before the update command.
Earlier: local copy for the end of 9e (2026-12-02): it adds the CPU time (user, system) and the bytes written (block output x 512) of the update command and the
children it waits for, from getrusage(RUSAGE_CHILDREN).
The bytes of a Panpak update for a person who has only the previous version (PROCEDURE.md, section 11).

Run on the test machine (silverblue-panpak), as the user of the test, **with nothing else installed under Panpak that matters: it changes the real store
and the configuration of Panpak of that user** (or set HOME to an isolated folder for the whole run). It refuses to start when the app is already installed.
Each round: the previous package (`<id>.prev.panpak`) is downloaded with curl into the work folder and installed with `--expect-key`; the caches of the
machine are dropped (the sudoers rule of PROCEDURE.md, section 1: the script stops if the call fails); the script waits for a load average under 0.5; it
counts 60 s of idle traffic on the interface; then `panpak update --yes` from the address in the manifest (the host, HTTPS, range requests), timed, with
the bytes received by the interface and the bytes Panpak says it downloaded.
What it changes outside its work folder: `panpak config set network.ca_file <ca>` (left set; `panpak config set network.ca_file ""` takes it back), the app
installed in the store, and between rounds `panpak remove --purge-data --yes <app>` and `panpak gc` (the app, its data and the blobs no installed version
uses). The downloaded previous packages stay in the work folder (one per round: remove them by hand).
With `PANPAK_DEBUG=1` in the environment the rows also hold the client's lines about the patches. With `--phases`, the update runs under `phases.py`.

Usage: pclean.py --app <id> --key ed25519:<hex> --base-url https://<host>:8443 --ca <ca.pem> [--rounds 3] [--work ~/panpak-bench/upd] [--panpak <bin>] [--variant NAME] [--phases]
"""
import resource, argparse, json, os, re, subprocess, sys, time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def sh(args, timeout=1800, env=None):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=timeout, env=env)


def iface(host):
    return re.search(r'dev (\S+)', sh(['ip', '-o', 'route', 'get', host]).stdout).group(1)


def rx(dev):
    return int(Path(f'/sys/class/net/{dev}/statistics/rx_bytes').read_text())


def du(p):
    return int(sh(['du', '-sb', p]).stdout.split()[0]) if Path(p).exists() else 0


def load():
    return float(Path('/proc/loadavg').read_text().split()[0])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--app', required=True)
    ap.add_argument('--key', required=True, help='the key of the converter (ed25519:<hex>): the install uses --expect-key')
    ap.add_argument('--base-url', required=True, help='the address that serves <id>.prev.panpak (and <id>.panpak, the address in the manifest)')
    ap.add_argument('--ca', required=True, help='the authority of the certificate of serve_https.py')
    ap.add_argument('--rounds', type=int, default=3)
    ap.add_argument('--work', default=str(Path.home() / 'panpak-bench/upd'))
    ap.add_argument('--panpak', default=str(Path.home() / '.local/bin/panpak'))
    ap.add_argument('--variant', default='update', help='the name written in each row and in the folder of each round')
    ap.add_argument('--phases', action='store_true', help='run the update under phases.py (where the time goes)')
    ap.add_argument('--no-drop', action='store_true', help='do not drop the caches (no sudo rule here); the rows say so')
    ap.add_argument('--idle', type=int, default=60)
    ap.add_argument("--one-sync", nargs="?", const="1", default=None, help="PANPAK_PROTO_ONE_SYNC=<1 or 2> for the update command")
    a = ap.parse_args()
    if not re.fullmatch(r'ed25519:[0-9a-f]{64}', a.key):
        sys.exit('--key: not ed25519:<64 lowercase hex>')
    work = Path(a.work)
    work.mkdir(parents=True, exist_ok=True)
    out = work / 'results.jsonl'
    host = re.match(r'https?://([^:/]+)', a.base_url).group(1)
    dev = iface(host)
    store = Path.home() / '.local/share/panpak'
    if a.app in sh([a.panpak, 'list']).stdout.split():
        sys.exit(f'{a.app} is already installed: this script removes it with its data between rounds; remove it first or use an isolated HOME')
    sh([a.panpak, 'config', 'set', 'network.ca_file', a.ca])
    for r in range(1, a.rounds + 1):
        d = work / f'pkgs/{a.variant}-{r}'
        d.mkdir(parents=True, exist_ok=True)
        prev = d / f'{a.app}.prev.panpak'
        p0 = sh(['curl', '-fsS', '--cacert', a.ca, '-o', prev, f'{a.base_url.rstrip("/")}/{a.app}.prev.panpak'])
        p1 = sh([a.panpak, 'install', '--yes', '--expect-key', a.key, prev])
        before = sh([a.panpak, 'list']).stdout
        sh(['sync'])
        if not a.no_drop and sh(['sudo', '-n', '/usr/sbin/sysctl', '-q', 'vm.drop_caches=3']).returncode != 0:
            sys.exit('cannot drop the caches: the sudoers rule of PROCEDURE.md (section 1) is missing; a warm run would not be the measure')
        while load() >= 0.5:
            time.sleep(10)
        l0 = load()
        size0 = du(store)
        q0 = rx(dev)
        time.sleep(a.idle)
        q1 = rx(dev)
        cmd = [a.panpak, 'update', '--yes', '--timeout', '300', a.app]
        if os.environ.get('PROFILE_WRAP'):   # update profile 2026-12-02: a prefix for the update command (strace), with {d} for the folder of the round
            cmd = [w.replace('{d}', str(d)) for w in os.environ['PROFILE_WRAP'].split()] + cmd
        if a.phases:
            cmd = [sys.executable, HERE / 'phases.py', d / 'phases.json', '--', *cmd]
        r0 = rx(dev)
        t = time.monotonic()
        ru0 = resource.getrusage(resource.RUSAGE_CHILDREN)
        env = dict(os.environ)
        env.pop('PANPAK_PROTO_ONE_SYNC', None)
        if a.one_sync:
            env['PANPAK_PROTO_ONE_SYNC'] = a.one_sync
        p = sh(cmd, env=env)
        ru1 = resource.getrusage(resource.RUSAGE_CHILDREN)
        wall = time.monotonic() - t
        r1 = rx(dev)
        text = p.stdout + p.stderr
        m = re.search(r'downloaded bytes: (\d+)', text)
        row = {'app': a.app, 'variant': a.variant, 'one_sync': a.one_sync, 'caches_dropped': not a.no_drop, 'fs': sh(['stat', '-f', '-c', '%T', store]).stdout.strip(), 'round': r, 'date': time.strftime('%Y-%m-%d %H:%M:%S %Z'), 'load_before': l0, 'setup_rc': [p0.returncode, p1.returncode],
               'list_before': before.strip(), 'update_rc': p.returncode, 'rx_bytes': r1 - r0, 'idle_60s_bytes': q1 - q0, 'wall_s': round(wall, 1),
               'reported_bytes': int(m.group(1)) if m else None, 'store_grew_bytes': du(store) - size0, 'cpu_user_s': round(ru1.ru_utime - ru0.ru_utime, 2), 'cpu_sys_s': round(ru1.ru_stime - ru0.ru_stime, 2), 'written_bytes': (ru1.ru_oublock - ru0.ru_oublock) * 512, 'list_after': sh([a.panpak, 'list']).stdout.strip(),
               'debug': os.environ.get('PANPAK_DEBUG') == '1', 'patch_lines': [l for l in text.splitlines() if 'debug: patches' in l or 'patches replace' in l],
               'said': text.strip().splitlines()[-6:]}
        (d / 'log.txt').write_text(f'{p0.stderr}{p1.stdout}{p1.stderr}\n--- update\n{text}')
        print(json.dumps(row), flush=True)
        with open(out, 'a') as h:
            h.write(json.dumps(row) + '\n')
        sh([a.panpak, 'remove', '--purge-data', '--yes', a.app])
        sh([a.panpak, 'gc'])


if __name__ == '__main__':
    main()
