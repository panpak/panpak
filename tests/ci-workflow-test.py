#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Static check of .github/workflows/ci.yml (stdlib only, no YAML parser).

An `if:` without a status function (!cancelled(), always(), success(), failure())
means success(), and success() is false when ANY job above it in the `needs` chain
was skipped, not only the direct ones. So a job that depends, however far, on a job
that can be skipped must say !cancelled() or always() in its `if:`, or it is
skipped together with it. The CI hit this: the heavy jobs depended on `changes`,
which depended on `monday`, which is skipped on every event but the schedule.

Usage: python3 tests/ci-workflow-test.py [workflow-file]
"""
import os
import re
import sys
from pathlib import Path

path = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).resolve().parents[1] / '.github/workflows/ci.yml')
text = path.read_text()
jobs_text = text.split('\njobs:\n', 1)[1]
blocks = re.split(r'\n(?=  [A-Za-z0-9_-]+:\n)', '\n' + jobs_text)
jobs = {}
for b in blocks:
    m = re.match(r'\n?  ([A-Za-z0-9_-]+):\n', b)
    if not m:
        continue
    head = b.split('\n    steps:', 1)[0]
    needs = re.search(r'^    needs: (.+)$', head, re.M)
    cond = re.search(r'^    if: (.+)$', head, re.M)
    jobs[m.group(1)] = {
        'needs': re.findall(r'[A-Za-z0-9_-]+', needs.group(1)) if needs else [],
        'if': cond.group(1) if cond else None,
    }

STATUS = re.compile(r'!cancelled\(\)|always\(\)|failure\(\)|success\(\)')
def has_status(c):
    return c is not None and STATUS.search(c) is not None

def can_be_skipped(name, seen=()):
    j = jobs[name]
    if j['if'] is not None:
        return True
    return any(can_be_skipped(n, seen + (name,)) for n in j['needs'] if n not in seen)

def ancestors(name):
    out = set()
    for n in jobs[name]['needs']:
        out |= {n} | ancestors(n)
    return out

bad = []
for name, j in jobs.items():
    above = ancestors(name)
    skippable = sorted(a for a in above if jobs[a]['if'] is not None)
    if skippable and not has_status(j['if']):
        bad.append(f"{name}: depends on {', '.join(skippable)} (can be skipped) but its if is {j['if']!r}: add !cancelled()")
    elif not skippable:
        print(f'ok   {name}: nothing above it can be skipped')
        continue
    else:
        print(f'ok   {name}: if has a status function ({", ".join(skippable)} above)')
# Only a new commit cancels the run in progress. A run cancelled by a run on the same commit (the label full-ci, a
# reopening) ends with a failed gate on that commit, and the failed gate can block the merge (pull request 182).
conc = re.search(r'^concurrency:\n(?:  .*\n)+', text, re.M)
cancel = re.search(r'^  cancel-in-progress: (.+)$', conc.group(0), re.M) if conc else None
if not cancel or cancel.group(1).strip() != "${{ github.event_name != 'pull_request' || github.event.action == 'synchronize' }}":
    bad.append('ci.yml: cancel-in-progress must cancel only for a new commit (push, or synchronize on a pull request), '
               f"not for a label or a reopening on the same commit; it is {cancel.group(1) if cancel else None!r}")
if 'gate' not in jobs or not (jobs['gate']['if'] and 'always()' in jobs['gate']['if']):
    bad.append('gate must exist and run with always()')
# Every action is pinned to a full commit (40 hexadecimal digits) with its version in a comment: a tag can be moved, a commit cannot
# (GitHub's setting "Require actions to be pinned to a full-length commit SHA" refuses anything else). Every job has a time limit.
for wf in sorted(path.parent.glob('*.yml')):
    for n, line in enumerate(wf.read_text().splitlines(), 1):
        m = re.match(r'\s*(?:-\s*)?uses:\s*(\S+)\s*(#.*)?$', line)
        if not m:
            continue
        ref, comment = m.group(1), m.group(2)
        if ref.startswith('./') or ref.startswith('docker://'):
            continue
        if not re.fullmatch(r'[\w.-]+/[\w./-]+@[0-9a-f]{40}', ref):
            bad.append(f'{wf.name}:{n}: {ref} is not pinned to a full commit')
        elif not comment or not re.search(r'v?\d+(\.\d+)*', comment):
            bad.append(f'{wf.name}:{n}: {ref} has no version in a comment')
    for name, body in re.findall(r'\n  ([A-Za-z0-9_-]+):\n((?:    [^\n]*\n|\n)+)', wf.read_text().split('\njobs:\n', 1)[-1] if '\njobs:\n' in wf.read_text() else ''):
        head = body.split('\n    steps:', 1)[0]
        if 'timeout-minutes:' not in head and 'uses:' not in head.split('\n    steps:')[0]:
            bad.append(f'{wf.name}: job {name} has no timeout-minutes')
# Every workflow is valid YAML (an invalid file makes GitHub run nothing, and the pull request shows no check at all).
try:
    import yaml
except ImportError:
    if os.environ.get('PANPAK_CI') == '1':
        bad.append('PyYAML is not installed: the CI must check that every workflow is valid YAML')
    else:
        print('not checked: every workflow parses as YAML (PyYAML is not installed)')
else:
    for wf in sorted(path.parent.glob('*.yml')):
        try:
            yaml.safe_load(wf.read_text())
        except yaml.YAMLError as e:
            bad.append(f'{wf.name} is not valid YAML: {e}')
    if not any('not valid YAML' in b for b in bad):
        print('ok   every workflow is valid YAML')
# Every test of the repository runs in at least one level of the CI, or is listed in tests/ci-coverage.txt with its kind and its reason.
root = path.parent.parent.parent
# Comments do not count: a file named in a comment is not run.
workflows = '\n'.join(l for wf in sorted(path.parent.glob('*.yml')) for l in wf.read_text().splitlines() if not l.lstrip().startswith('#'))
listed = {}
for line in (root / 'tests/ci-coverage.txt').read_text().splitlines():
    if line.strip() and not line.startswith('#'):
        parts = [x.strip() for x in line.split('|')]
        if len(parts) != 3 or parts[1] not in ('helper', 'manual') or not parts[2]:
            bad.append(f'tests/ci-coverage.txt: bad line {line!r}')
        else:
            listed[parts[0]] = parts[1]
for f in sorted(list((root / 'tests').rglob('*.py')) + list((root / 'tests').rglob('*.sh'))):
    rel = str(f.relative_to(root))
    if '__pycache__' in rel or f.name == '__init__.py':
        continue
    in_ci = (rel in workflows) or (f.name in workflows and not f.name.startswith('test_')) or (f.parent.name == 'apps' and f.name.startswith('test_') and "-s tests/apps -p 'test_*.py'" in workflows)
    if in_ci and rel in listed:
        bad.append(f'{rel} is in a workflow and also listed in tests/ci-coverage.txt: remove the line')
    elif not in_ci and rel not in listed:
        bad.append(f'{rel} runs in no workflow and is not listed in tests/ci-coverage.txt (add it to a level, or list it with a reason)')
for rel in listed:
    if not (root / rel).exists():
        bad.append(f'tests/ci-coverage.txt names {rel}, which does not exist')
# A script that a step wraps in with_timeout.py must exist (the wrapper runs it by the interpreter), and every step has its own limit.
for m in re.finditer(r'with_timeout\.py (\d+) (tests/[\w/.-]+\.py)', workflows):
    if not (root / m.group(2)).is_file():
        bad.append(f'a step runs {m.group(2)} through with_timeout.py, which does not exist')
    if int(m.group(1)) < 60:
        bad.append(f'{m.group(2)}: a limit of {m.group(1)} s is too short')
steps = re.findall(r'^      - (?:name|uses): .*(?:\n(?!      - ).*)*', jobs_text, re.M)
for st in steps:
    if 'timeout-minutes:' not in st:
        bad.append(f'a step has no timeout-minutes: {st.splitlines()[0].strip()}')
# A test runs in a job that has built the programs it starts: a script that starts the debug build (`target/<triple>/debug`, the only one that takes a stand-in window tool) in a
# job that builds only the release fails there with "read stub: No such file", and passes on a machine that has both. The same for the release. The step that builds comes before it.
step_re = r'^      - (?:name|uses): .*(?:\n(?!      - ).*)*'
for jname, jb in ((m.group(1), b) for b in blocks for m in [re.match(r'\n?  ([A-Za-z0-9_-]+):\n', b)] if m):
    have_debug = have_release = False
    for st in re.findall(step_re, jb, re.M):
        for run_line in re.findall(r'cargo (?:build|test|clippy)[^\n]*', st):
            if '--target x86_64-unknown-linux-musl' in run_line and '--release' not in run_line and 'target-dir' not in run_line and 'clippy' not in run_line:
                have_debug = True
            if '--release' in run_line and '--target-dir' not in run_line:
                have_release = True
        for m in re.finditer(r'with_timeout\.py \d+ (tests/[\w/.-]+\.py)', st):
            f = root / m.group(1)
            if not f.is_file():
                continue
            src = f.read_text()
            if 'x86_64-unknown-linux-musl/debug' in src and not have_debug:
                bad.append(f'{m.group(1)} starts the debug build, and no step before it in the job {jname} builds it (build it there, or run the test in the job that does)')
            if re.search(r'from incremental import[^\n]*\bBIN\b', src) and 'x86_64-unknown-linux-musl/debug' not in src and not have_release:
                bad.append(f'{m.group(1)} starts the release build, and no step before it in the job {jname} builds it')
# A step that runs the fuzzer for FUZZ_SECONDS has a limit above them, with room for the build.
for b in blocks:
    if 'FUZZ_SECONDS' not in b:
        continue
    secs = [int(x) for x in re.findall(r"FUZZ_SECONDS: [^\n]*", b) for x in re.findall(r"'(\d+)'", x)]
    for st in re.findall(step_re, b, re.M):
        t = re.search(r'timeout-minutes: (\d+)', st)
        if 'fuzz run' in st and t and secs and int(t.group(1)) * 60 < max(secs) + 180:
            bad.append(f'the fuzz step has a limit of {t.group(1)} minutes and runs the fuzzer for {max(secs)} s: it needs at least {(max(secs) + 180 + 59) // 60} minutes with the build')
# The shards of rust-tests (a matrix): every member of the workspace is tested by one of the shards, and every step after the common preparation says which shard runs it.
members = re.findall(r'"([\w-]+)"', re.search(r'members = \[([^\]]*)\]', (root / 'Cargo.toml').read_text()).group(1))
for b in blocks:
    if not re.match(r'\n?  rust-tests:\n', b) or 'matrix:' not in b:
        continue
    covered = set(re.findall(r'-p ([\w-]+)', ' '.join(re.findall(r'packages: "([^"]*)"', b))))
    for member in members:
        if member not in covered:
            bad.append(f'the workspace member {member} is in no shard of rust-tests (a `packages:` of the matrix): its tests would not run')
    shards = set(re.findall(r'- shard: (\w+)', b))
    used = set(re.findall(r"matrix\.shard == '(\w+)'", b))
    for sh in shards - used:
        bad.append(f'the shard {sh} of rust-tests has no step of its own')
    for sh in used - shards:
        bad.append(f'a step of rust-tests names the shard {sh}, which the matrix does not have')
    steps = re.split(r'\n(?=      - name: )', b.split('\n    steps:', 1)[1])
    after_prep = False
    for st in steps:
        name = re.match(r'\s*- name: ([^\n]*)', st)
        if not name:
            continue
        if name.group(1).startswith('The programs that some tests start'):
            after_prep = True
            continue
        # A step that reads the build with the test points (target/failpoints) must run in the shard that makes it: `points`.
        for tm in re.finditer(r'with_timeout\.py \d+ (tests/[\w/.-]+\.py)', st):
            tf = root / tm.group(1)
            if after_prep and tf.is_file() and 'target/failpoints' in tf.read_text() and "matrix.shard == 'points'" not in st.split('run:', 1)[0]:
                bad.append(f'{tm.group(1)} reads target/failpoints, which only the shard points builds: the step must run in that shard')
        if after_prep and "matrix.shard ==" not in st.split('run:', 1)[0]:
            bad.append(f'the step "{name.group(1)[:50]}" of rust-tests runs in no shard (it has no `if:` on matrix.shard)')
def members_dirs(root):
    return re.findall(r'"([\w-]+)"', re.search(r'members = \[([^\]]*)\]', (root / 'Cargo.toml').read_text()).group(1))


# Nothing fails, or is left out, without being seen. No step and no job is optional; a test that cannot run says so through testsupport/skip.rs or tests/isolation.py,
# which fail in the CI for what tests/allowed-skips.txt does not name; every #[ignore] is named there too; every job of that list compares it at its end.
before = len(bad)


def keys(node, name, where=''):
    """Every place in a parsed YAML file where the key `name` is, however it is written."""
    if isinstance(node, dict):
        for k, v in node.items():
            if k == name:
                yield where or '(top)'
            yield from keys(v, name, f'{where}/{node.get("name", k) if k == "run" else k}')
    elif isinstance(node, list):
        for n, v in enumerate(node):
            yield from keys(v, name, f'{where}/{v["name"][:40] if isinstance(v, dict) and "name" in v else n}')


def runs(node):
    if isinstance(node, dict):
        for k, v in node.items():
            if k == 'run' and isinstance(v, str):
                yield node.get('name', '?'), v
            else:
                yield from runs(v)
    elif isinstance(node, list):
        for v in node:
            yield from runs(v)


for wf in sorted(path.parent.glob('*.yml')):
    text_of = '\n'.join(l for l in wf.read_text().splitlines() if not l.lstrip().startswith('#'))
    if 'yaml' in globals() and 'yaml' in sys.modules:
        doc = yaml.safe_load(wf.read_text())
        found = list(keys(doc, 'continue-on-error'))
        for step, script in runs(doc):
            for line in script.replace('\\\n', ' ').splitlines():
                if re.search(r'tests/|cargo |scripts/', line) and (re.search(r'\|\|(?!.*exit 1)', line) or re.search(r'\bset \+e|;\s*true\b', line)):
                    bad.append(f'{wf.name}: the step "{step[:50]}" hides the failure of a test: {line.strip()[:90]}')
    else:
        found = re.findall('continue-on-error', text_of)
    for where in found:
        bad.append(f'{wf.name}: continue-on-error at {where} shows a failure as a success: make it required, or take it out')
sys.path.insert(0, str(root / 'tests'))
import check_skips  # noqa: E402
allowed = check_skips.read_list(check_skips.LIST.read_text())
body_of = {m.group(1): b for b in blocks for m in [re.match(r'\n?  ([A-Za-z0-9_-]+):\n', b)] if m}
for job in sorted({j for j, *_ in allowed} - {'ignored'}):
    shard = f'- shard: {job}\n' in body_of.get('rust-tests', '')
    body, arg = (body_of['rust-tests'], r'\$\{\{ matrix\.shard \}\}') if shard else (body_of.get(job, ''), re.escape(job))
    if not re.search(rf'tests/check_skips\.py {arg} "\$PANPAK_SKIP_LOG"', body) or 'PANPAK_SKIP_LOG: ' not in body:
        bad.append(f'tests/allowed-skips.txt names the job {job}, which does not exist or does not compare the list at its end')
if 'tests/check_skips.py --self-test' not in workflows:
    bad.append('no step runs tests/check_skips.py --self-test')
SAYS = r'\b(?:SKIP(?:PED)?|[Ss]kipped|not (?:checked|covered|run|tested))\b'
rust = [f for crate in members_dirs(root) for part in ('src', 'tests') for f in sorted((root / crate / part).rglob('*.rs'))]
ignored = set()
for f in rust:
    src, rel = f.read_text(), f.relative_to(root)
    after = r'#\[ignore\b[^\]]*\](?:\s*#\[[^\]]*\])*\s*(?:pub )?fn (\w+)'
    ignored |= set(re.findall(after, src))
    if len(re.findall(r'#\[ignore\b', src)) != len(re.findall(after, src)):
        bad.append(f'{rel}: an #[ignore] with no function after it')
    # The body of each test: a bare `return` leaves the rest out, so it stands beside the shared skip, a helper that calls it, or a comment that says why it is not a skip.
    helpers = [m.group(1) for m in re.finditer(r'\bfn (\w+)[^{;]*\{', src) if 'skip::' in src[m.end():src.find('\n}\n' if src[:m.start()].rsplit('\n', 1)[-1] == '' else '\n    }\n', m.end())]]
    beside = re.compile(r'skip::(?:skip|here)\(|testutil::alone\(\)|// Not a skip: |\b(?:' + '|'.join(sorted(set(helpers)) or ['-']) + r')\(')
    lines = src.split('\n')
    n = 0
    while n < len(lines):
        if not re.match(r'\s*#\[test\]', lines[n]):
            n += 1
            continue
        pad = lines[n][:len(lines[n]) - len(lines[n].lstrip())]
        end = next((k for k in range(n, len(lines)) if lines[k] == pad + '}'), len(lines))
        name = next((m.group(1) for k in range(n, end) for m in [re.match(r'\s*(?:pub )?fn (\w+)', lines[k])] if m), '')
        for k in range(n, end):
            if re.search(r'\breturn\b *(?:;|\}|,|$)', lines[k].split('//')[0]) and name not in ignored and not beside.search('\n'.join(lines[max(n, k - 9):k + 1])):
                bad.append(f'{rel}:{k + 1}: the test {name} returns early and says nothing: use testsupport/skip.rs, or write `// Not a skip: <why>`')
            if re.search(r'println!\(', lines[k]) and re.search(SAYS, ' '.join(lines[k:k + 3])):
                bad.append(f'{rel}:{k + 1}: the test {name} prints that something was left out: use testsupport/skip.rs')
        n = end + 1
for name in sorted(ignored ^ {n for j, n, *_ in allowed if j == 'ignored'}):
    bad.append(f'{name}: ' + ('has #[ignore] and is not in tests/allowed-skips.txt (job `ignored`)' if name in ignored else 'is in tests/allowed-skips.txt as ignored, and no test with #[ignore] has that name'))
for f in sorted(list((root / 'tests').rglob('*.py')) + list((root / 'tests').rglob('*.sh'))):
    if f.name in ('isolation.py', 'check_skips.py', 'ci-workflow-test.py', 'ci-gate-test.sh', 'ci-changes-test.sh') or listed.get(str(f.relative_to(root))) == 'manual':
        continue
    src = f.read_text().splitlines()
    for n, line in enumerate(src):
        said = re.search(r'\bprint\(|\becho\b', line) and re.search(SAYS, line)
        if said and not (f.suffix == '.sh' and any('PANPAK_CI' in l for l in src[max(0, n - 3):n])):
            bad.append(f'{f.relative_to(root)}:{n + 1}: prints that something was left out: use isolation.skip or isolation.skip_part (a shell script fails when PANPAK_CI is 1)')
if len(bad) == before:
    print(f'ok   no optional step; every skip and every ignored test is named with its reason ({len(allowed)} lines)')
if not any('ci-coverage' in b or 'runs in no workflow' in b for b in bad):
    print(f'ok   every test runs in a level of the CI or is listed with a reason ({len(listed)} listed)')
for b in bad:
    print('FAIL', b)
if not bad:
    print('ok   every action is pinned to a full commit, every job has a time limit')
sys.exit(1 if bad else 0)
