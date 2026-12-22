#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""At the end of a job of the CI: what was skipped is what tests/allowed-skips.txt says for that job, no more and no less.

Usage: python3 tests/check_skips.py <job> <log>     (<log> is the file of PANPAK_SKIP_LOG; it is missing when nothing was skipped)
       python3 tests/check_skips.py --self-test
A line of the list that the job did not use fails: the runner can do now what it could not, so the test must run there, or the test is gone.
"""
import sys
from pathlib import Path

LIST = Path(__file__).resolve().parent / 'allowed-skips.txt'


def read_list(text):
    """[(job, name, why, where)]; a line that is not of this form is an error."""
    out = []
    for n, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith('#'):
            continue
        parts = [p.strip() for p in line.split(' | ')]
        if len(parts) != 4 or not all(parts):
            raise ValueError(f'tests/allowed-skips.txt:{n}: not `<job> | <name> | <why> | <where it runs instead>`')
        if any(o[:2] == tuple(parts[:2]) for o in out):
            raise ValueError(f'tests/allowed-skips.txt:{n}: named twice')
        out.append(tuple(parts))
    return out


def problems(listed, job, log):
    may = {name: why for j, name, why, _ in listed if j == job}
    did = {l for l in log.splitlines() if l}
    out = [f'{name}: skipped in the job {job}, and tests/allowed-skips.txt does not name it for that job' for name in sorted(did - may.keys())]
    out += [f'{name}: tests/allowed-skips.txt allows it to be skipped in the job {job} ({may[name]}), and it was not: remove the line' for name in sorted(may.keys() - did)]
    return out, sorted(did & may.keys())


def self_test():
    listed = read_list('# c\nunit | a b | why | where\nbus | c | why | where\n')
    assert problems(listed, 'unit', 'a b\na b\n') == ([], ['a b'])
    assert problems(listed, 'cli', '') == ([], [])
    assert 'does not name it' in problems(listed, 'unit', 'a b\nc\n')[0][0]
    assert 'remove the line' in problems(listed, 'bus', '')[0][0]
    for bad in ('unit | a | why', 'unit | a |  | where', 'unit | a | w | x\nunit | a | w | x'):
        try:
            read_list(bad)
        except ValueError:
            continue
        raise AssertionError(bad)
    read_list(LIST.read_text())
    print('check_skips self-test PASS')


def main():
    if sys.argv[1:] == ['--self-test']:
        return self_test()
    job, log = sys.argv[1], Path(sys.argv[2])
    bad, used = problems(read_list(LIST.read_text()), job, log.read_text() if log.exists() else '')
    for name in used:
        print(f'skipped, as tests/allowed-skips.txt says: {name}')
    for b in bad:
        print(f'::error::{b}')
    print(f'{len(used)} allowed skip(s) in the job {job}' if not bad else 'FAIL')
    sys.exit(1 if bad else 0)


if __name__ == '__main__':
    main()
