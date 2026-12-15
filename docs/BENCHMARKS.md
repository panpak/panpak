# Benchmarks

Measurements of update size, start time, memory of apps that run together, the cost of the isolated view and library resolution,
made with the scripts in `bench/`. Every number on this page is in a CSV file in
[`bench-data/`](bench-data/), with the machine, the system, the versions and the date at the top of
the file. The charts are drawn from those files. Nothing here is estimated.

Panpak is pre-beta. These numbers describe one machine and a handful of apps. Measures of Panpak and Flatpak side by side, on
Fedora Silverblue in a virtual machine, are in [`bench/silverblue/RESULTS.md`](../bench/silverblue/RESULTS.md) (raw data in
[`bench-data/9e/`](bench-data/9e/)); Snap has not been measured.

## Machine and build

| | |
|---|---|
| CPU | AMD Ryzen 7 7735HS, 16 threads |
| Memory | 14 GiB |
| System | Ubuntu 26.04.1 LTS, kernel 7.0.0-38-generic, ext4 |
| Landlock | ABI V8 |
| Bubblewrap | 0.11.1 |
| Build | release, `x86_64-unknown-linux-musl`, rustc 1.99.1 |
| Date of the run | 2026-10-31 for the cost of the view and the resolution; 2026-12-09 for the update size, the start time, the fixed cost of a start, the memory of two apps, the shared chunks and the comparison with Flatpak (main at 93ccf9a, a clean tree, the machine as above, kernel 7.0.0-44) |

The CSV files also hold the commit and the first hex digits of the SHA-256 of the two binaries. Each section says on which date it was measured; a number that is not dated there is
from the run of 2026-10-31. The runs of 2026-12-02 and 2026-12-09 were made on a clean tree with the background job off (`PANPAK_NO_BACKGROUND=1`); the commands and the raw outputs
are in `bench-data/readme-2026-12-02/` and `bench-data/readme-2026-12-09/`.

## Inputs

All inputs are official AppImages, downloaded by `bench/inputs.py` from the project's release page
and checked against a pinned SHA-256 before use. No input is stored in the repository.

| Name | Version(s) | Use |
|---|---|---|
| AppImageLauncher Lite (Qt 5, small) | 2.2.0 and 3.0.0-beta-3 | update size, starts |
| QOwnNotes (Qt 6) | 26.10.8 and 26.10.9 | update size, starts |
| Simplenote (Electron) | 2.27.0 and 2.27.1 | update size only (no command that exits) |
| PrusaSlicer (GTK 3) | 2.8.1 | starts |

The AppImages are converted with `panpak convert` into signed packages. QOwnNotes asks for Qt
libraries that the AppImage does not carry; since `pack` works out which libraries only modules ask for, no option is needed. The exact options are in
`bench/public_bench.py`.

## Time and space of an update, with every file a blob of the store

Measured on 2026-11-23 on the development host (an external SSD, Samsung T7 over USB, LUKS, ext4, with discard (TRIM) passing to the SSD; kernel 7.0.0-43-generic, 16 threads, 14 GiB), release builds (glibc, `cargo build --release`), in an isolated home for each run, with low priority.
The update is `panpak install --yes --expect-key <key>` of the next version of the official AppImage conversion over the previous one (Kdenlive 26.08.3 over its previous version, ONLYOFFICE 10.0.0 over 9.4.0), from a file,
so the time has no network in it. "Before" is the program of main at `a41b95e`, in which a file of more than 8 MiB was written in place in the tree and was not shared; "after" is main at `56eef64`, in which every file is a blob. Three runs of each, taken one
after the other and alternating before and after; the median is shown, with the lowest and the highest in brackets. The peak memory is that of the program and its children, the space is what the store of the home grows by (`du`).
The page cache was not emptied (no root here), so a cold disk would show longer times for both. Measured again after discard reached the SSD: the first series (2026-11-22, before it) had 22.3 s and 18.8 s for Kdenlive and 28.1 s and 22.0 s for ONLYOFFICE, because the writing of the tree was slow; the space and the memory did not change.

| App | | Time of the update | Space added to the store | Peak memory |
|---|---|---|---|---|
| Kdenlive | before | 1.71 s (1.53 to 1.73) | 518 MiB | 85 MiB |
| Kdenlive | after | 1.54 s (1.50 to 1.58) | 518 MiB | 57 MiB |
| ONLYOFFICE | before | 2.06 s (2.02 to 3.10) | 738 MiB | 77 MiB |
| ONLYOFFICE | after | 1.70 s (1.35 to 1.94) | **588 MiB** | 46 MiB |

ONLYOFFICE has 10 files of more than 8 MiB that are the same in both versions (150 MiB, in `dump-index`: same path, same chunks); they are now one file on the disk, linked in both trees, and the space that the update adds is 150 MiB less.
Kdenlive has none (its 7 large files all change), so the space is the same and the control shows that the new way does not make it worse. The time is lower or the same in both. The memory is lower because a large file is no longer held whole while it is made.

**What it costs to check every blob that is reused.** A tree whose 11,936 files (1.2 GB, Kdenlive 26.08.3) are all in the store already, made again with `panpak repair --from` (no byte written, every blob read and hashed against the signed index, 8 threads).
Measured on 2026-11-23 (the machine above, main at `56eef64`, the files just written, so in the page cache): the files take 135 ms of wall time (`PANPAK_DEBUG`: folders 87 ms, files 135 ms, links 30 ms; the tree in 329 ms) and the whole command 2.1 s and 2.7 s in two runs (it also reads
the package and fetches the 17,658 chunks that `repair` asks for). The first series (2026-11-22, before discard reached the SSD) had the files at 1.1 s warm and 3.6 s the first time after they were written, and the whole command 3.1 to 6.7 s. Reading each chunk of a blob with one call, instead of the few small reads that
`read_to_end` on a `take` makes, took the same step from 12.2 s down to 1.1 s then. This is the cost that `install` has now for a blob that it finds in the store (before, it linked it without reading it). Not measured: a cold cache, and the VM (btrfs).

## Requests of an update: neighbours in one request, six at once

