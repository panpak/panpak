#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The Enchant family through the real launcher, stub and view (PANPAK-FORMAT.md §7.7 and §9.2).

Usage: python3 tests/enchant_view.py [work-directory]
Build first: `cargo build --release --target x86_64-unknown-linux-musl`. Needs gcc, a usable /usr/bin/bwrap, and the system's Enchant
(`libenchant-2.so.2` and a folder of its providers, Debian and Ubuntu: `libenchant-2-2`). Everything runs in an isolated HOME inside the work
directory (tests/isolation.py).

Two packages carry a `libenchant-2.so.2` of their own (made here; it defines `enchant_broker_init` and a name that no Enchant has), and a
program that asks one of the two of it and lists the folders of the providers of the system, as it sees them:
- the program that asks `enchant_broker_init`: the system's copy defines it and wins; the view shows the folders as they are on the system
  (nothing is mounted over them);
- the program that asks the other name: the system's copy lacks it, the package's wins, and the view shows each folder that exists empty.
`inspect --json` gives the side and the rule of each.
"""
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REL = ROOT / 'target/x86_64-unknown-linux-musl/release'
sys.path.insert(0, str(ROOT / 'tests'))
import isolation  # noqa: E402

DIRS = ['/usr/lib/x86_64-linux-gnu/enchant-2', '/usr/lib64/enchant-2', '/usr/lib/enchant-2']
LIB = 'int enchant_broker_init(void) { return 1; }\nint enchant_panpak_test_only(void) { return 2; }\n'
APP = r'''#include <dirent.h>
#include <stdio.h>
extern int SYM(void);
int main(void) {
    const char *dirs[] = {%s};
    printf("asked %%p\n", (void *)SYM);
    for (unsigned i = 0; i < sizeof dirs / sizeof *dirs; i++) {
        DIR *d = opendir(dirs[i]);
        if (!d) { printf("%%s absent\n", dirs[i]); continue; }
        int n = 0;
        for (struct dirent *e; (e = readdir(d));) if (e->d_name[0] != '.') n++;
        closedir(d);
        printf("%%s %%d\n", dirs[i], n);
    }
    return 0;
}
''' % ', '.join(f'"{d}"' for d in DIRS)


def need(cond, msg):
    if not cond:
        print('FAIL:', msg)
        sys.exit(1)


def seen_on_host():
    """What the program would print for the folders on this system."""
    out = {}
    for d in DIRS:
        try:
            out[d] = str(len([n for n in os.listdir(d) if not n.startswith('.')]))
        except OSError:
            out[d] = 'absent'
    return out


def main():
    for b in (REL / 'panpak', REL / 'panpak-stub'):
        need(b.exists(), f'{b} is missing: build first (see the top of this file)')
    host = seen_on_host()
    need(any(v not in ('absent', '0') for v in host.values()), f"the system has no folder of Enchant providers ({host}): install libenchant-2-2")
    ldc = subprocess.run(['/sbin/ldconfig', '-p'], capture_output=True, text=True).stdout
    need('libenchant-2.so.2 ' in ldc, 'the system has no libenchant-2.so.2: install libenchant-2-2')
    view = subprocess.run(['/usr/bin/bwrap', '--unshare-user', '--ro-bind', '/', '/', '/usr/bin/true'], capture_output=True).returncode == 0
    need(view, '/usr/bin/bwrap is not usable here: the folders are hidden only in the isolated view')
    work = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/enchant-view-test'
    isolation.safe_rmtree(work, work.parent)
    home = work / 'home'
    isolation.require_isolated_home(home, work)
    home.mkdir(parents=True)
    runtime = Path(isolation.owned_mkdtemp('enchant-rt-'))
    env = {'PATH': os.environ['PATH'], 'HOME': str(home), 'XDG_RUNTIME_DIR': str(runtime), 'LC_ALL': 'C', 'PANPAK_NO_BACKGROUND': '1'}

    def run(binary, *args):
        return subprocess.run([str(binary), *map(str, args)], env=env, capture_output=True, text=True, timeout=120)

    key = work / 'secret.key'
    out = run(REL / 'panpak', 'keygen', '-o', key).stdout
    pub = next(line.split()[-1] for line in out.splitlines() if line.startswith('key:'))
    results = {}
    for name, sym in (('system', 'enchant_broker_init'), ('package', 'enchant_panpak_test_only')):
        app_id = f'org.example.enchant{name.capitalize()}'
        tree = work / f'tree-{name}'
        (tree / 'bin').mkdir(parents=True)
        (tree / 'lib').mkdir()
        src = work / f'{name}.c'
        (work / 'lib.c').write_text(LIB)
        p = subprocess.run(['gcc', '-shared', '-fPIC', '-Wl,-soname,libenchant-2.so.2', '-o', tree / 'lib/libenchant-2.so.2', work / 'lib.c'],
                           capture_output=True, text=True)
        need(p.returncode == 0, p.stderr)
        src.write_text(APP)
        p = subprocess.run(['gcc', f'-DSYM={sym}', '-o', tree / 'bin/app', src, f'-L{tree / "lib"}', '-l:libenchant-2.so.2'],
                           capture_output=True, text=True)
        need(p.returncode == 0, p.stderr)
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{app_id}"\nname = "E"\nversion = "1"\nentry = "bin/app"\n[update]\nkey = "{pub}"\n')
        pkg = work / f'{name}.panpak'
        p = run(REL / 'panpak', 'pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', pkg)
        if p.returncode != 0:
            # The links that pack asks for in the folders with programs (it names them).
            for line in p.stderr.splitlines():
                parts = line.split()
                if parts[:2] == ['ln', '-s'] and len(parts) == 4:
                    os.symlink(parts[2], tree / parts[3])
            p = run(REL / 'panpak', 'pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', pkg)
        need(p.returncode == 0, p.stdout + p.stderr)
        p = run(REL / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', REL / 'panpak-stub', pkg)
        need(p.returncode == 0, p.stdout + p.stderr)
        p = run(home / '.local/bin' / app_id)
        need(p.returncode == 0, f'the app {name} failed ({p.returncode}): {p.stdout}{p.stderr}')
        seen = dict(line.rsplit(' ', 1) for line in p.stdout.splitlines() if line.startswith('/'))
        p = run(REL / 'panpak', 'inspect', '--json', app_id)
        need(p.returncode == 0, p.stdout + p.stderr)
        results[name] = (seen, json.loads(p.stdout)['data']['families']['enchant'])
    seen, fam = results['system']
    need(fam == {'side': 'system', 'rule': 'system_defines_asked'}, f'the system side: {fam}')
    need(seen == host, f'with the system\'s Enchant the view shows the folders as the system has them: {seen} against {host}')
    print('the system\'s Enchant defines what the program asks: it wins, and the folders of its providers are in the view as on the system')
    seen, fam = results['package']
    need(fam == {'side': 'package', 'rule': 'system_lacks_asked'}, f'the package side: {fam}')
    want = {d: ('absent' if v == 'absent' else '0') for d, v in host.items()}
    need(seen == want, f'with the package\'s Enchant every folder of the providers of the system is empty in the view: {seen} against {want}')
    print('the system\'s Enchant lacks what the program asks: the package\'s wins, and the folders of the providers of the system are empty in the view')
    for name in ('System', 'Package'):
        run(REL / 'panpak', 'remove', f'org.example.enchant{name}')
    isolation.remove_owned(runtime, work)
    isolation.safe_rmtree(work, work.parent)
    print('all Enchant view tests passed')


if __name__ == '__main__':
    main()
