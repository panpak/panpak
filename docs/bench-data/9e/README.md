# Raw data of the measures of step 9e (bench/silverblue/RESULTS.md)

The data of 2026-11-30 and 2026-12-01 are all from VM A (`silverblue-panpak`: Fedora Silverblue 45, kernel 7.3.4-300.fc45, 4 vCPU), reverted to the same clean
snapshot before each session; the earlier files (`previous-2026-11-22/`) are from VM A (Panpak) and VM B (Flatpak). Times are CET. MB = 10^6 bytes. Panpak builds are commits of main, given per file.

| File | What | Date | Panpak build | Made by |
|---|---|---|---|---|
| `update-panpak.csv` | Panpak update, Kdenlive 26.08.2 -> 26.08.3 and ONLYOFFICE 9.4.0 -> 10.0.0, level 19 with patches: bytes on the interface, bytes counted by Panpak, idle traffic of the 60 s before, wall time, store growth, patches used (rounds with `PANPAK_DEBUG=1`) | 2026-12-01 | f335997 | `bench/silverblue/pclean.py` |
| `update-flatpak.csv` | Flatpak update of the same pairs from a clean user installation that holds only the previous commit: commits, bytes, idle traffic, wall time, repository growth, objects and delta parts fetched | 2026-11-30/12-01 | none (no Panpak code) | `bench/silverblue/fpclean.py` |
| `update-phases-kdenlive.csv` | Kdenlive update under `phases.py`: end of the download, the list of usable patches (the check of the base files), the time of the new tree | 2026-12-01 | f335997 | `bench/silverblue/phases.py` |
| `update-writes-kdenlive.csv` | What the Panpak update writes, from `strace` of every write call and snapshots of the store | 2026-12-01 | f335997 | strace, store snapshots |
| `update-changed-files-in-flatpak.csv` | The 2,353 files that changed between the two Kdenlive AppImages, by where a file of the same name is in Flatpak (app, runtime) | 2026-12-01 | none (no Panpak code) | the two AppImages extracted, a Flathub installation |
| `update-base-check-ab.csv` | The check of the base files of the patches, main f335997 against main 89dfc4a (commit 7b52ea5, pull request #143), alternated in one session | 2026-12-01 | f335997 / 89dfc4a | `bench/silverblue/pclean.py --phases` |
| `icon-caches-kdenlive.txt` | The `icon-theme.cache` files and theme folders of the two installed Kdenlive trees (paths inside the tree) | 2026-12-01 | f335997 | a snapshot of the store |
| `first-start.csv` | First start, clean profile and cold caches of the VM: time to the first frame of the main window | 2026-11-30 | 033d605; GIMP with `.pyc`: 09fa80f | `bench/silverblue/silverblue_bench.py` and the harness of that night |
| `previous-2026-11-22/s3-panpak-full-gimp-2026-11-21.csv` | GIMP on Panpak, 2026-11-21: install cycles and later starts (the series of 2026-11-22 have no GIMP on Panpak) | 2026-11-21 | not recorded (before 2026-11-29) | `silverblue_bench.py` |
| `previous-2026-11-22/kdenlive-close-2026-11-25.csv` | Kdenlive, the end after a person closes the window: Panpak on VM A (run 2), Flatpak on VM B | 2026-11-25 | not recorded (before 2026-11-29) | `close-test --by delete` (not in this repository) |
| `previous-2026-11-22/` | The four series of 2026-11-22 (installs, later starts, after a reboot, exit on a signal): Flatpak on VM B, Panpak on VM A, older code | 2026-11-22 | not recorded (before 2026-11-29) | `bench/silverblue/silverblue_bench.py summarize` |

Rows of `first-start.csv` with `ok = false` are starts where no window came within 120 s (the first try of ONLYOFFICE had no display; it was run again).