Measured on 2026-11-23 on the development host (an external SSD, Samsung T7 over USB, LUKS, ext4, with discard (TRIM) passing to the SSD; kernel 7.0.0-43-generic, 16 threads, 14 GiB), release build (glibc), in an isolated home for each run.
The update is `panpak update --yes <app id>` of the next version of the official AppImage conversion over the installed previous one (Kdenlive 26.08.3, ONLYOFFICE 10.0.0 over 9.4.0), from a Python server on the host (HTTPS, a test
authority, `tests/range_server.py` with a delay before every answer, on the address of the virtual network, 192.168.122.1). The delay is 0 ms or 60 ms (a network with a latency of 60 ms for each request; the server answers many
requests at once). "Before" is main at `066bcb5` (one request at a time, only neighbours that touch each other in one request); "after" is this change. Three runs of each, alternating before and after; the median, with the lowest
and the highest in brackets. The time is the whole `update` (the download and the making of the tree). The peak memory is that of the program and its children. The requests are counted by the server, with the three that read the footer,
the manifest and the signature and the index.

| App | Delay | | Time of the update | Requests | Bytes that came | Peak memory |
|---|---|---|---|---|---|---|
| Kdenlive | 0 ms | before | 42.5 s (42.0 to 52.0) | 1,057 | 127.3 MB | 67 MiB |
| Kdenlive | 0 ms | after | **5.2 s** (5.1 to 14.5) | 560 | 130.0 MB (+2.1%) | 126 MiB |
| Kdenlive | 60 ms | before | 105.5 s (104.9 to 105.8) | 1,057 | 127.3 MB | 67 MiB |
| Kdenlive | 60 ms | after | **10.8 s** (10.7 to 10.9) | 560 | 130.0 MB | 100 MiB |
| ONLYOFFICE | 0 ms | before | 15.5 s (14.4 to 22.4) | 349 | 128.3 MB | 55 MiB |
| ONLYOFFICE | 0 ms | after | **5.2 s** (2.9 to 11.7) | 224 | 129.2 MB (+0.7%) | 131 MiB |
| ONLYOFFICE | 60 ms | before | 34.8 s (34.5 to 35.0) | 349 | 128.3 MB | 55 MiB |
| ONLYOFFICE | 60 ms | after | **5.3 s** (5.2 to 5.3) | 224 | 129.2 MB | 123 MiB |

The bytes in between that are fetched and dropped are +2.1% for Kdenlive and +0.7% for ONLYOFFICE, as the simulation on the indexes had said (547 and 205 requests for a gap of 16 KiB; the counts here are 13 and 19 higher because of
the requests for the footer, the manifest, the signature and the index). The peak memory is higher: up to six responses of at most 4 MiB are held at once, and a part of the answers is held while the tree is made. The widest
ranges are the first run of each group (the files of the package were not yet in the page cache of the server). An earlier series of the same runs, made on the same disk before discard reached the SSD, took 64.4 s and 24.2 s
(Kdenlive, 0 ms), 124.8 s and 30.9 s (Kdenlive, 60 ms), 41.0 s and 25.1 s (ONLYOFFICE, 0 ms), 59.2 s and 31.0 s (ONLYOFFICE, 60 ms) for before and after: the writing of the tree was then slow, which the numbers above no longer
include. Not measured: a real network (not a local server), a server that limits the connections, a cold disk, and the virtual machine (btrfs).

## Compression level of the chunks: 3 and 19

Measured on 2026-11-23 on the development host (an external SSD, Samsung T7 over USB, LUKS, ext4, with discard passing to the SSD; kernel 7.0.0-43-generic, 16 threads, 14 GiB), release build (glibc).
The two versions of the official AppImage of ONLYOFFICE Desktop Editors (9.4.0 and 10.0.0) converted with `panpak convert` (`bench/silverblue/make_conversions.py`, a throwaway key), once with level 3 (main at `9a7bee8`)
and once with level 19 (this change), one run each (the time is for both conversions together; each is the unpacking of the AppImage and the packing).

| | Level 3 | Level 19 |
|---|---|---|
| Time of the two conversions | 17.1 s | 631.5 s (37 times longer; about 5 minutes for each package, on one thread) |
| Peak memory of the conversions | 474 MiB | 579 MiB |
| Package 9.4.0 | 592,854,636 bytes | 534,922,465 bytes (-9.8%) |
| Package 10.0.0 | 485,684,384 bytes | 429,760,997 bytes (-11.5%) |
| Compressed chunks of 9.4.0 (index) | 560.1 MiB | 504.9 MiB (-9.9%) |
| Install of the 9.4.0 package (median of 3) | 3.2 s, 46 MiB | 2.7 s, 45 MiB |

The chunks of the two packages are the same: 21,516 chunks with the same hashes and the same raw bytes, so the level changes only the size of the compressed chunks, the index and the root hash. Installing and
reading a package made at level 19 costs nothing more (the decoder has the same memory and time; the window of a frame of level 19 is 8 MiB, and the memory of the install is 45 MiB for both). The price is
paid once, by whoever publishes. Not measured: the update size of the pair of versions at level 19 (the earlier estimate on the chunks to fetch for the update of Kdenlive and ONLYOFFICE was 12 to 14% less than at level 3: 120.5 and 121.4 MiB to
103.6 and 108.6 MiB), and the same on the virtual machines.

### Levels 3, 9, 12, 15 and 19, with the chunks compressed on all the cores

Measured on 2026-11-23 on the development host (an external SSD, Samsung T7 over USB, LUKS, ext4, with discard passing to the SSD; kernel 7.0.0-43-generic, 16 threads, 14 GiB), release build (glibc), run with low priority (`nice 19`, idle I/O class, CPU weight 20).
The two versions of an app converted with `panpak convert` in one run (`bench/silverblue/make_conversions.py`, a throwaway key), one run for each level. The time is for the two conversions together; the memory is the peak of the run.

