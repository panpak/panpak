#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Local copy for the end of 9e (2026-12-02): it adds the CPU time (user, system) and the bytes written (block output x 512) of the update command and the
children it waits for, from getrusage(RUSAGE_CHILDREN).
The bytes of a Flatpak update for a person who has only the previous version (PROCEDURE.md, section 11).

Run on the test machine (silverblue-flatpak, or silverblue-panpak with Flatpak). Each round, in the work folder:
1. a temporary user installation (FLATPAK_USER_DIR) gets the app from Flathub and goes down to the previous commit (Flathub refuses single objects to `ostree pull`
   with HTTP 403, so this installation is only a source of the previous commit; it also holds the newer one);
2. a clean installation: the Flathub remote, the runtime that the previous commit needs (from Flathub), and the previous commit only, copied from the temporary
   repository with `ostree pull-local` and installed with `--no-pull --no-related`: no object of the newer commit is in its repository (checked against --newer);
3. load under 0.5, 60 s of idle traffic counted on the interface, then `flatpak update --user --no-related --ostree-verbose --commit=<newest commit of
   remote-info --log>`, timed, with the bytes received by the interface, the growth of the repository and the objects and delta parts fetched.
The caches of the machine are NOT dropped before the update (unlike pclean.py): the repository was just written by the install, so its
objects are likely in memory; RESULTS.md states it with the numbers. Nothing is deleted: each round leaves two Flatpak installations (the temporary one with
both commits and its runtime, the clean one) under `<work>/<id>-<round>-<time>/`, a few GB per round for a KDE app (remove them by hand). The target of the
update is `--to` (a commit of the newer version) or, without it, the newest commit of `remote-info --log`; the version installed after the update is
recorded in each row. With `--phases`, the update runs under `phases.py`.

