# Session of 2026-11-27 (second), VM A only (`silverblue-panpak`), results
Authorised: VM A only, `virsh list` empty before and after, only `sudo -n /usr/local/sbin/panpak-avc`, no system change on the VM. Both checked: VM off at the end, `virsh list` empty. SELinux: `vm-A/avc-after.txt` = `<no matches>` (0 denials since the boot of the first session's base; a second boot happened for the control).
Machine: same as `../vm-27-11/README.md` (Fedora Silverblue 45, 4 vCPU, about 5.9 GiB). Load average before every series in `vm-A/runb-load.txt` and `vm-A/runb.log` (all < 0.5).

## S1, without VM (`../s1-reconstruction-27-11.md`)
Not rebuildable with certainty from the logs: the strace of the first run traced only `socket,socketpair` (no `clone` lines), the poller listed process ids only. S1 stays **not proved**. Corrected script prepared, not run: `designs/h3h7/s1b.py` (copy here).

## Memory (`memory-minus-7.6-explained-from-data.md`, `memory-breakdown.txt`)
PSS summed over main + helpers by role, same set in native and Panpak (19 processes). The -7.6% was partly series 1: native was 579.4 MB there and 546.9 MB in series 2 and 3. With the later two series Panpak is -3.8% against native (526.3 against 546.9 MB) and -4.0% against Flatpak. The anonymous memory is the same (275.6 against 275.8 MB); the difference is file-backed pages (225.9 against 245.5 MB). Cause of the file-page difference: not tested. The method now records the per-process breakdown (added to `sesta.py` before the new series; the total is computed as before).

## S5, three series of 20 rounds per case (`three-series.txt`; `vm-A/s5-series1..3`)
Part of Panpak in the cost of Chromium's sandbox: **+7.0, +7.5, +8.0 ms = +1.58%, +1.71%, +1.81%** of the first window of Panpak without sandbox. Median 7.5 ms, min 7.0, max 8.0. **Above the 1% limit in all three.** The native medians moved between series (first window native 0.405, 0.474, 0.479 s: series 1 was the odd one); the part of Panpak did not.
Where the time goes (`s5look-analysis.txt`, `vm-A/s5look/`): `strace -f -c` over 6 rounds per case does not find it. Number of calls with and without sandbox: native +5.2k (102 more `clone3` for its namespaces), Panpak -0.6k, no syscall explains 7 ms. Not done: `strace -T` per process, `perf` (not installed on the VM; bpftrace and trace-cmd neither). The code was not touched.

## H7, three formats of the same Brave (same binary sha256, `../vm-27-11/vm-A/out/sesta/h7b/binaries.txt`), three series of 20 rounds (`three-series.txt`)
| First window | median of the 3 series | per series | min - max |
|---|---|---|---|
| native | 0.480 s | 0.474, 0.480, 0.486 | 0.450 - 0.507 |
| Flatpak | 0.786 s | 0.786, 0.781, 0.799 | 0.700 - 1.208 |
| Panpak | 0.481 s | 0.481, 0.478, 0.482 | 0.454 - 0.560 |
Panpak against native +0.2%, against Flatpak -38.8%. New tab (median of all tabs): native 85.1, Flatpak 92.9, Panpak 82.2 ms (per series in the file). Memory (PSS): see above. First piece (command to browser process): native about 0, Flatpak 83 ms, Panpak 20 ms (native is negative by clock noise).

## PR 1, `--ro-bind /proc/sys /proc/sys` (#124, merged: main = 0fb5550)
- Local: unit test (argument order), `tests/view.py` section "plain app" (mountinfo `/proc/sys` is `ro`; a write of `net/ipv4/ip_forward` gives errno 30) passed on the host (`view-test-2.log`; the first run, `view-test-1.log`, used the old release binary of another branch and failed by that), `scripts/ci-local.sh` passed (`ci-local-pr1.log`), reviewer and security-reviewer on the same local commit: no blocking problem, notes in `reports/ideas.md`. GitHub CI green on the mandatory jobs.
- Start cost, bubblewrap alone, 300 alternated rounds, load 0.17: 7.101 ms without, 7.390 ms with: **+0.29 ms** (`bwrap-proc-sys-cost.txt`).
- VM A with the PR's reproducible binaries (`tonight/pr1-bin`, panpak c28400ba…, panpak-stub 54fde938…, as in `REPRODUCIBLE-HASHES.md`), criterion corrected by the owner (with the PR's binaries every app does what it does with main's):
  - Brave without flag: **0 of 10** (SUID helper "not configured correctly"); with main's binaries, same: **0 of 10** (`vm-A/s9-main`). Brave and Zulip with `--no-sandbox` and the PR's binaries: **10 of 10** each (`vm-A/s9-pr1-extra`).
  - Firefox 10 of 10 and the hostile probe 10 of 10 without flag (`vm-A/s9-pr1`); the GTK probe `glyprobe` (second non-browser app): **10 of 10 with the PR, 10 of 10 with main**, alternated (`vm-A/s9-glyprobe`).
  - Writing `/proc/sys` gives EROFS: seen in `tests/view.py` (host and CI), not on the VM: the probe there tries files owned by the unmapped root and gets `Permission denied` first, as with main; no new network namespace is possible in a view without the test variable.
  - Not done: Zulip with main's binaries and `--no-sandbox` (not installed in `home-main`); Brave with main and `--no-sandbox` in this session (earlier session: `h7-panpak-main-nosandbox-brave`).
- Merge condition check: only these changes (5 files), no blocking problem from the two reviewers on the last commit, mandatory CI jobs green, VM proof passed under the corrected criterion. Merged with `merge.sh 124`.

## Leftovers to remove (nothing was deleted by me)
VM A, inside `~/panpak-bench/h1h2/`: `bin-pr1/`, `home-pr1/`, `pkg/*-pr1.panpak`, `sesta.py.run1`, `sesta.py.run2`, `h1h2.py.run1`, `run-b.sh`, `run-c.sh`, `s9glyprobe.py`, `s5look.py`, `out/sesta/{s5-series2,s5-series3,h7b-series2,h7b-series3,s9-pr1,s9-pr1-extra,s9-main,s9-glyprobe,s5look}`, `out/runb*.log`, `out/runc*.log`, `out/runb-load.txt`, `out/runb-main-load.txt`; plus everything listed in `../vm-27-11/README.md` (Brave Flatpak and runtimes, user remote `flathub`, `/etc/sudoers.d/panpak-avc`, `/usr/local/sbin/panpak-avc`, `~/panpak-bench/e0/`). VM B: unchanged from the first list (not started). Host: `tonight/pr1-bin/`, `designs/h3h7/hostbase/`, `designs/h1h2/fake/`, `~/.claude/scratch-sums`, the old `tonight/e-h-filter-bin*/`, local branch `e-h-filter`, `/tmp/run-b.sh`, `/tmp/run-c.sh`, `/tmp/ubuntu-sums.txt`, `~/.cache/panpak-repro` (empty folder kept by the script).