| Level | Kdenlive 26.08.2 + 26.08.3: time, peak memory | Package .2 | Package .3 | ONLYOFFICE 9.4.0 + 10.0.0: time, peak memory | Package 10.0.0 | Package 9.4.0 |
|---|---|---|---|---|---|---|
| 3 | 14.2 s, 502 MiB | 255,853,601 | 255,039,136 | 18.9 s, 555 MiB | 485,684,376 | 592,854,629 |
| 9 | 18.8 s, 575 MiB | 246,290,278 | 245,347,810 | 23.3 s, 700 MiB | 465,898,833 | 572,395,153 |
| 12 | 20.5 s, 1.1 GiB | 245,822,730 | 244,871,856 | 30.8 s, 1.15 GiB | 465,136,740 | 571,620,785 |
| 15 | 19.3 s, 1.5 GiB | 245,432,798 | 244,482,936 | 29.9 s, 1.5 GiB | 464,139,438 | 569,777,402 |
| 19 | 59.1 s, 1.7 GiB | 220,431,397 | 219,144,936 | 107.5 s, 1.8 GiB | 429,761,035 | 534,922,458 |

Level 19 on one thread took 631 s for the two conversions of ONLYOFFICE (above); on all the cores it takes 107 s, about 6 times less,
at a cost of 1.8 GiB of memory (one zstd context for each thread; the program uses fewer threads when the free memory does not hold one context for each: about 110 MiB per thread at level 19). Between levels 3 and 15 the packages shrink by 4 to 6% and the time grows by half; the big step is level 19 (the strategy and the 8 MiB window change there), 11.5% for ONLYOFFICE and 14% for Kdenlive, at 4 to 5 times the time of level 3. Levels 16 to 18 were not measured. `pack` uses 19 and `convert` uses 3 unless `--level` says another one.

## Update size

Method: two consecutive versions of an app are converted, the older one is installed, and
`panpak update` fetches the newer one from a local HTTP server (`tests/range_server.py`) that logs
the bytes of every response it sends. The count of the server and the count printed by `panpak update`
are the same in every row. The packages are re-signed with a test key so that the update URL points
to the local server; the content is not changed. One run per app: the number of bytes does not vary.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="bench-data/delta-dark.svg">
  <img alt="Update size" src="bench-data/delta.svg">
</picture>

| App | Old to new | New AppImage | New package | Fetched by `update` | Share of the package | Chunks new / total | Requests |
|---|---|---:|---:|---:|---:|---:|---:|
| AppImageLauncher Lite | 2.2.0 to 3.0.0-beta-3 | 36,542,968 | 46,280,477 | 39,558,973 | 85.5% | 1,295 / 1,375 | 24 |
| QOwnNotes | 26.10.8 to 26.10.9 | 62,347,768 | 70,673,814 | 5,287,474 | 7.5% | 152 / 3,204 | 6 |
| Simplenote | 2.27.0 to 2.27.1 | 147,197,267 | 158,907,829 | 1,734,264 | 1.1% | 79 / 5,427 | 13 |

The three rows are one run, on 2026-12-09 (`main` at 93ccf9a, a clean tree, `docs/bench-data/delta.csv`; the output is
`bench-data/readme-2026-12-09/public-delta.txt`); the update of Simplenote took 0.64 s, of QOwnNotes 0.37 s and of AppImageLauncher 0.61 s. The packages
are about 0.14 MB larger each than on 2026-12-02 (ba52df6), and the bytes fetched are the same within 42 bytes. The rows of
2026-11-20, which the run of 2026-12-02 replaced, were made on a tree with changes that were not committed (`1f115f6-dirty` in that file); the packages of this run are
about 0.69 MB larger each (the cause was not looked for). **A correction (2026-11-20):** the row of Simplenote used to be marked "not measured again" and the text said that the package could not be installed here for lack of three libraries.
That was a guess. The real cause was the benchmark: it made the two releases by editing lines of the text of the manifest and signing with its own key, and since PR 4 the key of a
package is in `[trust].root`, which the edit did not change, so `install` refused every one of them with `PANPAK-E1001`, and the benchmark printed a guess in place of that message. The
releases are now made by `panpak resign`, which signs with the same function as `pack`, and the benchmark prints the message of panpak as it is. The check of the bench after an update is
`panpak list --json` and `panpak verify` (the store keeps a record and a tree, not the package file).

Where Panpak does worse:

- When most of the app changes, an update saves almost nothing: AppImageLauncher between these two
  versions fetches 85.5% of the package.
- The package is larger than the AppImage it comes from: 26.6% for AppImageLauncher, 13.4% for QOwnNotes,
  8.0% for Simplenote (2026-12-09). For AppImageLauncher the update (39.6 MB) is larger than the new AppImage
  (36.5 MB). An AppImage user who updates with a delta tool such as zsync was not measured.

## Start time

Method: the command is one that exits, the same on both sides, and the run must exit with status 0:
`ail-cli --help`, `qownnotes --version` with `QT_QPA_PLATFORM=offscreen`, `prusa-slicer --help`.
Times are measured around `subprocess.run` with a monotonic clock. The commands do not open a window:
the time of the first window is a different measure (see below).

- *Install* and *first start*: a new isolated HOME, `panpak install`, then the first run. Since 2026-11-15 `install` makes the tree, resolves the libraries and fills the cache, so the
  first run has nothing left to build (before, on 2026-10-31, `install` took about 0.1 s and the first start 0.3 to 0.7 s). Five repetitions, each in a new HOME.
- *Later start, warm*: two runs discarded, then ten.
- *Later start, cold*: the files of the package, the tree and the runtime are dropped from the page cache
  (`POSIX_FADV_DONTNEED`) before each of ten runs. Host libraries stay cached.
- *AppImage*: the original file, run through userspace FUSE (libfuse2), warm (two discarded, ten timed)
  and cold (evicted before each of ten runs).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="bench-data/start-dark.svg">
  <img alt="Start time" src="bench-data/start.svg">
</picture>

Measured on 2026-12-09 (main at 93ccf9a, a clean tree, the background job off; `docs/bench-data/start.csv`, output in
`bench-data/readme-2026-12-09/public-start.txt`). Medians in milliseconds (minimum to maximum in brackets):

| App | Panpak, `install` | Panpak, first start | Panpak, later, warm | Panpak, later, cold | AppImage, warm | AppImage, cold |
|---|---:|---:|---:|---:|---:|---:|
| AppImageLauncher Lite | 317 (312-407) | 46 (45-48) | 39 (37-40) | 212 (207-221) | 19 (17-20) | 69 (66-71) |
| QOwnNotes | 541 (507-634) | 50 (49-51) | 44 (41-47) | 234 (226-243) | 188 (184-193) | 274 (272-281) |
| PrusaSlicer | 605 (580-742) | 83 (82-224) | 75 (71-77) | 180 (177-184) | 277 (264-287) | 383 (365-405) |