Usage: fpclean.py --ref app/<id>/x86_64/stable --id <id> --old <commit> [--to <commit>] [--newer <commit>] [--rounds 3] [--work ~/panpak-bench/fpc] [--phases]
"""
import resource, argparse, json, os, re, subprocess, sys, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
FLATHUB = 'https://dl.flathub.org/repo/flathub.flatpakrepo'


def iface():
    return re.search(r'dev (\S+)', subprocess.run(['ip', '-o', 'route', 'get', '1.1.1.1'], capture_output=True, text=True).stdout).group(1)


def rx(dev):
    return int(Path(f'/sys/class/net/{dev}/statistics/rx_bytes').read_text())


def du(p):
    return int(subprocess.run(['du', '-sb', str(p)], capture_output=True, text=True).stdout.split()[0]) if Path(p).exists() else 0


def sh(args, env, log=None, timeout=3600):
    p = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, timeout=timeout)
    if log:
        with open(log, 'a') as h:
            h.write(f'$ {" ".join(map(str, args))}\nrc={p.returncode}\n{p.stdout}\n{p.stderr}\n')
    return p


def quiet():
    while float(Path('/proc/loadavg').read_text().split()[0]) >= 0.5:
        time.sleep(10)
    return float(Path('/proc/loadavg').read_text().split()[0])


def one(a, r, dev, work):
    d = work / f'{a.id}-{r}-{int(time.time())}'
    d.mkdir(parents=True)
    log = d / 'log.txt'
    tenv = dict(os.environ, FLATPAK_USER_DIR=str(d / 'temp'), LC_ALL='C')
    sh(['flatpak', 'remote-add', '--user', '--if-not-exists', 'flathub', FLATHUB], tenv, log)
    t1 = sh(['flatpak', 'install', '--user', '-y', '--noninteractive', '--no-related', 'flathub', a.id], tenv, log)
    t2 = sh(['flatpak', 'update', '--user', '-y', '--noninteractive', '--no-related', f'--commit={a.old}', a.ref], tenv, log)
    env = dict(os.environ, FLATPAK_USER_DIR=str(d / 'clean'), LC_ALL='C')
    sh(['flatpak', 'remote-add', '--user', '--if-not-exists', 'flathub', FLATHUB], env, log)
    info = sh(['flatpak', 'remote-info', '--user', f'--commit={a.old}', 'flathub', a.ref], env, log).stdout
    runtime = re.search(r'Runtime:\s*(\S+)', info).group(1)
    c1 = sh(['flatpak', 'install', '--user', '-y', '--noninteractive', 'flathub', f'runtime/{runtime}'], env, log)
    repo = d / 'clean/repo'
    c2 = sh(['ostree', f'--repo={repo}', 'pull-local', d / 'temp/repo', a.old], env, log)
    sh(['ostree', f'--repo={repo}', 'refs', f'--create=flathub:{a.ref}', a.old], env, log)
    c3 = sh(['flatpak', 'install', '--user', '-y', '--noninteractive', '--no-pull', '--no-related', 'flathub', a.id], env, log)
    have = re.search(r'Commit:\s*(\S+)', sh(['flatpak', 'info', '--user', a.id], env, log).stdout)
    has_newer = sh(['ostree', f'--repo={repo}', 'show', a.newer], env).returncode == 0 if a.newer else None
    commits = re.findall(r'Commit:\s*([0-9a-f]{64})', sh(['flatpak', 'remote-info', '--user', '--log', 'flathub', a.ref], env, log).stdout)
    row = {'id': a.id, 'round': r, 'runtime': runtime, 'old_installed_commit': have.group(1) if have else None,
           'setup_rc': {'temp_install': t1.returncode, 'temp_downgrade': t2.returncode, 'runtime': c1.returncode, 'pull_local': c2.returncode, 'install_no_pull': c3.returncode},
           'remote_log_commits': commits[:4], 'clean_repo_has_newer_commit_object': has_newer}
    if not have or have.group(1) != a.old:
        row['error'] = 'the previous commit is not the installed one'
        return row, d
    if has_newer:
        row['error'] = 'the clean repository already holds the newer commit'
        return row, d
    row['target_commit'] = a.to or (commits[0] if commits else None)
    if not row['target_commit']:
        row['error'] = 'no target commit (no --to and no history from remote-info --log)'
        return row, d
    # Added for the end of 9e: the caches dropped before each round, as pclean.py does (the same sudoers rule).
    sh(['sync'], env)
    if subprocess.run(['sudo', '-n', '/usr/sbin/sysctl', '-q', 'vm.drop_caches=3']).returncode != 0:
        sys.exit('cannot drop the caches: the sudoers rule of PROCEDURE.md (section 1) is missing')
    size0 = du(repo)
    row['load_before'] = quiet()
    q0 = rx(dev)
    time.sleep(60)
    q1 = rx(dev)
    cmd = ['flatpak', 'update', '--user', '-y', '--noninteractive', '--no-related', '--ostree-verbose', f'--commit={row["target_commit"]}', a.ref]
    if a.phases:
        cmd = [sys.executable, HERE / 'phases.py', d / 'phases.json', '--', *cmd]
    r0 = rx(dev)
    t = time.monotonic()
    ru0 = resource.getrusage(resource.RUSAGE_CHILDREN)
    p4 = sh(cmd, env, d / 'update.txt')
    ru1 = resource.getrusage(resource.RUSAGE_CHILDREN)
    wall = time.monotonic() - t
    r1 = rx(dev)
    upd = (d / 'update.txt').read_text()
    m2 = re.search(r'Commit:\s*(\S+)', sh(['flatpak', 'info', '--user', a.id], env, log).stdout)
    row.update({'update_rc': p4.returncode, 'rx_bytes': r1 - r0, 'idle_60s_bytes': q1 - q0, 'wall_s': round(wall, 1), 'repo_grew_bytes': du(repo) - size0, 'cpu_user_s': round(ru1.ru_utime - ru0.ru_utime, 2), 'cpu_sys_s': round(ru1.ru_stime - ru0.ru_stime, 2), 'written_bytes': (ru1.ru_oublock - ru0.ru_oublock) * 512,
                'new_installed_commit': m2.group(1) if m2 else None,
                'new_installed_version': (re.search(r'Version:\s*(\S+)', sh(['flatpak', 'info', '--user', a.id], env).stdout) or [None, None])[1],
                'fetched_files': len(re.findall(r'starting fetch of \S+\.file', upd)), 'fetched_delta_parts': len(re.findall(r'starting fetch of deltas/\S+/[0-9]+', upd)),
                'fetched_superblocks': len(re.findall(r'starting fetch of deltas/\S+/superblock', upd)), 'date': time.strftime('%Y-%m-%d %H:%M:%S %Z')})
    return row, d


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--ref', required=True)
    ap.add_argument('--id', required=True)
    ap.add_argument('--old', required=True, help='the commit of the previous version (flatpak remote-info --log)')
    ap.add_argument('--to', help='the commit of the newer version to update to (default: the newest commit of remote-info --log)')
    ap.add_argument('--newer', help='a commit that a clean repository must not hold before the update (the newest of the history the day of the run)')
    ap.add_argument('--rounds', type=int, default=3)
    ap.add_argument('--work', default=str(Path.home() / 'panpak-bench/fpc'))
    ap.add_argument('--phases', action='store_true')
    a = ap.parse_args()
    work = Path(a.work)
    work.mkdir(parents=True, exist_ok=True)
    dev = iface()
    for r in range(1, a.rounds + 1):
        row, d = one(a, r, dev, work)
        row['folder'] = str(d)
        print(json.dumps(row), flush=True)
        with open(work / 'results.jsonl', 'a') as h:
            h.write(json.dumps(row) + '\n')


if __name__ == '__main__':
    main()
