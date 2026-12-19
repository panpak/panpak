#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""App by app, from results.jsonl next to this file: the model of #231 ("current"), parity 1 and parity 2, on Fedora Silverblue 45 and
Bluefin 44. On Bluefin parity 2 ran only on the apps whose result can change; for the others the parity 2 column shows the parity 1 result
marked '='. Run with python3 -I compare.py."""
import json, os
HERE = os.path.dirname(os.path.abspath(__file__))
res = {}
for l in open(os.path.join(HERE, 'results.jsonl')):
    r = json.loads(l)
    if 'superseded_by' in r: continue
    if r['convert_rc'] != '0': v = 'no-convert'
    elif r['install_rc'] not in ('0', '-'): v = 'no-install'
    elif r['alive'] != 'yes': v = 'dead'
    else: v = 'alive/' + ('wl' if r['wl_toplevels'] not in ('0', '') else ('x11' if r['x11_window'] else '-'))
    res.setdefault(r['distro'], {}).setdefault(r['column'], {})[r['app']] = v
for distro in ('silverblue45', 'bluefin44'):
    c, a1, a2 = (res[distro].get(k, {}) for k in ('current', 'parity1', 'parity2'))
    print(f'## {distro}\n{"app":18} {"current":11} {"parity1":11} {"parity2":11}')
    n = dict(c=0, p1=0, p2=0); x11 = []
    for a in sorted(set(c) | set(a1) | set(a2)):
        v2 = a2.get(a, ('=' + a1[a]) if a in a1 else 'n/a')
        print(f'{a:18} {c.get(a, "n/a"):11} {a1.get(a, "n/a"):11} {v2:11}')
        n['c'] += c.get(a, '').startswith('alive'); n['p1'] += a1.get(a, '').startswith('alive'); n['p2'] += v2.lstrip('=').startswith('alive')
        if v2.lstrip('=') == 'alive/x11': x11.append(a)
    print('alive:', n, '| x11 in parity2:', ' '.join(x11), '\n')