The table of 2026-12-02 (main ba52df6) gave the same within a few ms: `install` 299 to 583 ms, first start 46 to 84 ms, later warm 39 to 76 ms. The table of 2026-11-19 that the one of 2026-12-02 replaced (`install` 3.6 to 6.3 s) was measured on a tree with changes that were not committed (`08b0ea3-dirty` in its CSV),
and its `install` times could not be reproduced.

What the numbers show:

- **The work of the first start is in `install`.** `install` takes 0.32 to 0.61 s here and makes the app ready: its tree, its libraries and its cache. The first start is then close to a later one
  (46 against 39 ms, 50 against 44, 83 against 75: 6 to 8 ms more), where it took 0.3 to 0.7 s on 2026-10-31. An AppImage has no such step; the time is spent once, at install, and depends on the size of the app and the disk.
- **A later warm start is fast for apps that are not tiny.** For QOwnNotes and PrusaSlicer it is 4.3 and 3.7 times faster than the AppImage, which mounts its image through FUSE at every start.
- **For a very small program Panpak is slower**: `ail-cli --help` takes 39 ms against 19 ms.
- **A cold later start is slow and uneven.** The medians are 180 to 234 ms. The AppImage is also slower cold (69 to 383 ms). The spread was not investigated.

The time to the first window of real GUI apps, with a first start and later starts, is in
[COMPATIBILITY.md](COMPATIBILITY.md) (one first start and the median of five later starts, measured by a
different harness).

## Cost of the isolated view

Method: the same installed app, started alternately with the view and without it, ten pairs after two
discarded pairs. Without the view means bubblewrap is made unusable: the run happens inside a user
namespace wrapper in which `/usr/bin/bwrap` is an empty device (the same method as `tests/view.py`), so
the stub starts the app with Landlock alone. That wrapper has a cost of its own, measured with
`/bin/true`: 0.9 ms alone and 5.6 ms under the wrapper, a difference of 4.7 ms that sits on the "without"
side.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="bench-data/view-dark.svg">
  <img alt="Cost of the view" src="bench-data/view.svg">
</picture>

| App | With the view | Without the view (inside the wrapper) | Difference | Difference plus the 4.7 ms of the wrapper |
|---|---:|---:|---:|---:|
| AppImageLauncher Lite | 41.4 ms | 31.0 ms | 10.4 ms | about 15 ms |
| QOwnNotes | 47.2 ms | 35.5 ms | 11.7 ms | about 16 ms |
| PrusaSlicer | 86.8 ms | 74.0 ms | 12.8 ms | about 17.5 ms |

The view costs about 15 to 18 ms per start on this machine. The last column adds the wrapper's cost on
the assumption that it is the same for these commands as for `/bin/true`, which was not checked. The
"without" side also runs a failed attempt to use bubblewrap at each start (the result of a failure is not
cached), which is small and not separated.

## Fixed cost of a start

Method: `tests/startup_budget.py`. The app is a shell script that exits at once. It is started directly (`/bin/sh script`)
and through the installed launcher, in turn, 40 times each after 3 discarded rounds; the cost is the difference of the
medians. "D-Bus" means the filtered session bus (a systemd scope and `xdg-dbus-proxy`), which the real desktop session
gives and a bare test runner does not. The rows are in [`bench-data/startup-budget.csv`](bench-data/startup-budget.csv).

| Build | D-Bus | Direct | Launcher | Fixed cost |
|---|---|---:|---:|---:|
| main (5c3b3be) | no | 1.1 ms | 41.4 ms | 40.3 ms |
| this branch | no | 1.0 ms | 25.5 ms | 24.5 ms |
| main (5c3b3be) | yes, the stub makes its own scope | 0.8 ms | 57.0 ms | 56.2 ms |
| this branch | yes, the stub makes its own scope (terminal, other launchers) | 1.0 ms | 38.9 ms | 37.9 ms |
| this branch | yes, started in the desktop's scope (`app-gnome-panpak.<id>-<n>.scope`) | 0.9 ms | 26.7 ms | 25.8 ms |
| step 7b (desktop integration) | yes, the stub makes its own scope | 1.0 ms | 41.3 ms | 40.3 ms |
| step 7b (desktop integration) | yes, started in the desktop's scope | 0.9 ms | 26.2 ms | 25.3 ms |
| main after step 13p (cdfc28f) | no | 1.0 ms | 26.6 ms | 25.6 ms |
| main after step 13p (cdfc28f) | yes, the stub makes its own scope (terminal) | 1.0 ms | 42.3 ms | 41.4 ms |
| main after step 13p (cdfc28f) | yes, started in the app's scope (menu) | 1.0 ms | 30.1 ms | 29.1 ms |
| main 08b0ea3, 2026-11-19 (steps 8 and 9 in) | no | 1.0 ms | 26.0 ms | 25.1 ms |
| main 08b0ea3, 2026-11-19 | yes, the stub makes its own scope (terminal) | 0.9 ms | 41.5 ms | 40.6 ms |
| main 08b0ea3, 2026-11-19 | yes, started in the app's scope (menu) | 1.0 ms | 27.8 ms | 26.9 ms |
| main ba52df6, 2026-12-02 | no | 0.9 ms | 29.7 ms | 28.9 ms |
| main ba52df6, 2026-12-02 | yes, the stub makes its own scope (terminal) | 0.9 ms | 43.0 ms | 42.2 ms |
| main ba52df6, 2026-12-02 | yes, started in the app's scope (menu) | 1.0 ms | 32.0 ms | 31.0 ms |
| main 93ccf9a, 2026-12-09 | no | 0.9 ms | 28.2 ms | 27.3 ms |
| main 93ccf9a, 2026-12-09 | yes, the stub makes its own scope (terminal) | 0.9 ms | 43.5 ms | 42.6 ms |
| main 93ccf9a, 2026-12-09 | yes, started in the app's scope (menu) | 1.0 ms | 29.9 ms | 28.9 ms |

