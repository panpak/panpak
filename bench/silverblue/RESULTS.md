# Step 9e results: Panpak and Flatpak on Fedora Silverblue

All comparisons: same VM (A), Panpak code of main between 2026-11-30 and 2026-12-01 (the commit is given for each row).
Both VMs run on one host (AMD Ryzen 7 7735HS); their disk images are on an external USB SSD (Samsung T7 Shield, LUKS, ext4); the guests use btrfs.

This page is a reference: for each topic it gives the numbers of the two formats side by side, the conditions of the measure, its limits and, where it is known,
the cause. The method is in [PROCEDURE.md](PROCEDURE.md). The raw data of every number is in [docs/bench-data/9e/](../../docs/bench-data/9e/README.md), except
where a row says otherwise. The measures of 2026-11-22, made on two VMs with older code, are kept apart at the end ([Earlier measures](#earlier-measures-2026-11-22)).

Apps: GIMP 3.2.8, Kdenlive 26.08.3 (update from 26.08.2), ONLYOFFICE Desktop Editors 10.0.0 (update from 9.4.0) and qBittorrent.

## How to read this page

- **The machine.** VM A (`silverblue-panpak`): Fedora Silverblue 45, kernel 7.3.4-300.fc45, 4 vCPU, 3D off (software drawing). It is reverted to the
  same clean snapshot before each session, and Flatpak and Panpak are both measured on it. VM B (`silverblue-flatpak`), a clone of the same image, appears only in the
  earlier measures.
- **Units.** MB = 10^6 bytes everywhere on this page. Times are CET.
- **First start** is a start with a clean profile and cold caches of the VM: the app installed, its profile and cache moved aside, the caches of the VM dropped. It is not
  the first start after an install. Dropping the caches of the guest is not a cold disk: the host keeps the pages of the disk image
  ([COMPATIBILITY.md](../../docs/COMPATIBILITY.md#the-compiled-python-files-of-gimp-328-measured-2026-11-30)).
- **Start time** is the time to the first frame of the main window (never a splash screen or a dialog of the first start), read from the window extension of the bench
  ([What is measured as a window](#what-is-measured-as-a-window)).
- **Bytes** are the receive counter of the network interface of the VM before and after the operation: TLS and headers included.
- **Space** is `du` of the folders that each system writes ([PROCEDURE.md](PROCEDURE.md), section 3).
- **n** is 3 for most rows. No statistical test is made.

## What the Panpak packages are

**GIMP, Kdenlive and ONLYOFFICE on the Panpak side are conversions made by us** of the official AppImages of their authors (`panpak convert`), signed with one key, the key of the converter. They are **not packages made or signed by the
authors**, and `[origin]` of each says so (the file it was made from, its SHA-256, `signed_by_upstream = false`). Each AppImage was checked against the SHA-256 that its author publishes. A conversion carries what the AppImage carries, and what a
native package could save is not measured here. **qBittorrent is not a conversion**: it is built from the source with `panpak build` (libtorrent 2.1.2 like the Flatpak) and is in the series as the example of the build pipeline, not as a centre of the
comparison; it is the fourth app because it shares the KDE 6.11 runtime of Kdenlive, which is what shows the sharing of a Flatpak runtime. The Flatpak apps come from Flathub.

## What a person receives with Silverblue (the base)

On Fedora Silverblue **many GNOME apps already arrive as Flatpaks of Fedora, with the runtime of Fedora**: Text Editor, Calculator, Calendar, Characters, Connections, Contacts, Decibels, Extensions, Logs, Loupe, Maps, NautilusPreviewer,
Papers, Snapshot, Weather, Disk Usage Analyzer (baobab), Clocks, Font Viewer and Fedora Media Writer, on `org.fedoraproject.Platform` 45. They are on both machines (the Panpak machine is a clone) and they stay: they are part of what
a person has. The apps measured here come from Flathub for the Flatpak side, with the runtimes of Flathub (GNOME 51, KDE 6.11,
freedesktop 25.08), which are not the runtime of Fedora: nothing is shared with the apps that Silverblue brings, and the first app of each runtime pays the whole of it.

## First start

Clean profile, cold caches of the VM, VM A, 2026-11-30. File: [`first-start.csv`](../../docs/bench-data/9e/first-start.csv).
Rounds 1-3 ran with a process poller (`/proc` read about every 1 ms); round 4, where there is one, without it. Round 1 is the first start of its session for each format, except ONLYOFFICE: its first tries had no display and were run again, so its rounds come after them
(the rows with `ok = false`; the trial numbers of the Panpak rows that were run again are 1, 1, 2 in the file).
The language of the session was `C` for both formats.

| App | Panpak (build) | Flatpak (Flathub) |
|---|---|---|
| GIMP 3.2.8, compiled Python files made by the runtime | 8.8874, 8.8556, 8.9157 s (09fa80f; the rounds came after one warm-up start) | 12.9397, 9.5444, 9.7284 s; round 4: 9.6049 s |
| GIMP 3.2.8, without compiled Python files | 13.4907, 11.2258, 11.169 s; round 4: 11.1153 s (033d605) | (the same rounds as above) |
| Kdenlive 26.08.3 | 5.0012, 3.5643, 3.3365 s (033d605) | 7.6579, 6.6288, 2.9844 s |
| ONLYOFFICE 10.0.0 | 2.5963, 2.3143, 1.1965 s (033d605) | 3.7956, 1.6495, 1.6028 s |
| qBittorrent | 0.8193, 0.485, 0.4974 s (033d605) | 2.7751, 1.3473, 1.1538 s |

Conditions and limits:
- The GIMP rows with compiled Python files and the Flatpak rows are on the same VM but in two sessions of 2026-11-30: the Panpak rounds with build 09fa80f,
  the Flatpak rounds in the session of build 033d605. The Panpak rounds came after one warm-up start; Flatpak's round 1 is the first round of its session.
- The cause of the earlier gap of GIMP is known and was dealt with in two changes ([CHANGELOG.md](../../CHANGELOG.md)): the record of the environment of the start
  script (GIMP's `AppRun` set `LD_LIBRARY_PATH` and `LD_PRELOAD`, which every plug-in inherited; PANPAK-FORMAT.md §7.5), and the compiled Python files made by the
  runtime (PANPAK-FORMAT.md §7.6). The measure of the compiled files is described in
  [COMPATIBILITY.md](../../docs/COMPATIBILITY.md#the-compiled-python-files-of-gimp-328-measured-2026-11-30).
- ONLYOFFICE needs X11. The first try of both formats had no display and showed no window within 120 s (rows with `ok = false` in the file); it was run again with the
  display of the session.
- qBittorrent: Flathub had 5.3.1 that night (the reading of 2026-11-21 in [PROCEDURE.md](PROCEDURE.md) was 5.3.0); the Panpak package is 5.3.0 built from source. The versions differ.
- The conversions used that night were made on the VM with build 033d605, after the icon cache change (see [The cache of the icons of a conversion](#the-cache-of-the-icons-of-a-conversion)).
- The spread is wide for Kdenlive and ONLYOFFICE (n = 3).

## Later starts

No measure of later starts with both formats on VM A. The later starts of 2026-11-22 (two VMs, older code) are in [Earlier measures](#earlier-measures-2026-11-22).

## Updates

Kdenlive 26.08.2 -> 26.08.3 and ONLYOFFICE 9.4.0 -> 10.0.0, VM A, n = 3 per app and format. A clean state that holds only the previous version, then the update.
Files: [`update-panpak.csv`](../../docs/bench-data/9e/update-panpak.csv) (made by [`pclean.py`](pclean.py)) and
[`update-flatpak.csv`](../../docs/bench-data/9e/update-flatpak.csv) (made by [`fpclean.py`](fpclean.py)).
Dates: Flatpak 2026-11-30 23:54 to 2026-12-01 00:15; Panpak 2026-12-01 06:51-07:10, build f335997.

| | Panpak | Flatpak |
|---|---|---|
| Kdenlive: bytes on the interface | 46,227,588 / 46,223,233 / 46,232,372 (46.22-46.23 MB) | 75,401,451 / 75,190,440 / 75,307,043 (75.19-75.40 MB) |
| Kdenlive: bytes that Panpak counts | 45,820,541 in each round | - |
| Kdenlive: wall time of the command | 6.4 / 6.6 / 7.5 s | 3.7 / 2.9 / 3.2 s |
| Kdenlive: what was fetched | 661 patches, 34,246,091 bytes, and chunks | 282 objects, no static delta |
| ONLYOFFICE: bytes on the interface | 64,772,011 / 64,818,819 / 64,826,630 (64.77-64.83 MB); a fourth round with debug output: 64,818,400 | 137,232,312 / 137,225,723 / 137,221,859 (137.22-137.23 MB) |
| ONLYOFFICE: bytes that Panpak counts | 64,403,348 in each round | - |
| ONLYOFFICE: wall time of the command | 6.8 / 6.6 / 6.8 s; debug round 6.3 s | 4.7 / 4.5 / 5.2 s |
| ONLYOFFICE: what was fetched | 312 patches, 52,734,059 bytes (debug round), and chunks | 1,532 objects, no static delta |

Conditions:
- The idle traffic in the 60 s before each update was 1,560 to 2,971 bytes on both formats (column `idle_60s_bytes`).
- Panpak: the conversions were made again on 2026-12-01 with main f335997 at level 19 and with patches (PANPAK-FORMAT.md §4.1), served by the host over HTTPS. The Kdenlive
  rounds ran with `PANPAK_DEBUG=1`; the ONLYOFFICE rounds 1-3 without it, and a fourth round with it.
- Flatpak: a clean user installation that holds only the previous commit, then `flatpak update --no-related` to the newer commit from Flathub (the `Locale`
  extension is left out; Panpak has no such split). The update moved the app only; the runtime stayed as it was.
- The network paths differ: the Panpak packages come from the host, Flatpak from Flathub. The bytes are compared; the times include each download.
- The caches differ: before each Panpak update the caches of the VM were dropped (`pclean.py`), so the read of the installed files is a cold read; before each
  Flatpak update they were not (`fpclean.py`), and the repository had just been written by the install of the previous commit, so its objects were likely in memory.
  The times of the two formats are therefore not measured from the same state of the disk cache.

**Where the time of a Panpak update goes (Kdenlive).** Three more rounds under the sampler [`phases.py`](phases.py), which stamps the output lines and reads the counters every
50 ms; under the sampler the Panpak totals were 8.3-8.9 s (6.4-7.5 s without it) and the Flatpak ones 3.1-3.6 s (2.9-3.7 s without); the overhead of the sampler itself was not measured. File: [`update-phases-kdenlive.csv`](../../docs/bench-data/9e/update-phases-kdenlive.csv).
Seconds from the start of the command.

| | round 1 | round 2 | round 3 |
|---|---|---|---|
| Panpak: list of usable patches ready (the installed files that the patches start from are read and checked first) | 2.185 | 1.67 | 1.939 |
| Panpak: end of the download | 3.116 | 2.485 | 2.821 |
| Panpak: the new tree (duration, debug line of the stub) | 4.452 | 5.029 | 5.309 |
| Panpak: total | 8.307 | 8.449 | 8.936 |
| Flatpak: end of the download | 1.239 | 1.274 | 1.155 |
| Flatpak: total | 3.601 | 3.062 | 3.25 |

The download of Panpak, from the list of patches to its end, took 0.8-0.9 s for about 46 MB.

**What a Panpak update writes (Kdenlive).** One round under `strace` and snapshots of the store, 2026-12-01, build f335997.
File: [`update-writes-kdenlive.csv`](../../docs/bench-data/9e/update-writes-kdenlive.csv).
- The new tree has 11,940 files; 9,583 of them are hard links to blobs already in the store. Unchanged files rewritten: 0 bytes.
- 2,354 new blobs, 531,319,541 bytes: the files whose content changed. Also written: 43,032,415 bytes in `staging` (the patches and their work files) and 924,907 bytes of
  index and signature.

**The cause of the content written.** Between the two Kdenlive AppImages 2,353 files changed, 531,124,242 bytes. Matched by name with the Flathub installation of Kdenlive
26.08.2 and its runtime `org.kde.Platform` 6.11 (a shared library by its name without the version):
[`update-changed-files-in-flatpak.csv`](../../docs/bench-data/9e/update-changed-files-in-flatpak.csv).

| Where a file of the same name is in Flatpak | Files | Bytes |
|---|---|---|
| only in the runtime | 1,697 | 354,557,840 |
| in the app and in the runtime | 194 | 42,853,204 |
| only in the app | 89 | 74,024,109 |
| nowhere (data files, translations, the AppImage's own files) | 373 | 59,689,089 |

The AppImage carries libraries (ICU, Qt 6, KDE Frameworks, OpenSSL) that in Flatpak are in the runtime, and this update of Flatpak did not change the runtime. The match is by
name, not by content.

**The check of the base files.** Before it asks for a patch, an update reads each installed file that the patch starts from and checks its BLAKE3 (PANPAK-FORMAT.md §4.1).
Since commit 7b52ea5 (pull request #143) the files are read on several threads. Main f335997 and main 89dfc4a (which has it), alternated in one session, under the sampler, 3 rounds each
([`update-base-check-ab.csv`](../../docs/bench-data/9e/update-base-check-ab.csv)): list of patches ready at 2.08, 1.061, 1.27 s against 1.249, 0.898, 0.567 s;
totals 8.486, 7.055, 7.736 s against 9.156, 7.14, 6.579 s. The check of the base files ends earlier in every pair; the total is not clearly changed.

**When the update runs.** The times above are those of `panpak update` run by hand, with the app closed. The background job does the same work with
`panpak update --stage` at the lowest CPU and I/O priority: it downloads and makes the new version while the app may run, and the new version is applied when no copy of the
app runs, at the exit of the last copy or at the next start (PANPAK-FORMAT.md §6.6 and §6.7; README, "Status and limits"). The background path was not timed here.

## Install

No install was measured with both formats on VM A. The installs of 2026-11-21 and 2026-11-22 (two VMs, older code) are in [Earlier measures](#earlier-measures-2026-11-22).
The install times of 2026-11-30 (a local package and an isolated home) used another method and are not given here.

## Disk space

**During an update** (the same rounds as [Updates](#updates)):

| | Panpak: growth of the store | Flatpak: growth of the repository |
|---|---|---|
| Kdenlive 26.08.2 -> 26.08.3 | +532,516,003 bytes (+532.5 MB) in each round | -5,961,969 bytes in each round |
| ONLYOFFICE 9.4.0 -> 10.0.0 | +607,633,519 to +607,633,521 bytes (+607.6 MB) | -230,220,465 bytes in each round |

Panpak keeps the previous version so that it can go back: the previous version stays until the installed version has worked, and always when the person asked for it
(`panpak keep-previous`), PANPAK-FORMAT.md §6.10, "Kept versions and the outcome of starts"; what `panpak gc` takes out is in §6.8. For Kdenlive the growth is
about the 2,354 new blobs (531,319,541 bytes) plus the index and signature (924,907 bytes), together 271,555 bytes less than the growth: see "What a Panpak update writes" under [Updates](#updates). Flatpak prunes the objects of
the previous commit after the update.

**Once the new version is proven** (2026-12-02, VM A, build ba52df6, Kdenlive 26.08.2 -> 26.08.3, one session): the previous version stays until the new one has
had 3 good starts (§6.10); after three starts from the menu closed from the window by a person, and the collection that followed, Panpak's whole data folder
(`du -sb ~/.local/share/panpak`, the app's data included) was **+1.3 MB** against before the update (+532.5 MB right after it; the +1.3 is derived, since other
apps were installed in between). Flatpak's user installation (`du -sb ~/.local/share/flatpak`) grew **+2.0 MB** for the same update in that session, but there
the new version had been installed first and then set back, and after that its objects stay in the repository (seen on 2026-11-30): the clean measure of the
repository alone is -6.0 MB (the rounds of 2026-12-02 in
[`updates-2026-12-02/`](../../docs/bench-data/updates-2026-12-02/)). Files:
[`disk-2026-12-02/`](../../docs/bench-data/disk-2026-12-02/).

**After an install:** see [Earlier measures](#earlier-measures-2026-11-22).

## Exit

No exit was measured with both formats on VM A. The exit on a signal (2026-11-22) and the exit after a window close of Kdenlive (2026-11-25) are in
[Earlier measures](#earlier-measures-2026-11-22).

## Functions

**The permissions of each side** are in [PROCEDURE.md](PROCEDURE.md), section 2: Flatpak as the manifest of Flathub asks; Panpak as `convert` is told
([conversions/](conversions/)), the functions that the Flatpak gives as far as Panpak has an equivalent.

**GVfs.** With `gvfs = true` (GIMP's conversion declares it), network locations work: on VM A on 2026-11-30, GIMP wrote through `smb://` and through the FUSE tree of GVfs in
both formats, 1 trial per route and format ([COMPATIBILITY.md](../../docs/COMPATIBILITY.md#writing-through-gvfs-into-the-folder-of-the-installer-2026-11-30); the limit that
comes with it is KL-33 of [THREAT-MODEL.md](../../THREAT-MODEL.md)). The check for updates of GIMP stays off in the conversion (`conversions/gimp-gimprc.append`: Panpak
delivers the updates).

**Dark mode and portal dialogs for Qt apps** (Kdenlive, ONLYOFFICE): not measured. The AppImages bring their own Qt without the platform theme plugin
`platformthemes/libqxdgdesktopportal.so`, which in the Flatpak comes with the KDE runtime; the converter prints a warning for it.

### Functions of the Flatpaks that the conversions do not have

These are functions for which Panpak has no way yet.

- **Every folder, by path (`--filesystem=host`).** All three Flatpaks have it. The conversions give the user folders where the app works, in read and write, and the file dialog of the portal; a file elsewhere by path is not reachable. For Kdenlive, a project that
  points at a clip in another folder is the case that shows it.
- **Graphics tablets and other devices (`--device=all`)** in GIMP and Kdenlive: Panpak has `permissions.devices` with the categories `gamepad` and `camera` (notices of plugging only); `input` and `usb` are names that are reserved and not implemented, so a tablet has no way in.
- **UDisks2 on the system bus** (Kdenlive mounting a drive), and the **screenshot and file manager services** of the session that GIMP asks: no equivalent.
- **An app built on a base newer than the glibc of the machine is refused.** The Flatpak brings its runtime and its glibc; Panpak uses the glibc of the system and `panpak install` refuses a package that needs a newer one (`PANPAK-E2005`). The machines have glibc 2.44 and it
  does not bite here; a reader with an older Fedora would meet it (a package built on an older base runs on more systems, and that is a choice of whoever builds the package).
- **The platform theme plugin of Qt** (above): the cause is in what the AppImage carries; the plugin must match the version of the Qt of the app.

### Holes to close (principle 3)

A function that does not work with Panpak because the conversion lacks a permission that the Flatpak has is a hole to close, because security is never bought by removing
features. Each entry names the operation, the missing permission and the app.

| App | Operation | Permission of the Flatpak that Panpak lacks | Status |
|---|---|---|---|
| Kdenlive, ONLYOFFICE | The dark mode of the system, and the file dialogs of Qt through the portal (the converter warns: "a Qt app without the platform theme plugin `platformthemes/libqxdgdesktopportal.so`") | the platform theme plugin that the KDE runtime of the Flatpak brings, built for its Qt | open; not measured |
| GIMP, Kdenlive, ONLYOFFICE | Opening a file by path outside the user folders; a graphics tablet in GIMP; a camera or capture device in Kdenlive; mounting a drive from Kdenlive | `filesystem=host`, `device=all`, UDisks2 | open; no results of these operations on this page |
| GIMP | Network locations and the check for updates through GVfs | `org.gtk.vfs.*` | network locations: given by `permissions.gvfs` (above); the check for updates is off in the conversion |

**Direction for the Qt theme plugin hole (to study, no code yet).** How to give a converted app the platform theme plugin that is right for **its** version of Qt: a plugin per Qt version that Panpak (or the package) brings,
chosen by the Qt that the converter finds in the tree (it already sees `libQt*` and the platform plugins), so that the app follows the dark mode and uses the portal for its dialogs without the app being rebuilt.

**Direction for GVfs (to study, no code yet).** `permissions.gvfs` gives the app the GVfs of the session, as Flatpak's `--talk-name=org.gtk.vfs.*` does, and it weighs as the
whole home folder (PANPAK-FORMAT.md §3.1.5). The direction is a GVfs **inside the sandbox of the app, on its own private bus**, with only the parts of it that the app needs,
so the app gets the function and no more than the function.

### The cache of the icons of a conversion

Without `icon-theme.cache` in an icon theme folder, Qt looks up each icon file by file at the start
(for qBittorrent built from source: 49,388 failed lookups and 0.414 s to the window, against 107 and 0.208 s with the cache;
[SOURCE-BUILD.md](../../docs/SOURCE-BUILD.md), section 6.5). Since 2026-11-23 `pack`, which `convert` and `build` use, makes the cache in Rust
for every icon theme folder that has icons and none ([PANPAK-FORMAT.md](../../PANPAK-FORMAT.md), "Caches that the writer makes"); no tool is
run. The conversions of series 3 and 4 were made on 2026-11-21, before that change: they have no cache, and their start times include that
cost, which was not measured for these apps. The conversions of the measures of 2026-11-30 and 2026-12-01 were made after it.
Checked on 2026-12-01 for Kdenlive: both conversions made with main f335997 carry the cache in `hicolor`, `Breeze_Light` and `breeze_cursors` (the list of the files: [`icon-caches-kdenlive.txt`](../../docs/bench-data/9e/icon-caches-kdenlive.txt)). ONLYOFFICE was not checked.

## What is measured as a window

The time is the time to the first frame of the **main window** of each app, found by the id of the app and by its title, with the same rule for both formats; never the screen of start (GIMP, Kdenlive) and never a dialog of the first
start (the legal notice of qBittorrent, the welcome and the quick settings of Kdenlive, the welcome of GIMP: written as already accepted before the first start, the same on both sides). The table of the main windows
is in `PROCEDURE.md` (section 3), the title of the window taken is in every line of the results, and a person watched each app start on the machine and confirmed that the time matches the complete window.

## Wayland and the desktop (a limit of GNOME, not of the formats)

On GNOME the Wayland compositor (Mutter) does not support security contexts. An app of either format gets the normal socket of the session and so has the same powers over the desktop (reading what other windows show, sending input) with Panpak and with Flatpak. `panpak doctor` says it as a note. It is a limit of GNOME that applies equally to the two sides and does not change the comparison of the sandboxes.

## Limits

- One host and two VMs, 3D off (software drawing), no real GPU. Only VM A is used for the comparable data.
- The Panpak packages of GIMP, Kdenlive and ONLYOFFICE are conversions made by us, not packages of the authors.
- Few trials (n = 3 for most rows) and no statistical test.
- The network paths differ: the Panpak packages are served by the host over HTTPS on the VM network, Flatpak downloads from Flathub. Bytes are compared; download times are
  not a like-for-like measure of the network.
- Not measured: dark mode and portal dialogs for Qt apps; the exit after a window close for apps other than Kdenlive.
- Not reported on this page: the operations of PROCEDURE.md section 6, the sandbox table of section 7, the SBOM check of section 8, and the time of an update in the
  background.

## Earlier measures (2026-11-22)

These rows are kept apart from the data above: they use older code (before 2026-11-29: before the record of the start script and the compiled Python files) and two
different VMs, Flatpak on VM B and Panpak on VM A, which are not equal in content. All of them (and the close test of 2026-11-25) were measured before TRIM was on in the VMs (2026-11-23); the data above (2026-11-30 and 2026-12-01) are with it. They will be measured again at the periodic measure at the end of step 12a1.

Series 1 and 2 are Flatpak (orders GIMP, Kdenlive, ONLYOFFICE, qBittorrent and the reverse); series 3 and 4 are Panpak (Kdenlive, ONLYOFFICE, qBittorrent and the reverse:
no GIMP). Files: [`previous-2026-11-22/`](../../docs/bench-data/9e/previous-2026-11-22/), one `summary.json` per series (`silverblue_bench.py summarize`). Values are
median (minimum-maximum); "series 1 / 2" and "series 3 / 4" give the two series of each format.

The update rows of these series are not given: the Panpak packages were made before the patches (#96), and the Flatpak bytes of Kdenlive (22.9 MB) are not explained and
do not match the measure of 2026-11-30 above. Also not given: the first-start rows of these series (first start after an install, two VMs, older code; the cold first starts of
2026-11-30 above replace them), the first install of each series (`position0`, n = 1), and the Kdenlive `close-exit` row of series 2 (median 150.01 s: an invalid
test, the script took the close of the splash screen for the close of the window).

### Install

`cycle`: remove the app with its data, drop the caches, install; n = 3. For Flatpak, `flatpak uninstall --unused` also removes a runtime that no other installed app
uses, so GIMP (GNOME 51) and ONLYOFFICE (freedesktop 25.08) download their runtime in each cycle, while Kdenlive and qBittorrent share KDE 6.11 and find it installed.
Panpak shares no runtime between apps.

| App | Panpak bytes, series 3 / 4 | Panpak space | Panpak time | Flatpak bytes, series 1 / 2 | Flatpak space | Flatpak time |
|---|---|---|---|---|---|---|
| GIMP | not in series 3 / 4 (below) | | | 622.2 / 622.3 MB | 1,823.6 / 1,823.6 MB | 126.0 s (124.8-130.2) / 120.3 s (115.9-126.0) |
| Kdenlive | 255.8 / 255.8 MB | 767.2 / 767.2 MB | 29.6 s (28.6-38.2) / 29.6 s (29.2-38.9) | 121.4 / 121.4 MB | 310.1 / 310.1 MB | 30.9 s (29.7-34.5) / 32.6 s (29.2-35.3) |
| ONLYOFFICE | 487.1 / 487.1 MB | 1,251.0 / 1,251.0 MB | 51.4 s (47.9-57.0) / 55.0 s (54.6-57.5) | 598.6 / 596.9 MB | 1,588.6 / 1,580.6 MB | 92.1 s (88.9-93.9) / 96.2 s (91.2-105.6) |
| qBittorrent | 63.9 / 64.0 MB | 132.1 / 132.1 MB | 5.6 s (5.3-5.8) / 6.8 s (6.3-6.9) | 17.1 / 15.3 MB | 33.7 / 25.7 MB | 4.2 s (4.0-5.3) / 5.6 s (5.4-5.9) |

The first app of a series, installed with nothing of its system on the disk (n = 1 each): Flatpak GIMP 702,183,092 bytes (702.2 MB), 2,117.8 MB of space, 161.9 s
(series 1); Flatpak qBittorrent 609.5 MB, 1,980.9 MB, 141.7 s (series 2); Panpak Kdenlive 255.8 MB, 781.2 MB, 54.2 s (series 3); Panpak qBittorrent 64.0 MB, 146.1 MB,
6.3 s (series 4).

GIMP on Panpak was measured in a separate run on VM A on 2026-11-21 (n = 5 cycles): 282.9 MB, 854.6 MB of space, 40.6 s (31.9-42.3); rows in
`docs/bench-data/9e/previous-2026-11-22/s3-panpak-full-gimp-2026-11-21.csv`.

### Later starts

`warm`: 10 starts one after the other, 3 s apart.

| App | Panpak, series 3 / 4 | Flatpak, series 1 / 2 |
|---|---|---|
| GIMP | 2.93 s (2.87-2.97), n = 15, separate run of 2026-11-21 (`docs/bench-data/9e/previous-2026-11-22/s3-panpak-full-gimp-2026-11-21.csv`) | 3.02 s (2.92-3.17) / 2.91 s (2.61-3.05) |
| Kdenlive | 1.94 s (1.88-2.04) / 1.96 s (1.76-2.33) | 2.27 s (2.22-2.56) / 2.12 s (2.04-2.25) |
| ONLYOFFICE | 0.54 s (0.39-0.56) / 0.55 s (0.50-0.58) | 0.58 s (0.49-0.61) / 0.54 s (0.43-0.58) |
| qBittorrent | 0.29 s (0.25-2.16) / 0.29 s (0.25-2.11) | 0.45 s (0.36-0.51) / 0.41 s (0.34-0.49) |

### Start after a reboot

`after-reboot`: one start per boot, 45 s of quiet after the window extension is up; n = 3.

| App | Panpak, series 3 / 4 | Flatpak, series 1 / 2 |
|---|---|---|
| GIMP | not measured | 7.38 s (7.13-7.55) / 7.06 s (6.88-7.26) |
| Kdenlive | 3.72 s (3.61-4.58) / 3.82 s (3.62-8.28) | 7.16 s (6.91-7.29) / 6.84 s (6.26-9.66) |
| ONLYOFFICE | 1.77 s (1.76-2.25) / 2.50 s (1.89-5.30) | 2.74 s (2.62-4.94) / 2.91 s (2.32-5.24) |
| qBittorrent | 0.92 s (0.86-1.12) / 0.96 s (0.92-1.02) | 1.66 s (1.58-1.71) / 1.54 s (1.49-1.57) |

### Exit on a signal

4 s after the first frame of the main window every process of the app's scopes gets a SIGTERM; the script waited at most 30 s in series 1 and 20 s in series 2 (the medians of the Flatpak of Kdenlive, 30.06 s and 20.1 s, are those limits; in series 3 and 4, Panpak, every exit was clean before the limit), then the exit is written as not clean and the
rest is ended by force ([PROCEDURE.md](PROCEDURE.md), section 3). n = 17 per app and series; "not clean" counts the exits that were not clean.

| App | Panpak, series 3 / 4 | not clean | Flatpak, series 1 / 2 | not clean |
|---|---|---|---|---|
| GIMP | not measured | | 0.07 s (0.06-0.29) / 0.07 s (0.06-0.30) | 0 / 0 |
| Kdenlive | 0.25 s (0.24-1.71) / 0.25 s (0.24-1.08) | 0 / 0 | 30.06 s (20.12-30.21) / 20.1 s (20.03-20.19) | 17 / 17 |
| ONLYOFFICE | 0.25 s (0.23-1.93) / 0.25 s (0.04-1.51) | 0 / 0 | 1.32 s (1.08-2.79) / 1.30 s (1.08-3.53) | 0 / 0 |
| qBittorrent | 0.25 s (0.24-1.95) / 0.03 s (0.03-1.32) | 0 / 0 | 0.24 s (0.23-2.59) / 0.24 s (0.23-1.10) | 0 / 0 |

The Flatpak of Kdenlive did not leave on the signal in any of the 34 trials.

### Exit after a window close (2026-11-25, Kdenlive)

The window extension asked the main window to close; Panpak on VM A, Flatpak on VM B; n = 3 per format. Made with an option
of `close-test` (`--by delete`) that is not in the bench of this repository; the rows are in `docs/bench-data/9e/previous-2026-11-22/kdenlive-close-2026-11-25.csv`.

| Kdenlive 26.08.3 | Panpak | Flatpak |
|---|---|---|
| request -> window closed | 0.052-0.082 s | 0.049-0.252 s |
| request -> no process left in the scope | 1.95-1.97 s | 0.45-0.65 s |
| clean exit, configuration written | 3 of 3 | 3 of 3 |

The time to the end of the scope on Panpak is consistent with the wait of the router of the private bus, 1.5 s after the last copy of the app for another one
(`LAST_WAIT` in `panpak-stub/src/busrouter.rs`); Flatpak has no such process. No measure separates that wait from the rest. The exit after a window close of the other apps was not measured.