The last three rows are the current state (2026-12-09, a clean tree, the background job off, 40 runs each, the commands below, from the same machine as the rows above; the 90th
percentiles are in the CSV). A first run of the same build on the same day gave 27.7, 43.6 and 29.0 ms (`bench-data/readme-2026-12-09/budget-*.txt`). On 2026-12-02
(ba52df6) the first run gave 26.8, 44.3 and 28.9 ms (`bench-data/readme-2026-12-02/budget-*.txt`).
The rows of 2026-11-19 come from the same day and machine as the start table of that day, whose tree had changes that were not committed; the CSV names only the commit. The step 9 work (the
release table, protected mode) is inside them: a start that is not in protected mode looks for one file, and `tests/startup_budget.py --protected` measures a protected start.
Older rows are kept with their labels: they show what each step cost at the time, not what a start costs now.

Rows for step 13p (the private bus: a router process for each app and two proxies) were measured on another day than the rows above, and the
machine was slower that day: in the same series (`main` before and after the step, alternating, two rounds) the step adds 0.3 to 0.8 ms
(terminal 40.5-41.0 against 41.0-41.8 ms; menu 26.9-27.3 against 27.5-27.6 ms). Four runs of the final build gave 40.9 to 42.5 ms from a terminal and 28.5 to
29.4 ms from the menu. The menu rows run the script inside a scope that the portal reads as the app, as the desktop does when it starts an app:

```sh
python3 tests/startup_budget.py --runs 40 --dbus                 # from a terminal: the stub makes its own scope
systemd-run --user --scope --unit app-panpak.org.example.budget-0000a001.scope \
    python3 tests/startup_budget.py --runs 40 --dbus             # as the menu starts it (change the number for each run)
```

What was done: the two `gsettings` queries start with the process and are read at the end of the preparation; the
D-Bus layer (scope and proxy) is built on another thread from the moment the package is verified, the proxy starts while
systemd makes the scope, and the version of the proxy is remembered between starts instead of asking it at every start.
What is left with D-Bus in the slow case is systemd's `StartTransientUnit` (10 to 20 ms), which must finish before bubblewrap starts so that the app is in the scope; the view itself costs about 15 ms (see above).
`PANPAK_DEBUG=1` prints the time of each stage. The CI runs the script as an advisory step (budget 30 ms, 45 ms with D-Bus);
the step moves into the gate after a week of numbers from the runners.

### The check of the menu entry

At every start of an installed app the runtime reads the first 128 bytes of its menu entry and compares the version
(PANPAK-FORMAT.md §3.1.5). `tests/startup_budget.py --entry-csv` reads the time from two `PANPAK_DEBUG` stages ("package
checked" and "menu entry checked"), 200 starts when the entry is current and 50 when it is older (the entry has no version
line, so the entry and the launcher are both rewritten with a temporary file and `fsync`). The rows are in
[`menu-entry-check.csv`](bench-data/menu-entry-check.csv) (2026-11-06; the commit of the build was not recorded).

| Case | Median | p90 |
|---|---:|---:|
| Nothing to do | 0.04 ms | 0.05 ms |
| Entry and launcher older, rewritten | 7.78 ms | 8.60 ms |

The script fails when the first case is above 0.3 ms (it does not fail in the advisory CI step).

## System font cache

The view has an empty `/var`; `/var/cache/fontconfig` is mounted into it read-only. Audacity (converted AppImage, Xvfb), the private font cache
folder removed before each start, seconds to a viewable window, 7 starts per variant ([`audacity-font-cache.csv`](bench-data/audacity-font-cache.csv), 2026-11-06; the commit of the build was not recorded):
with the system cache the median is 0.70 s, without it 1.24 s (the very first start of each variant, with a cold page cache, was 1.17 s and 2.61 s).
With `fc-match` alone the same effect is 446 ms against 48 ms.

## Library resolution

Method: the same installed app, started alternately with the resolution cache and with it disabled
(`PANPAK_NO_ABI_CACHE=1`, a diagnostic switch), ten pairs after two discarded pairs. With the cache off
the stub resolves the libraries at every start: it reads the ELF files, chooses the libraries and runs the
symbol check (see PANPAK-FORMAT.md section 7). The difference is the cost of that work. The symbol check
is part of it and is not timed on its own.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="bench-data/resolution-dark.svg">
  <img alt="Library resolution" src="bench-data/resolution.svg">
</picture>

| App | Cache on | Cache off | Cost of the resolution |
|---|---:|---:|---:|
| AppImageLauncher Lite | 44.7 ms | 57.6 ms | 12.9 ms |
| QOwnNotes | 54.7 ms | 87.7 ms | 33.0 ms |
| PrusaSlicer | 87.2 ms | 108.4 ms | 21.2 ms |

The cache saves the work, not the checks: the signature, the pin, the index, the stub and Landlock are
checked at every start whether or not the cache is used (see `STARTUP-CACHE.md`).

## Time to the window of apps built from source

Method: `tests/apps/run.py --full` with the list of `tests/apps/apps.example.toml` (headless Sway, an isolated HOME for each app, the package built by
`panpak build` in the pinned image): the first start, then five starts, and the median of the five is the time from the start of the launcher to the first
window of the app. Measured on 2026-12-02 (main at ba52df6, a clean tree; the time from Sway's window events, the background job off), two runs of five starts,
the median of each run: Text Editor 0.371 and 0.374 s, qBittorrent 0.195 and 0.155 s, Ghostty 0.262 and 0.263 s
(`bench-data/readme-2026-12-02/harness-source-1.*` and `-2.*`). Measured again on 2026-12-09 (main at 93ccf9a, the same method): Text Editor 0.362 and
0.369 s, qBittorrent 0.193 and 0.194 s, Ghostty 0.259 and 0.254 s (`bench-data/readme-2026-12-09/harness-source-1.*` and `-2.*`). Measured before on 2026-11-09 (cdfc28f, the looks every 50 ms): Text Editor 0.37 s,
qBittorrent 0.16 s, Ghostty 0.27 s; the recipe of the README at that date (Text Editor with a `documents` folder) gave 0.42 s with the same method.

```sh
python3 tests/apps/run.py --apps tests/apps/apps.example.toml --full --group source
```

What these times are. On the host the harness's Sway runs headless with the `pixman` renderer: it offers no dmabuf and no `wl_drm`, so the GTK apps
(Text Editor, Ghostty) draw with llvmpipe on the CPU, not with the machine's GPU. A time to window of the harness is
a comparison between commits, apps or formats on one machine, not the start a user sees on a desktop. The times of 2026-11-09 were taken by looking at the
window list every 50 ms, so they are on steps of about 53 ms; since 2026-12-02 the harness takes the time from Sway's window events and turns the
background job of Panpak off (`PANPAK_NO_BACKGROUND=1`), see [APP-HARNESS.md](APP-HARNESS.md#how-to-read-the-numbers).

## Start of a command-line program

Measured on 2026-11-09. Neovim 0.12 converted from its AppImage, `--version`, later start (the tree is built), `HOME` isolated, 40 runs after 5 discarded: median 31.6 ms, 90th percentile
37.0 ms. The harness gives the same package (`python3 tests/apps/run.py --apps LIST.toml --full neovim`, 32 ms to the first output on 2026-11-09; 31 ms on
2026-12-02 with main ba52df6, `bench-data/readme-2026-12-02/harness-neovim.*`; 32 ms on 2026-12-09 with main 93ccf9a, `bench-data/readme-2026-12-09/harness-neovim.*`); the 40 runs are
`subprocess.run([launcher, "--version"])` around a monotonic clock, as in the start-time table above.

## Chunks shared by two apps built in the same image

Method: `bench/shared_chunks.py` reads the chunk table of two packages (`panpak dump-index`) and compares the chunks by hash. The packages are the ones
`tests/apps/run.py` builds from `tests/apps/apps.example.toml` on the final build of step 13p (2026-11-09). Text Editor (49.2 MB stored) and Ghostty (53.3 MB), both
GTK 4: 2,755 chunks in common, 32.7 MB, which is 67% of Text Editor and 61% of Ghostty by stored bytes; each chunk stored once, the two take 69.8 MB
instead of 102.5 MB (32% less). Measured again on 2026-12-09 with the packages that the harness built on main 93ccf9a: Text Editor 51.6 MB stored and
Ghostty 56.5 MB, 3,494 chunks in common, 37.1 MB, 72% and 66%; each chunk once, 71.0 MB instead of 108.1 MB (34% less;
`bench-data/readme-2026-12-09/shared-chunks.txt`). The gain exists because both were built in one pinned image; an AppImage conversion would rarely share. This is the **potential**, counted in
chunks. The store of step 8 keeps one copy of each identical file, which is measured for two versions of one app (next section, in memory); the disk use of two different apps
in one store is measured in [Against Flatpak](#against-flatpak-disk-bytes-downloaded-translations) (Text Editor and qBittorrent), and a file that differs in one byte of a chunk is stored whole, so the real saving is lower than this count.

```sh
python3 tests/apps/run.py --apps tests/apps/apps.example.toml --group source   # builds the packages in target/apps-harness/pkg
python3 bench/shared_chunks.py target/apps-harness/pkg/text-editor-*.panpak target/apps-harness/pkg/ghostty-*.panpak
```

## Memory of two apps that run at the same time

Measured on 2026-11-16 (commit 3038cdc, Ryzen 7 7735HS, Ubuntu 26.04, kernel 7.0.0-43, ext4, no virtual machine on; the files of the arm were dropped from the page cache before each run).

Question: when two versions of an app are installed and both run, how much memory do they take, with the files of the store shared, with two unpacked copies, and with two AppImages?

Method (`bench/shared_memory.py`, data in [`bench-data/shared-memory.csv`](bench-data/shared-memory.csv) and
[`shared-memory-summary.csv`](bench-data/shared-memory-summary.csv)): QOwnNotes 26.10.8 and 26.10.9 (consecutive releases, official AppImages), on a headless Sway, in an
isolated HOME. Each app runs in its own cgroup scope (`systemd-run --user --scope`), so its processes are exactly the members of the scope. Three arms with the same
flags: **panpak** (both versions installed under two app ids in one store, the isolated view on: files that are the same in the two versions are one inode, a hard link of one blob),
**extracted** (each AppImage unpacked in its own folder: two copies of every file) and **appimage** (the AppImage mounted by userspace FUSE, as in the start benchmarks).
Three cases per arm: new version alone, old version alone, both. After the first window and 10 s of settling, the **PSS** of every process of the scopes is summed
(`smaps_rollup`: each page divided by the number of processes that map it, so a page that two apps share counts once and two private copies count twice). The cgroup counters
(`memory.current`) are in the CSV as a second view. Before each run the files of the arm are dropped from the page cache. Five repetitions; medians below, minimum and maximum are in the CSV.

| Arm | New alone (MiB PSS) | Old alone | Both | Both minus the two alone | Both, cgroup `memory.current` |
|---|---|---|---|---|---|
| panpak (shared files) | 67.7 | 67.6 | 90.8 | -44.4 MiB (-32.8%) | 211.2 MiB |
| extracted (two copies) | 64.6 | 62.9 | 118.8 | -8.8 MiB (-6.9%) | 263.2 MiB |
| AppImage (FUSE) | 79.9 | 77.3 | 148.5 | -8.7 MiB (-5.6%) | 295.0 MiB |

Measured again on 2026-12-09 (main at 93ccf9a, the same command, five repetitions; `bench-data/readme-2026-12-09/shared-memory*.csv`): both versions at once
take 85.7 MiB with panpak, 117.2 MiB with two unpacked copies and 148.7 MiB with two AppImages (27% and 42% less); alone, 71.8 and 69.8 MiB with panpak, 67.3 and
65.8 with the copies, 81.6 and 78.6 with the AppImages; by the cgroup counters, 173.1, 261.0 and 293.7 MiB. That run needed `systemd-run` and `systemctl` to see
the real runtime folder and session bus (`bench-data/readme-2026-12-09/shim/`): since fd17399 `tests/isolation.py`, which the script imports, replaces them, and
without the shims no app starts. The script then wrote rows with ok=0 and exited with status 0; it now stops before anything else with the reason that `systemd-run`
gives, and also when the first start of an app shows no window or an app has no median in an arm (`tests/shared_memory_fails.py`). The option `--use-my-session` now does what the shims did: it gives `systemd-run`, and only it, the runtime folder and the session bus that the script was started with; the apps still get `env -i`. It is for measurements by hand: the CI, `scripts/ci-local.sh` and the tests never use it, and `tests/shared_memory_session.py` checks that without it the session does not reach `systemd-run`. The reading below is about the table of 2026-11-16.

Reading: starting the second version when the new one already runs adds 23.2 MiB with panpak, 54.1 MiB with two unpacked copies and 68.6 MiB with two AppImages (both minus the new alone). With both running, panpak uses 27.9 MiB (24%) less than
two unpacked copies and 57.6 MiB (39%) less than two AppImages; by the cgroup counters, 52 and 84 MiB less. The saving is in file pages only (file PSS of both: 58.2 MiB for panpak, 87.7 for
two copies); private memory of the apps (14.8 MiB of anonymous memory each) is not shared. For one app alone the isolated view costs 3.1 MiB over the unpacked copy (the stub, the
bubblewrap process and the proxy: 4 processes against 1), and the AppImage costs 14 to 15 MiB more than the unpacked copy (the FUSE process).

Limits specific to this measurement:
- One app, two consecutive releases: the best case for sharing (most files are the same). Two different apps share only what they have in common (libraries built from the same source, the runtime
  itself); nothing was measured for that here. The test with two apps that share bundled Qt or GTK libraries is open.
- One process per app in the isolated view cannot be read through `smaps_rollup` (it lives in a user namespace of its own): its `VmRSS` (1.7 MiB per app, upper bound) is in the CSV as
  `unreadable_rss_kib` and is not in the PSS sums. The panpak figures are therefore lower bounds by at most that.
- The apps are idle after startup, headless, software rendering. A used app grows, mostly in private memory.
- Simplenote (Electron) was meant to be a second app of this measure and is not in the data. The reason given here before, a library missing on the host, was never checked: the update benchmark had the same "not installed" for a signing error of its own (see the update size above), so the cause for this one is open.
- PSS counts mapped pages; the cgroup counters also count page cache that the apps read but do not map, charged to the scope that touched it first.

```sh
python3 bench/shared_memory.py --apps qownnotes --reps 5 --use-my-session   # needs sway, bubblewrap, systemd --user and the inputs of bench/inputs.py
```

## Against Flatpak: disk, bytes downloaded, translations

Measured on 2026-12-09 (main at 93ccf9a, the machine above, Flatpak 1.16.6; raw data and the method in detail in
[`bench-data/readme-2026-12-09/`](bench-data/readme-2026-12-09/README.md)).

Method: `bench/against_flatpak.py` installs two apps, first Text Editor and then qBittorrent, in a new isolated HOME for each round, three rounds per side,
alternated, with `LANG=it_IT.UTF-8`. Panpak installs the two packages that the app harness built from `tests/apps/apps.example.toml` (both in the image
`debian-13`), from an address served by `tests/range_server.py` on 127.0.0.1: downloaded is the bodies that the server sent. Flatpak is a user installation
in the same HOME, from Flathub, with `languages` set to `en;it`: downloaded is the bytes that the network interface received during the command (TLS and
HTTP headers included; an idle minute before each round received 73 to 96 kB). Disk is `du -sb` of the HOME (each hard link once). Each install waits for
a 1-minute load under 0.5.

| | Panpak (3 rounds) | Flatpak (3 rounds) |
|---|---|---|
| Downloaded, first app (Text Editor) | 44,053,517 bytes each round (77% of the package) | 599.3, 605.5 and 601.4 MB, plus 1.86 to 1.88 MB to add Flathub |
| Downloaded, second app (qBittorrent) | 24,718,022 bytes each round (40.5% of the package; 139 files were already in the store) | 564.9, 565.1 and 557.1 MB |
| Disk after the two apps (HOME) | 208,370,779 bytes | 3,204,761,085 bytes |
| Translations installed, English and Italian | 26 `.mo` files, 1,106,832 bytes, in the two trees | Locale extensions 23.8 MB (GNOME 51: 11.5 MB, KDE 6.11: 12.3 MB, Text Editor: 24 kB) |
| Translations, every language | 668 `.mo` files, 27,357,109 bytes (one round, `translations.languages "*"`); Text Editor then downloads 51,849,729 bytes and the HOME is 234.6 MB | as Flathub gives it (`remote-info`, not installed): GNOME 51 Locale 1.6 GB installed (392.0 MB download), KDE 6.11 Locale 1.6 GB (402.4 MB), Text Editor Locale 1.4 MB |

Flatpak installed with the two apps their runtimes (org.gnome.Platform 51, org.kde.Platform 6.11) and the extensions it adds by itself:
org.freedesktop.Platform.GL.default 25.08 and 26.08 (each with `-extra`), codecs-extra 25.08 and 26.08 and org.kde.KStyle.Adwaita.

Limits:
- The versions are not the same: Text Editor 48.3 and qBittorrent 5.2.4 built from the example recipes, against 51.0 and 5.3.1 on Flathub.
- On Flatpak the two apps use two different runtimes, so the second app downloads a second runtime. A second GNOME app would download only itself
  (Text Editor itself is 2.5 MB installed, `flatpak list`); with Panpak, a second app downloads the files that the store does not have.
- Flatpak's Locale extensions also carry the translations of every library of the runtime; Panpak installs only the `.mo` files of the domains that the
  files of the app use. qBittorrent keeps its own translations inside its program on both sides (not counted).
- One computer and one network; Flatpak's bytes are counted at the interface, Panpak's at a local server.
- The system installation of Flatpak on this computer holds org.freedesktop.Platform 25.08 with its GL.default 25.08 and codecs-extra 25.08
  extensions (`flatpak-system-list.txt`, read after the rounds); the user installation of every round installed its own copies of those extensions
  (the `list` of `flatpak-*.json`), and neither runtime of the two apps was there. `bench/against_flatpak.py` writes what the system installation holds in its log: a runtime there can make Flatpak's numbers too small.

```sh
python3 tests/apps/run.py --apps tests/apps/apps.example.toml --group source   # builds the packages in target/apps-harness/pkg
LANG=it_IT.UTF-8 python3 bench/against_flatpak.py --every-language target/apps-harness/pkg/text-editor-*.panpak target/apps-harness/pkg/qbittorrent-*.panpak
```

## Sources of the comparison table in the README

The table compares properties, not speed. Each box rests on the official documentation (read on 2026-11-09); where a page could not be read in full or says
nothing, the box says less.

| Box | Panpak | AppImage | Flatpak | Snap |
|---|---|---|---|---|
| One file you can copy | the package, with the libraries it needs; the runtime is installed from it | the file; needs FUSE 2 or extraction ([FUSE](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)) | a single-file bundle exists, "don't include dependencies" (the runtime comes from a repository) ([bundles](https://docs.flatpak.org/en/latest/single-file-bundles.html)) | a `.snap` file; needs snapd and its base snap ([bases](https://snapcraft.io/core22)) |
| Checked | signature and pinned key at every start; every chunk when the tree is made; the tree is not rehashed at every start ([THREAT-MODEL.md](../THREAT-MODEL.md), KL-18) | signing is optional and "an external tool ... needs to be used" to validate; no check when it runs ([signatures](https://docs.appimage.org/packaging-guide/optional/signatures.html)) | repositories are signed with a GPG key that the remote carries ([hosting](https://docs.flatpak.org/en/latest/hosting-a-repository.html)); the pages read do not describe when the client checks | signed assertions that carry the `snap-sha3-384` hash of each snap; the page read does not say when snapd checks it ([assertions](https://snapcraft.io/docs/explanation/security/assertions/)) |
| Sandbox | layered, always on in the isolated view; without bubblewrap only converted apps start, not isolated, after the person allows it | none | "can only access the contents of its sandbox" unless permissions are granted; apps can ask for wide permissions ([basic concepts](https://docs.flatpak.org/en/latest/basic-concepts.html)) | strict confinement is sandboxed; classic and devmode snaps are not ([confinement](https://snapcraft.io/docs/snap-confinement), seen through a search result) |
| Shared runtime to download | none; libraries come from the package and the system | none | yes: "runtimes provide the basic dependencies", installed on the host | base snaps are installed on demand, one copy of each ([core22](https://snapcraft.io/core22)) |
| Root or daemon | none of its own; needs bubblewrap, and xdg-dbus-proxy for the bus (usually there with Flatpak) | none, but FUSE 2 (or extraction) | no daemon of its own for user installs; uses bubblewrap and systemd ([under the hood](https://docs.flatpak.org/en/latest/under-the-hood.html)) | snapd, a background service that must run ([system architecture](https://snapcraft.io/docs/system-architecture)) |
| Delta updates | chunks, measured above | only if the author embeds update information; AppImageUpdate then fetches the missing data with zsync ([updates](https://docs.appimage.org/packaging-guide/optional/updates.html)) | static deltas, if the repository publishes them (`--generate-static-deltas`) ([hosting](https://docs.flatpak.org/en/latest/hosting-a-repository.html)) | store-made deltas, applied with xdelta3 when snapd finds it ([forum](https://forum.snapcraft.io/t/state-of-snap-delta-vs-full-downloads-in-2020/15499)) |

## Limits of these measurements

- One machine, one system, one kernel. The numbers are not portable to other hardware, disks or
  distributions.
- Three apps for the starts and three for the update size, and only two of them are in both. They were
  chosen because they have a command that exits and two consecutive official releases, not to be
  representative.
- The commands exit before any window: the cost of the toolkit and the window system is not in these
  numbers, and it dominates for large GUI apps.
- Few repetitions (five first starts, ten later starts). The minimum and maximum are in the CSV files.
  There is no confidence interval.
- The AppImage baseline uses userspace FUSE (libfuse2) from a local folder, not a kernel FUSE mount,
  and runs `ail-cli --help` and the others directly.
- Page-cache eviction with `POSIX_FADV_DONTNEED` is a way to get a colder start, not a cold boot.
- The update server is on the loopback interface: the times in `update_seconds` are not network times and
  are not used here.
- Disk use of single converted apps (the package and the tree are both kept) was measured in an earlier cycle,
  see [BENCHMARKS-history.md](BENCHMARKS-history.md); the disk of two apps built from source, against Flatpak, is in
  [Against Flatpak](#against-flatpak-disk-bytes-downloaded-translations).
- Memory of apps that run together: one app, two releases, idle (see its section); Flatpak and Snap were not measured.
- The comparison with Flatpak: two apps, one computer, different versions on the two sides (see its section); Snap was not measured.
- Open: the background job of Panpak (`panpak background --exit` when an app ends, `--after-start`) can make a start right after it a few tens of
  ms longer with llvmpipe; the mechanism is not known. The app harness turns the job off while it measures ([APP-HARNESS.md](APP-HARNESS.md#how-to-read-the-numbers)).

## Run the benchmarks again

Build the release binaries first, then:

```sh
cargo build --release --target x86_64-unknown-linux-musl   # needs Zig, see README
python3 bench/inputs.py fetch                              # download and verify the inputs
python3 bench/public_bench.py all                          # writes docs/bench-data/*.csv
python3 bench/make_charts.py                               # writes docs/bench-data/*.svg
```

- `PANPAK_BENCH_DIR` (default `~/panpak-bench`) is where the inputs are kept, in its `public` folder.
- `PANPAK_PUBLIC_BENCH_WORK` (default `target/public-bench`) is the work directory. Every run uses an
  isolated HOME inside it; nothing touches your real store.
- `PANPAK_FUSE_LIB` is the folder of `libfuse.so.2` used for the AppImage side (default
  `~/fuse2/lib/x86_64-linux-gnu`).
- `python3 bench/public_bench.py delta|start|view|resolution` runs one measurement; `--out DIR` changes
  the folder of the CSV files.
- The measurements need `bubblewrap`, `python3` with the `cryptography` package (used to re-sign the test
  packages) and about 3 GB of space (inputs, converted packages and one installed app at a time).
- Run on an idle machine. The charts depend only on the CSV files: the same files give the same SVG, in a light and a dark version (`<name>.svg` and `<name>-dark.svg`).
