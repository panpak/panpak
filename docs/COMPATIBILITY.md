# Compatibility tests with real AppImages

> Since Step 9 PR 5 there is no `allow_missing`: `pack` works out which libraries only modules, or programs that the entry does not run, ask for (PANPAK-FORMAT.md §7.2). The rows below were measured before, with the list of libraries that the harness allowed by name; they are kept as they were measured.

Status: second round of tests. The build under test has the fixes listed under Defects (string table limit, loader symbols, reachable sockets, stale lock files, a library name with a path); the first round was made before them. X11 on Xvfb only
(no headless Wayland compositor was available), isolated HOME, one app at a time. Converted
packages are local and are not redistributed. Times are the first window that appeared (it can be
a splash or a first-run dialog); "first" is the first start after install, "later" the median of 5.

## Discovery note: GTK 4

No app with an AppImage published by its author was found for GTK 4. Looked at: Czkawka (raw
binaries only), Gaphor, Foliate, Rnote, Lutris, Anki, Zrythm, Pinta, Ghostty (no AppImage);
the AM list only has unofficial or very small GTK 4 apps. GTK 4 is left for the "Flathub without
Flatpak" phase. Inkscape's site was unreachable, so it was not added.

## Results

| App | Type | Result | Window first / later | Notes |
|---|---|---|---|---|
| MuseScore Studio 4.7.6 | Qt 6 | works | 0.46 s / 0.48 s | needs `--entry bin/mscore4portable`; an absolute symlink in the image (a man page) had to be removed by hand, now `convert` leaves it out and says so; has an internal AppImage updater; no sound server in the lab (ALSA error) |
| PCSX2 2.8.2 | Qt 6, Vulkan/GL | works (setup wizard) | 1.25 s / 0.32 s | no game or BIOS tried |
| qBittorrent 5.3.0 | Qt 6, tray | works | 1.36 s / 0.42 s | legal notice pre-accepted in config; stale `lockfile` after a kill (fixed in round 2: 10 kills, 10 starts); a second copy given a `magnet:` address handed it over and exited 0 |
| Krita 6.0.4 | Qt 6 | works | 6.06 s / 1.1 s | |
| Jitsi Meet 2026.10.0 | Electron | works | 2.38 s / 0.69 s | second copy given `jitsi-meet:` exited 0, first stayed; needs `allow_missing` for `libdbus-glib-1.so.2`, `libffmpeg.so`, `libindicator3.so.7`; no meeting, camera or microphone tried |
| Obsidian 1.14.5 | Electron | works | 2.56 s / 0.77 s | same `allow_missing` family; second copy given an `obsidian:` address exited 1 |
| Zulip 5.13.2 | Electron, tray | works | 1.84 s / 0.80 s | same `allow_missing` family; no account |
| Neovim 0.12.6 | terminal | works | 0.54 s / 0.19 s (`--version`) | writes a file in the `documents` folder |
| Nextcloud 35.0.1 | Qt 6 + KF6, tray | converts now; does not start | | 39 `allow_missing` libraries, the image expects KDE Frameworks 6 of the host (`KZip`, `libKF6*`); D-Bus: `RequestName`, `Activate` |
| PrusaSlicer 2.8.1 | GTK 3 | works | 1.37 s / 0.33 s | convert now passes; 105 MB / 249 MB |
| Cura 5.13.0 | Qt 6 | converts now; does not start | | PyInstaller bundle: `GLIBC_2.38 not found` from the `libc.so.6` of the farm (defect 26 below) |
| FreeCAD 1.1.4 | Qt 6 | converts and installs (round 2); does not start | | `libQt63DAnimation.so.6` and other Qt 6 libraries missing on the host, not in the image;  `abi.needs` holds a name the install validation rejects (fixed in round 2: a `DT_NEEDED` with a path, `/home/runner/work/FreeCAD/.../libsqlite3.so`, in the plugin `libqsqlite.so`) |
| GIMP 3.2.6 | GTK 3 | works (with `--entry usr/bin/gimp-3.2`) | 4.26 s / 0.64 s | convert now passes (`libLLVM`); 39 `allow_missing`; 278 MB / 824 MB |
| balenaEtcher 2.1.3 (prerelease) | Electron | opens (2026-12-24; aborted before) | | keeps its own sandbox now, without which it aborts (`The SUID sandbox helper binary was found, but is not configured correctly`): on Ubuntu 24.04 it needs the sandbox helper; writing a disk not tried |
| VSCodium 1.143 | Electron | opens (2026-12-25; stopped by its start script before) | | in use on 2026-12-26, see "VSCodium in use" below; the "anylinux" AppImage is DwarFS; the tree that `convert` reads is the one of `dwarfsextract`, file by file |
| LMMS 1.2.2 | Qt 5 | fails | | image does not carry Qt 5 or `libFLAC.so.8`; host has none |
| OpenShot 4.0.1 | Qt/PyQt | fails | | image expects host libs not present (Qt5Designer, ImageMagick 6, OpenEXR 2.3) |
| Shotcut 26.9.27 | Qt 6 | fails | | many Qt 6 libs and `libCuteLogger.so` reported missing (libraries in `AppRun` paths) |
| OrcaSlicer 2.4.2 | GTK 3, GL | fails | | needs `libGLU.so.1`, not installed on the host |
| Audacity 4.0.1 | Qt 6 | works (with `--entry bin/audacity4portable`) | 1.52 s / 0.70 s | 29 `allow_missing`; 87 MB / 210 MB |
| Kdenlive 24.12.3 | Qt 6 (KDE) | works | 3.78 s / 1.34 s | 39 `allow_missing`; 224 MB / 630 MB |
| QOwnNotes 26.10.9 | Qt 6 | works | 1.42 s / 0.39 s | 34 `allow_missing`; 68 MB / 171 MB (failed in round 1 with the cap of 8 libraries) |
| Simplenote 2.27.1 | Electron | works (with `--entry simplenote`) | 2.25 s / 1.47 s | default entry `AppRun` fails (`AppRun` loses `APPDIR`); 156 MB / 473 MB |
| Joplin 3.7.21 | Electron | starts, no window in Xvfb | | process and a window class `Joplin` appear but no viewable window within 90 s; same in round 1 |
| Bitwarden 2026.10.2 | Electron | works (with `--entry bitwarden`) | 2.12 s / 0.76 s | default entry `AppRun` fails (`AppRun` loses `APPDIR`); `allow_missing` for 6 libraries incl. `libc.musl-x86_64.so.1`; a second copy given a `bitwarden:` address exited 0, first copy stayed; no login tried |

Not done: usage tests beyond start (no GUI input), AppImage updater notes (only MuseScore bundles
`appimageupdatetool`), no Wayland compositor. Electron apps print `Failed to connect to the bus` when
the session bus is not allowed and run anyway; only Etcher stopped, on the Chromium sandbox (it opens since 2026-12-24, see its row).
Start cost of the new view, 30 alternating runs of `nvim --version` through the launcher: 33 ms median
with the new view and 36 ms with the old one (both with `ldconfig` in `PATH`), so the narrower root costs
nothing measurable. With `/sbin` missing from `PATH` the old build took 135 ms (inventory scan on every
start, the loader-symbol problem) against 35 ms now.

## 19 AppImages on Fedora Atomic (2026-12-18 and 2026-12-19, PR #231)

Each AppImage converted with `--id` only (no `--version`, `--entry` or `--permissions`), installed, started from its launcher and looked at
after 30 s: "window" means alive with a Wayland toplevel acknowledged or a new X11 window. "Native" is the AppImage started as downloaded,
alive after 30 s (its window was not checked). Machines: Fedora Silverblue 45 (kernel 7.3.4, glibc 2.44, no FUSE 2) and Bluefin 44
(kernel 7.2.7, glibc 2.43, FUSE 2), test VMs. Builds: Silverblue 20fe2f2 (Xournal++ again with cf94079), Bluefin cf94079 (KeePassXC again
with the commit of the `systemd-run` rule below). The measure files are kept by the maintainer; not in the repository.

| App | Silverblue native | Silverblue Panpak | Bluefin native | Bluefin Panpak |
|---|---|---|---|---|
| Audacity 4.0.2 | yes | window | yes | window |
| Bitwarden 2026.11.2 | no | window | yes | window |
| UltiMaker Cura 5.14.1 | yes | window | yes | window |
| FreeCAD 26.3 | yes | window | yes | window |
| GIMP 3.2.8 | yes | window | yes | window |
| Heroic 2.22.4 | no | window | yes | window |
| Inkscape 1.4.4 | yes | window | yes | window |
| Joplin 3.7.24 | yes | window | yes | window |
| Kdenlive 26.12.0 | yes | window | yes | window |
| KeePassXC 2.8.0 | no | not installed (`libcrypto.so.3` missing) | yes | window |
| Krita 6.0.5 | yes | window | yes | window |
| LibreOffice (latest standard) | no | window | yes | window |
| Logseq 2.0.4 | yes | window | yes | window |
| MuseScore Studio 4.7.8 | yes | window | yes | window |
| Nextcloud 34.0.8 | yes | window | yes | window |
| Obsidian 1.15.1 | no | window | yes | window |
| Shotcut 26.11.15 | no | window | yes | window |
| Xournal++ 1.3.8 | yes | alive, no window | no | no (the same `uim` error as native) |
| Zettlr 4.11.1 | yes | window | yes | window |

Totals: Silverblue, Panpak 17 of 19 with a window (18 alive), native 13 alive; Bluefin, Panpak 18 of 19 with a window, native 18 alive.
On Silverblue five of the six native AppImages that do not start need FUSE 2 ("error loading libfuse.so.2"), which the system does not
have; KeePassXC needs `libcrypto.so.3`, also missing for its conversion. A vault of Obsidian outside the personal
folders, opened with the file dialog, was opened and opened again after a restart (by hand, Silverblue). The older rows of the table above
(Cura, FreeCAD and others marked "does not start") are of earlier versions and builds.

## AppImages whose start script uses `systemd-run` (2026-12-18, changed 2026-12-19)

KeePassXC 2.8.0's `AppRun` starts the app with `systemd-run --user --scope` when `systemd-run` exists. In the sandbox there is no user
manager to reach, so it exits with "Failed to connect to user scope bus via local transport" (Bluefin 44, the build of PR #231 before its
rule; the native AppImage starts). Since the parity model (PANPAK-FORMAT.md §7.9) the `AppRun` is still the start, and in the view of a
conversion `systemd-run` is a small script of the runtime that runs the command in place, so the modes `cli` and `proxy` that the
`AppRun` chooses from its arguments are kept. What is lost: the limits and the name of the scope that the `AppRun` asks for (Panpak
already puts every app in a scope of its own), and the copy of its icon and `.desktop` into the home, which in the sandbox lands in the
private home of the app, where nothing reads it.

## The parity model: 39 AppImages (2026-12-19, final build)

The build of the parity model (commit 74b45dc, the head of its pull request) on Fedora Silverblue 45 and Bluefin 44, test VMs, with no
other load: the 39 AppImages (the 19 popular ones of #231 and 20 harder ones), each started native as downloaded and as a conversion
(converted with `--id` only, installed, started from its launcher), looked at after 30 s, with the same script and the same session
environment (`WAYLAND_DISPLAY=wayland-0`, `DISPLAY=:0`, `XDG_SESSION_TYPE=wayland`); and four packages built from source with `x11 = true`.
"Window" means a Wayland toplevel acknowledged or a new X11 window. Data, method and the script of this table:
`docs/bench-data/final-parity-2026-12-19/`.

| App | Group | Silverblue native | Silverblue Panpak | Bluefin native | Bluefin Panpak |
|---|---|---|---|---|---|
| audacity | popular | window (X11) | window (X11) | window (X11) | window (X11) |
| bitwarden | popular | no | window (Wayland) | window (Wayland) | window (Wayland) |
| cura | popular | window (X11) | window (X11) | window (X11) | window (X11) |
| freecad | popular | window (X11) | window (X11) | window (X11) | window (X11) |
| gimp | popular | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| heroic | popular | no | window (Wayland) | window (Wayland) | window (Wayland) |
| inkscape | popular | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| joplin | popular | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| kdenlive | popular | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| keepassxc | popular | no | not installed | window (Wayland) | window (Wayland) |
| krita | popular | window (X11) | window (Wayland) | window (X11) | window (Wayland) |
| libreoffice | popular | no | no | no | no |
| logseq | popular | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| musescore | popular | window (X11) | window (X11) | window (X11) | window (X11) |
| nextcloud | popular | window (X11) | window (X11) | window (X11) | window (X11) |
| obsidian | popular | no | window (Wayland) | window (Wayland) | window (Wayland) |
| shotcut | popular | no | window (Wayland) | window (Wayland) | window (Wayland) |
| xournalpp | popular | window (X11) | window (X11) | no | no |
| zettlr | popular | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| appimagetool | hard | no | no | no | no |
| appimageupdate | hard | window (X11) | window (X11) | window (X11) | window (X11) |
| azahar | hard | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| bauh | hard | no | window (Wayland) | window (Wayland) | window (Wayland) |
| cryptomator | hard | window (X11) | window (X11) | window (X11) | window (X11) |
| flameshot | hard | alive, no window | alive, no window | alive, no window | alive, no window |
| hotspot | hard | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| hydrogen | hard | window (X11) | window (X11) | window (X11) | window (X11) |
| opal | hard | window (X11) | window (X11) | window (X11) | window (X11) |
| prismlauncher | hard | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| rawtherapee | hard | no | window (X11) | window (X11) | window (X11) |
| rpcs3 | hard | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| screencloud | hard | no | window (X11) | window (X11) | window (X11) |
| superproductivity | hard | no | window (Wayland) | window (Wayland) | window (Wayland) |
| thorium | hard | alive, no window | window (X11) | window (X11) | window (X11) |
| tldraw | hard | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| vision | hard | window (X11) | window (X11) | window (X11) | window (X11) |
| vscodium | hard | no | an error, not the app (corrected 2026-12-24) | no | an error, not the app (corrected 2026-12-24) |
| whatsie | hard | window (X11) | window (X11) | window (X11) | window (X11) |
| zen | hard | window (Wayland) | window (Wayland) | window (Wayland) | window (Wayland) |
| qbittorrent-x11 | built | - | no | - | no |
| rofi-net-x11 | built | - | window (X11) | - | window (X11) |
| rofi-x11 | built | - | window (X11) | - | window (X11) |
| text-editor-x11 | built | - | window (X11) | - | window (X11) |

Totals:
- Silverblue: popular, native 13 alive, Panpak 17 (17 with a window); hard, native 14, Panpak 18 (17 with a window).
- Bluefin: popular, native 17, Panpak 17 (17 with a window); hard, native 18, Panpak 18 (17 with a window).
- No app is alive native and not in Panpak, on either system. Alive in Panpak and not native: on Silverblue bauh, Bitwarden, Heroic,
  Obsidian, RawTherapee, ScreenCloud, Shotcut and Super Productivity (all eight native ones stop on the missing FUSE 2, which Silverblue
  does not have); on Bluefin none.
- **Corrected on 2026-12-24.** VSCodium was counted as alive with a window on both systems (19 and 18 of the hard apps). The script counted
  windows and nobody had looked at them: that window was a message of its start script ("unprivileged user-namespaces are disabled!"), in a
  terminal on Silverblue and in a dialog of zenity on Bluefin. Seen in a picture on Silverblue, with the build of this table and with main
  of 2026-12-24 (9162605d); on Bluefin read from the log of 2026-12-20. It had never worked, so this was not a regression. It opens since
  2026-12-25, and so does LibreOffice at its first start (below): the rows of this table are of the build of 2026-12-19.
- The native columns of the 19 popular apps were measured again with this script. They differ from the table of #231 above in one cell:
  LibreOffice native on Bluefin is "no" here (see below), "yes" there, measured another way. With these numbers the measure of #231
  still has no app below the native one.

**Looked at, one by one (2026-12-24, main 9162605d, Silverblue 45).** The 39 conversions were started again with the same script, the same files
(LibreOffice is a newer build of the same address) and a picture of the screen for each. No app does worse than on 2026-12-19.
- 34 show their own window, first-run pages included. Krita and bauh were still loading after 30 s and were there after 90 s.
- Flameshot runs without a window: it lives in the tray, which GNOME does not have. appimagetool is a command of the terminal.
- LibreOffice ends with status 81 at its first start, which asks to be started again; the second start opens its Start Center.
- KeePassXC is refused at the install (`libcrypto.so.3` is missing there). VSCodium showed the error above.
- LibreOffice and VSCodium both open since the change of 2026-12-25 (next table).

The pictures say that an app opens, not that every function of it works; they are kept by the maintainer.

**The same after the change of the starts (2026-12-25, Silverblue 45 with b33d0712, Ubuntu 24.04 with fda7bc28 and the
sandbox helper).** Two of the 39 have no window
by design and are counted apart: Flameshot (an icon in the notification area) and appimagetool (a command). So the count is over 37 apps. Every
picture was looked at. Data: `docs/bench-data/converted-starts-2026-12-25/`.

**Icons** (2026-12-27, the 39 AppImages): 27 use a PNG of the author of at least 256 pixels, 8 have their SVG drawn when they are converted, 4 use a smaller PNG, none needs the initial. A drawn icon needs Python's `gi` and
GdkPixbuf with its reader of SVG, which Ubuntu 24.04 and 26.04, Fedora KDE and Silverblue have from the start (tried); a KDE system of Debian or Ubuntu installed without the recommended packages may lack them, and `convert` then names
the package. Its bytes can differ between systems, so the same AppImage can give different packages there.

| | Silverblue 45 | Ubuntu 24.04 |
|---|---|---|
| Open their own window | 36 of 37 (34 with main 9162605d) | 30 of 37 |
| Do not, and the AppImage does not either | KeePassXC (`libcrypto.so.3` is missing there) | Azahar, Hydrogen, Xournal++ (`libjack.so.0` is missing there); Logseq, Super Productivity, and Zettlr at its first start (see below) |
| Do not, and the AppImage does | none | KeePassXC (see Known limits) |

- New on Silverblue: VSCodium opens, and LibreOffice opens at its first start, three starts of three each; the same on Ubuntu.
  LibreOffice was tried again on Silverblue with fda7bc28, which no longer starts an app a second time: three first starts of three.
- Logseq, Super Productivity and the first start of Zettlr show no window on that Ubuntu VM, original and conversion alike: on Wayland they never ask the
  desktop for one. The VM has no accelerated graphics. On Silverblue the originals of the first two do the same with `--disable-gpu` (no window in 4
  starts of 4); with X11 they open on Ubuntu too.
- Krita takes about two minutes to open its main window at its first start, original or converted, while it fills its database (Silverblue,
  medians of three series: 102 to 109 s the original, 114 to 126 s in Panpak); from the second start 3 to 4 seconds.
- appimagetool made an AppImage from a folder in Documents, and it runs. Flameshot takes no picture in Panpak: the `Screenshot` portal is closed for
  every app (PANPAK-FORMAT.md §9); its icon did not show on Ubuntu, where the original shows it. The original does both.

**VSCodium in use (2026-12-26, f5d0c391, Silverblue 45, one session, every step looked at).** Works: opening a folder of Documents and one outside the shared folders (through the file window of the desktop), editing and saving, an extension
of the marketplace (YAML), the terminal inside it with the programs of the system (Python, git, the network), the normal close. Does not: starting directly a file that the app or its terminal has written (`Permission denied`): a program just built, a script with `./`,
the `pip` of a virtual environment; an extension that carries a program of its own (Ruff) installs and then does nothing, without a word. Converted with `exec_written = true` in `--permissions`, the program and Ruff work. `panpak allow-own-programs <id>` gives the same right to the app that is installed: tried with VSCodium on 2026-12-27 (Silverblue 45, one round), a program made in its terminal and Ruff work from the next start and after an update, not in protected mode, and not after `--undo`. That program was written by a script, not compiled: Silverblue has no compiler. `podman` and `sudo` do not work in the sandbox. After
a new start, the terminal that was open in a folder outside the shared ones is not restored; a new one opens. Not tried: a debugger, a git server, SSH, accounts.

**Web pages with the sandbox of the app (2026-12-24, f2ed4383, Silverblue 45 and Ubuntu 24.04 with the sandbox helper, three starts each).** `convert` now leaves their own sandbox to the apps that use it
(PANPAK-FORMAT.md §7.9). Data: `docs/bench-data/web-engines-2026-12-24/`.

| App | Page processes with the sandbox of the app | Before |
|---|---|---|
| Thorium 138, ungoogled-chromium 159 | all | Thorium all; ungoogled-chromium did not start |
| Bitwarden, Super Productivity, tldraw, Whatsie | all | none |
| Zettlr | its main window; not its welcome window | none |
| Joplin | 1 of 4 | none |
| Heroic, Obsidian | not their window, but a page of the internet opened in it | none |
| balenaEtcher | none, but it opens | did not start |
| Logseq, ONLYOFFICE | none: they get no `inner_sandbox` | none; ONLYOFFICE was closed by Panpak after 20 seconds |

In all of these but the browsers and ONLYOFFICE the windows without it are so by the choice of the app, which `inspect` says. On Ubuntu without the sandbox helper every app starts as before, and
the browsers ask for the permission. No app of the table opens less than before.

Known limits:

- **15 apps open their window on X11** in Panpak on Silverblue, and the same apps less Xournal++ (which does not start there) on Bluefin;
  where the native AppImage opens a window, it is on X11 too. Causes found for 12, from the logs (Audacity, MuseScore, FreeCAD and the four
  Qt apps) and from reading the start scripts and toolkits in earlier work (the others): Qt without a Wayland plugin in the AppImage (AppImageUpdate, Hydrogen,
  Nextcloud, Whatsie); a program that forces xcb ("Gui platform: xcb": Audacity, MuseScore); a start script that forces X11 (FreeCAD reads
  `FREECAD_QT_QPA_PLATFORM`, not `QT_QPA_PLATFORM`; RawTherapee, the GTK hook of linuxdeploy); a toolkit that has only X11 (Cryptomator and
  Opal, JavaFX; Vision, Avalonia); Xournal++ (its start script sets `GDK_BACKEND=x11`). Cura, ScreenCloud and Thorium: cause not
  studied. Krita opens on Wayland in Panpak and on X11 native. Each app on X11 can see and control the other X11 apps and read what is copied (THREAT-MODEL.md KL-1).
- **3 apps carry a libxcb without the sign** (`doctor`: "the app ships its own libxcb"): Cura 5.14, Inkscape 1.4 and Prism
  Launcher. For them the isolation of abstract sockets is off (PANPAK-FORMAT.md §9). Cura loads its own copy through its `AppRun`
  (appimage-builder puts the folders of the app first in `LD_LIBRARY_PATH`) and reaches the X server by its abstract socket, as native;
  with the rule it starts on both systems.
- **LibreOffice 26.8**, native, ends with status 81 at the first start with a new profile. In its source 81 means "start me again", and the program that
  does it (`oosplash`, run by its script `soffice`) is passed over by the AppImage: the link of its command leads straight to `soffice.bin`. A conversion
  made since 2026-12-25 leads that link to the script (PANPAK-FORMAT.md §7.9) and opens at the first start.
- **Xournal++ 1.3** dies on Bluefin with an error of uim, the input method library it carries, native and in Panpak. On Silverblue it
  opened its X11 window in both here, but of the four runs there in Panpak (#231, two prototypes, this one) two died and two opened a
  window: not stable, one try each. Cause not found.
- **KeePassXC** on Silverblue: the native AppImage does not start and the conversion is refused, for the same cause: the AppImage does not carry
  `libcrypto.so.3` (OpenSSL 3) and the system has OpenSSL 4. On Ubuntu 24.04 the native one opens and the conversion does not: its `AppRun` runs
  `systemd-run`, which in the view is a script that bubblewrap mounts from a file without a name, and the AppArmor profile of Ubuntu for bubblewrap
  refuses to run such a file. It holds for every AppImage started through `systemd-run`; not corrected yet.
- **Built packages**: rofi (with and without the network) and GNOME Text Editor with `GDK_BACKEND=x11` open their X11 window with the
  system's libxcb and the isolation of abstract sockets on; rofi with the network reaches `/tmp/.X11-unix/X0`, the path socket. qBittorrent
  with `QT_QPA_PLATFORM=xcb` did not start in that measure: the build from source did not collect the Qt xcb plugin. Since 2026-12-20 a
  recipe with `x11 = true` carries `libqxcb.so`, and qBittorrent with forced xcb opens an X11 window (Silverblue 45, 2026-12-20).

## Sizes (package / installed tree)

MuseScore 219 MB / 942 MB; PCSX2 70 MB / 186 MB; qBittorrent 127 MB / 305 MB; Krita 435 MB / 1100 MB;
Jitsi 140 MB / 336 MB; Obsidian 149 MB / 360 MB; Zulip 135 MB / 308 MB; Neovim 16 MB / 36 MB; PrusaSlicer 105 MB / 249 MB;
GIMP 278 MB / 824 MB; Audacity 87 MB / 210 MB; Kdenlive 224 MB / 630 MB; QOwnNotes 68 MB / 171 MB;
Simplenote 156 MB / 473 MB; Joplin 224 MB / 641 MB; Cura 356 MB / 943 MB; Etcher 165 MB / 407 MB.

## Socket probe (view)

Round 1: sockets of Docker, containerd, podman, snapd and libvirt below `/run` and `/var/run` were not
visible, and a listening socket made in `/var/tmp` was reachable from the view (Landlock ABI 8 does not
restrict path sockets). Round 2: the root of the view is a new tmpfs with only `/usr`, `/etc`,
`/sys`, `/dev`, `/proc` and the top-level links, so that socket is no longer reachable
(`tests/view.py`), and a scan of the whole visible tree finds no socket in a fake host with sockets in `/var`,
`/opt`, `/srv`, `/mnt`, `/media`, `/root`, `/boot`, `/snap` and the Nix daemon folder
(`panpak-stub/src/view.rs`, test `no_socket_of_the_host_is_reachable_in_the_view`).

## Signatures

- Nextcloud: valid, key 2880 6A87 8AE4 23A2 8372 792E D758 99B9 A724 937A (nextcloud.com).
- qBittorrent: valid, key D8F3 DA77 AAC6 7410 5359 9C13 6E4A 2D02 5B7C C9A2 (project README).
- Krita: valid, key E9FB 29E7 4ADE ACC5 E303 5B8A B69E B4CF 7468 332F (file linked from the release announcement).
- Cura: signed by C1A1B91069C4AF59; no official page with the key was found, not verified.
- MuseScore, Shotcut, OpenShot, FreeCAD, Etcher: sha256 from the author's file matched. Others: only a hash computed here.

## Defects (priority, state, plan task)

Fixed, one commit each:

- High, convert: `.dynstr` over 1 MiB refused. The limit now follows the file and the section (cap 1 GiB).
- High, symbol check: loader symbols reported undefined. Cause: no `ldconfig` in `PATH` (`/sbin` is often missing) and the fallback scan did not list the loader.
- Critical, view: sockets outside `/run`, `/tmp` and home reachable. The root of the view is a new tmpfs with the system folders only.
- Critical, view/PID namespace: process ids repeat in every view (the app is always process 2, or 3 under the process that a converted app has above it), so lock files with a pid (`QLockFile`, Chromium `SingletonLock`, qBittorrent `lockfile`) never expired. The stub removes the recognised ones when no copy is alive; `panpak data unlock <id>` by hand. Limit: a lock with a pid in a format that is not recognised stays; use `data unlock` after extending it, or remove the file.
- High, Landlock V9: the rules for the sockets every app may reach (journal, Wayland, resolver, audio) and for `sockets_allow` were dropped without a message, so the journal socket was refused. Cause: `landlock::PathFd` opens files with the standard library, which drops `O_PATH` on musl (musl's `O_ACCMODE` contains `O_PATH`), so the file is opened for reading: ENXIO on a socket, a block on a fifo, EACCES on an unreadable file. All rules of the stub now use `open(O_PATH)`; a rule left out for any reason other than a missing path prints a warning, and `doctor` lists rule paths that cannot be opened. Found on Fedora 44 (Landlock V9), not visible on V8 hosts.
- High, convert: `panpak convert` now validates the manifest it writes with the rules of `install`, before it signs it, and fails with a clear error; before, a name that `install` refused was signed (this is how the FreeCAD name got through).
- High, convert: FreeCAD gave `abi.needs` a name with a path (`DT_NEEDED` of the plugin `libqsqlite.so` is `/home/runner/work/FreeCAD/.../libsqlite3.so`). Names with a slash are not needs.

- Medium, runtime: a converted AppImage whose entry is its program (the `Exec=` of its `.desktop`, not its `AppRun`) did not find the data that its `AppRun`
  points at with `XDG_DATA_DIRS`. Kdenlive (24.12.3 and 26.08.3) was in English with the system in Italian: KI18n looks for its catalogs only through
  `XDG_DATA_HOME` and `XDG_DATA_DIRS`. The runtime now puts the tree's `usr/share` first in `XDG_DATA_DIRS` (PANPAK-FORMAT.md §9.1); converted packages need no
  new conversion. Measures below ("The translations of an AppImage whose entry is its program").

Open, in the converter unless noted:

- Medium, source builds (not the converter, issue #235): a Qt Quick app cannot be built yet. `panpak build` does not collect the QML modules
  of the image (`qt6/qml`), so the QML engine of the app finds no `import QtQuick` and the app does not start. Widget apps are not affected.

- Fixed (defect 57): a symbolic link that points outside the AppImage (absolute, or climbing above the root) is left out by `convert` and listed in a note; `convert` stops with a clear error when it is the entry or a library that a program of the tree asks for. `pack` and `build` refuse such a link and say which one and how to correct it.
- Medium: libraries in directories that only `AppRun` adds to `LD_LIBRARY_PATH`, or `$ORIGIN` neighbours (`libffmpeg.so`), reported missing.
- Medium: DwarFS AppImages compressed with another algorithm than zstd, and images other than squashfs 4 and DwarFS, are refused (since
  2026-12-19 `convert` reads DwarFS with zstd; before, no DwarFS at all).
- Medium: `AppRun` as entry loses `APPDIR` (Bitwarden, Simplenote).
- Medium: AppImages that rely on system libraries that are absent (LMMS, OpenShot, Shotcut, OrcaSlicer, Nextcloud with KF6) must be told clearly at convert and at install, not crash at start.
- Low: default name (the id; until 2026-12-14 also the version `1.0`, which `convert` no longer gives: it takes the version that the AppImage says, in a fixed order, or one made from the date of the conversion, PANPAK-FORMAT.md §7.9); `doctor` reports only the first unresolved library, which makes the loop that allows missing libraries one by one take 29 to 39 rounds for Audacity, Kdenlive, QOwnNotes, GIMP, Nextcloud and Cura.
- Medium, resolution (defect 26, not the converter): Cura (PyInstaller) gets `libc.so.6` from the farm and fails with `GLIBC_2.38 not found`: a libc of the bundle is chosen next to libraries that need a newer one.
- Medium, launch (defect 27): Etcher aborts on the Chromium SUID sandbox (`chrome-sandbox` found, not setuid; user namespaces cannot be nested in the view). Other Electron apps ran without `--no-sandbox`. Corrected on 2026-12-24: it gets `inner_sandbox` (below).

## Graphics libraries of a default install (measured 2026-12-01)

`ldconfig -p` on a default install, with the session of the desktop (the raw files in `docs/bench-data/glvnd/`, test 6). It is the check of the
list of the libraries that come only from the system (PANPAK-FORMAT.md §7, addition 1a) and of the libglvnd family (addition 1b).

| Library | Fedora 45 Silverblue (45.20261119.1) | Ubuntu 26.04.1 LTS |
|---|---|---|
| `libvulkan.so.1`, `libgbm.so.1`, `libdrm.so.2`, `libxcb-dri3.so.0` | present | present |
| `libwayland-client.so.0`, `libwayland-egl.so.1`, `libwayland-cursor.so.0` | present | present |
| `libdrm_*` | `amdgpu`, `intel`, `nouveau`, `radeon` | `amdgpu`, `intel` |
| `libGLdispatch.so.0`, `libGL.so.1`, `libGLX.so.0`, `libEGL.so.1`, `libGLESv2.so.2` | present | present |
| `libOpenGL.so.0`, `libGLESv1_CM.so.1` | present (`libglvnd-opengl`, `libglvnd-gles`) | **absent** (`libopengl0` and `libgles1` not installed) |
| `libglapi.so.0` | absent | absent |
| `libxcb-dri2.so.0` | present | absent |

So on Ubuntu 26.04 an app that asks for `libOpenGL.so.0` starts only with the libglvnd family in its package; on Fedora 45 the family comes from
the system.

`panpak convert` keeps the tree of the AppImage as it is: it has no build image, so it neither adds a missing member of the family nor leaves out
the libraries of the AppImage excludelist. The same rule holds at the start (PANPAK-FORMAT.md §7, addition 1b): the family's members are the ones
the package carries or asks for. FreeCAD (its AppImage carries `libGLdispatch`, `libGL`, `libGLX`, `libOpenGL` and `libEGL` of libglvnd 1.7.0, and
no piece of Mesa) starts on a system that has those five, with all five from the system, also without `libGLESv1_CM` (checked 2026-12-01 on an
Ubuntu host with `libopengl0`, through the app harness); on a system that misses one of them it uses the five of its AppImage. Mesa 26.0.8 (Ubuntu) and 26.2.7 (Fedora), libglvnd 1.7.0 on both.

## GIO modules of the system and the GLib of the package (measured 2026-12-07)

Why the GLib family of PANPAK-FORMAT.md §7.7 exists. GIO opens the modules of its folder lazily (GLib 2.84.0, `gio/giomodule.c:352`:
`G_MODULE_BIND_LAZY | G_MODULE_BIND_LOCAL`), and the runtime does not set `LD_BIND_NOW`: a module that asks a function that the GLib of the
process lacks is loaded, and the app stops when it reaches that function. GStreamer opens its plugins without `G_MODULE_BIND_LAZY` (1.24.2,
`gst/gstplugin.c:865-875`, except `libgstpython`), so a newer plugin with a missing symbol is refused when it is opened, without a stop.

A probe package built on `debian-13` (GLib 2.84.4) with `permissions.gvfs`, run in the view with the binaries of main 307994c. It lists
`trash:///` through the GVfs of the session, and can add, through `GIO_EXTRA_MODULES`, a module whose `g_io_module_load` calls
`g_get_monotonic_time_ns` (GLib 2.88, absent in 2.84), or one that has that call only in a function that nothing calls. A second package, the
same with `prefer_host` on the five members, has the system's GLib: the side that the family chooses on these two systems.

| Case | Ubuntu 26.04 (GLib 2.88.0), package's GLib | Ubuntu 26.04, system's GLib | Fedora 45 (GLib 2.90.1), package's GLib | Fedora 45, system's GLib |
|---|---|---|---|---|
| no module added | trash listed, the system's `libgvfsdbus.so` mapped | trash listed | `GLocalVfs`: trash "Operation not supported", no module of the system mapped | trash listed, `libgvfsdbus.so` mapped |
| module that calls the newer function | `symbol lookup error`, exit 127 | runs, exit 0 | `symbol lookup error`, exit 127 | runs, exit 0 |
| module with the call never made | loaded, exit 0 | exit 0 | loaded, exit 0 | exit 0 |

- On Fedora a GLib built for Debian looks for its modules in `/usr/lib/x86_64-linux-gnu/gio/modules`, which Fedora does not have
  (`/usr/lib64/gio/modules`): without the family, no GVfs, dconf or TLS module of the system. The same holds on AlmaLinux 10, where the package's
  GLib wins.
- The six modules of Ubuntu 26.04 ask no function of GLib that the GLib of Text Editor 48 (2.84) or 51 (2.90.1) lacks.
- The family's side, by the rules of §7.7 on the exported symbols of the members (Text Editor 51: GLib 2.90.1; qBittorrent 5.3.0: 2.84.4):
  Ubuntu 24.04 (2.80.0) the package's for both; Ubuntu 26.04 (2.88.0) the package's for Text Editor, the system's for qBittorrent; Fedora 45 the
  system's for both. In all six cases the files of the tree, GTK among them, find in the chosen side every symbol they ask of GLib. Computed on 2026-12-07
  from the exported symbols of the libraries of each system (Ubuntu 24.04 packages, this Ubuntu 26.04, a Fedora 45 Silverblue machine), with the
  rules of the commit that added the family; the raw data are not in the repository. On Ubuntu 26.04 and Fedora 45 the start confirmed it.

## Enchant of the system and of the package (measured 2026-12-07 and 2026-12-08)

Why the Enchant family of PANPAK-FORMAT.md §7.7 exists. `libenchant-2.so.2` loads its providers from a folder compiled into it, and their
interface changed between versions. Text Editor 51 built on `debian-14` carries Enchant 2.8.16; on Ubuntu 24.04 (Enchant 2.3.3) its copy loaded
the system's providers from `/usr/lib/x86_64-linux-gnu/enchant-2`. Text Editor 51 on Ubuntu 24.04.5 (a VM, GNOME 46, the profile of bubblewrap of
`apparmor-profiles` active), 5 starts with each runtime, alternated:

| | main dbcf5ba | with the family (enchant-family 4d88a7e) |
|---|---|---|
| starts with a window | 0 of 5: each stops, exit 139, `general protection fault` in `enchant_hspell.so` | 5 of 5 |
| warnings of libenchant at start | "undefined symbol: enchant_relocate", "identify method cannot be NULL" (5 per start) | none |
| Enchant in the process | (the process stops first) | the system's `libenchant-2.so.2.3.3`, `enchant_aspell.so`, `enchant_hspell.so`, `enchant_hunspell.so`, `libhunspell-1.7`, `libaspell` |
| `inspect --json`, `enchant` | (no field) | `{"side":"system","rule":"system_defines_asked"}` |

- With the family the spell check works: words typed in the window and misspelled in the language of the session are underlined (seen by
  hand on the last start).
- The GLib of the process is the package's (2.90.1) and its Enchant the system's (2.3.3); the five starts ran with both.
- The files of Text Editor 51 ask 10 symbols of `libenchant-2.so.2`. The copies of Ubuntu 24.04 (2.3.3) and Ubuntu 26.04 (2.8.2) define them
  all, so the system's copy wins on both. Computed on 2026-12-07 from the exported symbols of the libraries of each system.
- On Fedora the providers of the system are in `/usr/lib64/enchant-2`. A copy built on Debian looks in `/usr/lib/x86_64-linux-gnu/enchant-2`
  and finds none there. With the system's copy, the system's providers are found. Not measured on Fedora.
- The raw data are not in the repository.

## The Qt of a converted app on a system with a complete Qt (measured 2026-12-14)

QOwnNotes 26.10.9 converted from its AppImage aborted on Fedora 45 KDE ("Could not find the Qt platform plugin wayland/xcb"), and the AppImage
started. Cause: 26 of the 45 Qt names of its `[abi].needs` are asked only by modules that the AppImage does not carry; the package did not cover
its Qt, KDE's Qt 6.11.2 did, and the whole family came from the system while the platform plug-ins of the tree, built for Qt 6.10.2, stayed.
Same start on Ubuntu 24.04 and Fedora (the program is run by its `PT_INTERP`; `/proc/self/exe` is the program, not the loader). It did not
happen on Fedora 45 Silverblue GNOME (its Qt lacks `libQt6WebSockets`) nor on Ubuntu 24.04 (no Qt): a system with a complete Qt 6 is the
condition, not Fedora. Files that ask the private API of Qt (`Qt_5_PRIVATE_API`, `Qt_6_PRIVATE_API`) were found in 16 of 16 trees with Qt
among 28 packages, 5 to 163 files each, and not only plug-ins: the programs of Shotcut, Audacity, PCSX2, Nextcloud and MuseScore ask it too.

`doctor --details` of 28 packages, all conversions, with the previous rule and with the rule of §7 (rule 3), Qt names from the system, before
and after. Measured before the code with a prototype that had only the rule of the coverage (not the kept Qt, the secondary programs or the
names asked by system libraries); the raw data are not in the repository:

| system | QOwnNotes | Shotcut | FreeCAD | other packages |
|---|---|---|---|---|
| Ubuntu 26.04.1, partial Qt 6 | 2 -> 0 | 1 -> 0 | 0 -> 0 | unchanged |
| Fedora 45 KDE, Qt 6.11.2 | 47 -> 0 | 66 -> 0 | 16 -> 0 | unchanged |

The names that are not available after the change are asked only by modules: QOwnNotes `libQt6EglFSDeviceIntegration` (eglfs) and
`libQt6WlShellIntegration` (the old wl-shell plug-in), Shotcut `libQt6WlShellIntegration`, FreeCAD on KDE 14 PySide6 modules (Qt3D, Charts,
DataVisualization, Graphs, Multimedia, Quick3D, SpatialAudio), whose KDE copies ask `Qt_6.11` of `libQt6Core` while FreeCAD carries Qt 6.8:
they load neither in the AppImage nor with the previous rule. Shotcut took 66 Qt names from KDE with the previous rule and started anyway (it
carries Qt 6.10); why its plug-ins accepted Qt 6.11 was not studied.

With the code of this change (commit 4a9457b, release build, each VM from its clean snapshot, the stub under test installed with
`install-runtime` and its sha256 checked): on Fedora 45 KDE Krita, Audacity, MuseScore, QOwnNotes, qBittorrent and Shotcut open their window
and run 20 s with no error, with no Qt name from the system in their farms; on Fedora 45 Silverblue GNOME and on Ubuntu 24.04 QOwnNotes and
qBittorrent run 20 s with no error with their own Qt. With the first commit of the change (acf5cc6) QOwnNotes printed on KDE through the
router to a test queue (IPP Everywhere) from Qt's print window. `doctor --details` with the final code gives the same choices as the
prototype on Ubuntu 26.04; on Fedora 45 KDE it also takes `libpcre2-8.so.0` from the system for Krita, Audacity and MuseScore: the system's
`libglib-2.0` asks the versions `PCRE2_10.47` of it, which the packages' copies do not define, and a name that a counted system library asks
now counts, so the symbol check sees it (before, a name only system libraries asked was checked as one only modules ask). The results are
kept outside the repository.

## The floor systems of the CI (2026-12-06)

The `floor` job (docs/CI.md, decision 0011 D3) checks a test package built on debian-13 against three systems with the libraries that Panpak takes
from the system, and the Mesa drivers. The packages installed are in `tools/floor/<system>.packages` (one line each); the glibc is the one that
`ldd --version` printed in the container, and the same that panpak reads from `libc.so.6`.

| System | Image | Packages from | Packages installed | glibc |
|---|---|---|---|---|
| Ubuntu 24.04 | `ubuntu:24.04`, fixed by digest | snapshot.ubuntu.com, 2026-12-01 | 141 (`tools/floor/ubuntu-24.04.packages`) | 2.39 |
| Debian 13 | `debian:13`, fixed by digest | snapshot.debian.org, 2026-12-01 | 128 (`tools/floor/debian-13.packages`) | 2.41 |
| AlmaLinux 10 | `almalinux:10` (10.3), fixed by digest | repo.almalinux.org, release 10.3 | 168 (`tools/floor/almalinux-10.packages`) | 2.39 |

The release 10.3 of AlmaLinux is not in vault.almalinux.org yet (it goes there when 10.4 comes out): until then its repository may drop a version
of the list, and the job then stops on the list. The check of the gconv modules uses the `libc.so.6` of the `libc6` 2.43-7 of debian-14. The job also
builds the same program on debian-14 with `panpak build` and checks it: it carries the glibc family.

**Conversion modules (gconv) on RHEL and its clones.** The glibc family of a package built on Debian looks for its conversion modules in the
folder of Debian, which AlmaLinux 10 and the other systems of the RHEL family do not have (`/usr/lib64/gconv`). `panpak build` points that path of
the family's `libc.so.6` at the farm entry `gconv`, which leads to the system's folder next to its `libc.so.6`. Measured on 2026-12-06 in toolboxes on
Fedora 45, with a probe built on debian-14: on AlmaLinux 10 (glibc 2.39) the family ran and converted ISO-8859-1, SHIFT_JIS and EUC-KR as the
system's `iconv` does; the same on Ubuntu 24.04. On Arch and openSUSE Tumbleweed (glibc 2.44) the system's glibc is used, so the entry is not; the
folder it would name exists on both (`/usr/lib/gconv`, `/usr/lib64/gconv`).

## Libraries of the host that sandbox their own helpers (read in their sources 2026-11-27, not run)

Bubblewrap cannot start inside the view: the filter of Panpak refuses the namespace flags that it needs, and a process that Landlock
has closed cannot `mount` or `pivot_root` either. A library of the host that wraps its helpers in bubblewrap therefore ends in one of
two ways there. The sources were read on their development branches (WebKit `main`, gnome-desktop `master`; glycin 3.0.1 and 4.0.5),
not on the versions of a distribution.

| Library | In the view | What it means for an app |
|---|---|---|
| gnome-desktop (thumbnails) | in builds with bubblewrap support the thumbnail command is wrapped in `bwrap`; `bwrap` fails; no fallback | **the thumbnail helpers do not start**: no thumbnail is made |
| WebKitGTK (web content) | WebKit tries `bwrap`, which fails ("Unable to spawn a new child process"); no fallback | **the web processes do not start**: an app with a web view of the host's WebKitGTK shows no pages. Not supported yet |
| glycin (image loading) | tries `bwrap`, sees that it does not work and goes on without its own sandbox, with a warning | expected: the app keeps working and the loader has every right of the app (KL-32 in the threat model); not tried in the view yet (test S6 of the plan) |

Nothing in Panpak sets `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS` or pretends to be a container, a Flatpak or `bwrap` to get around
this: an app whose library does not work in the view is "not yet supported". Known limit KL-9. The refusal of the clone of glycin's
bubblewrap was seen once, with a test build of the filter, not with `main` (see KL-32).

## The standard error of an installed app (measured 2026-11-26)

Since the notification "the app did not start" (PR 121), the stub of an installed app passes the standard error of the app through a pipe that it reads for the whole life of the app, copies at once to its own standard error, and of which it keeps the last 16 KiB for the log of a failed start. When the standard error of the start is a terminal nothing changes (the app keeps its terminal). What an app can see and a person can notice:

- The standard error of the app is a pipe, no longer the socket of the journal (or whatever the start gave). A program that asks `isatty` on it still gets "no" (as it did on the socket of the journal), and GLib, which is expected to use the journal only when its standard error is the socket of the journal (the one `JOURNAL_STREAM` names; the source of GLib was not read for this), does not find it. **So a GLib program that wrote structured entries to the journal is expected to write plain lines now, which the journal stores with the priority 6 (info)**: a `g_warning` or `g_critical` could no longer be filtered by priority, and the fields `GLIB_DOMAIN`, `CODE_FILE` and the like would be missing. The text stays. What was measured, on a Fedora 45 Silverblue machine (GNOME Shell 51.1), with a small probe program that prints the descriptor it sees, started by `systemd-run --user` with its standard error in the journal: a socket (the one of `JOURNAL_STREAM`) with the stub of before, a pipe with the stub of PR 121. The effect on the entries of a real GLib program is deduced from that, not seen.
- The pipe is read until the app ends: a probe program that wrote 10260 lines of about 980 bytes (10,054,815 bytes in all) in 60 s after a 3 s pause ended with the status 0, and the journal held all 10260 lines (each once) and its last line, and no other line from it. Killing the outer stub with SIGKILL in the middle ends the app within 3 s, as with the stub of before (the view dies with its parent). The journal held 4617 lines just before the kill and the same 4617 after it, with both stubs; what was still in the pipe at the moment of the kill, or read by the stub and not yet written, can be lost, and that was not measured.
- Not measured: a program that sets its standard error non-blocking, and a start whose standard error is a socket or a file that a person gave.

## The translations of an AppImage whose entry is its program (measured 2026-12-03)

The host (Ubuntu, kernel 7.0.0), with the isolated view. After: the commit that puts the tree's `usr/share` first, built by `scripts/repro-build.sh`.
Before: main 498fe65, built the same way, except for the first Kdenlive 26.08.3 run (main 6674bda, also before this change).
- **Kdenlive 26.08.3** (the AppImage of the authors, converted with the program as the entry), `LANG=it_IT.UTF-8`, under `strace`:
  - before: 6 lookups of `kdenlive.mo`, all in the private data folder, `/usr/local/share` and `/usr/share`, none in the tree;
  - after: `<tree>/usr/share/locale/it/LC_MESSAGES/kdenlive.mo` (708,902 bytes) is found and opened.
  Effects and filters do not depend on it: `melt -query filters` of the tree lists 746 filters, 118 of frei0r and 172 of LADSPA, with and without the
  variables of the `AppRun` (`MLT_REPOSITORY`, `FREI0R_PATH`, `LADSPA_PATH`, ...); MLT finds its modules from the place of the program.
- **The 25 AppImages of the app harness**, once each with `LANG=it_IT.UTF-8` under `strace`, before and after: Italian translation files opened from the
  tree. Kdenlive 24.12.3 goes from 3 to 23 (the 3 are Qt's own `usr/translations/*_it.qm`; the 20 new ones are in `usr/share/locale/it/LC_MESSAGES`, among them `kdenlive.mo`, `ki18n6.mo`, `kxmlgui6.mo` and the `*_qt.qm` of KDE Frameworks). For the other 24
  apps the count is the same before and after (no file lost). The same apps start before and after: in every run Nextcloud, Cura and Etcher showed no
  window, OrcaSlicer did not install and VSCodium did not convert (these are of that day: Etcher, Cura and VSCodium open now, see above); Joplin showed no window in the four timing runs below and a window in both language
  runs. None of these failures is new.
- **Starts** (the harness, `--full`, headless Sway, 19 apps that start): two rounds of the 25 apps, "before" first in each pair. Next starts, 10 per app
  and side: mean 0.5975 s before, 0.6059 s after (n = 190 per side); first starts, sum of the 19 apps: 15.09 and 15.88 s before, 13.79 and 14.44 s
  after (with "before" always first, the order may weigh on these). Then four more rounds of the seven apps whose next start had gone up by more than
  10 ms (Bitwarden, Jitsi, Obsidian, PrusaSlicer, PCSX2, qBittorrent, Simplenote), "after" first in each pair. Next starts, 20 per app and side: mean
  0.459 s before, 0.456 s after (from -12 to +7 ms per app): the rise of the first rounds did not come back.
- **Which apps it concerns**: AppImages whose `AppRun` puts its `usr/share` in `XDG_DATA_DIRS` and whose libraries look for data only there: the KDE apps
  made with Craft (KI18n catalogs, KDE Frameworks data, `kxmlgui` files) are the ones seen. Qt's own translations (`usr/translations/*.qm`) were already
  found next to the program.

## Writing through GVfs into the folder of the installer (2026-11-30)

VM A (Fedora Silverblue 45, GNOME), the same machine for both formats; THREAT-MODEL.md KL-33. GIMP 3.2.8 of the recipe (Panpak, `gvfs = true`) and GIMP
3.2.8 of Flathub (`org.gtk.vfs.*=talk`), from inside the sandbox (GIMP's Python through `python-fu-eval`), each toward a test folder inside the folder of its
installer (`~/.local/share/panpak/gvfs-probe-dir`, `~/.local/share/flatpak/gvfs-probe-dir`; never a tree in use). The share was a guest Samba server in a rootless
container inside the VM, on 127.0.0.1 only, that exported the test folder, mounted by the session with `gio mount -a`.

| route | Panpak | Flatpak |
|---|---|---|
| `smb://localhost:<port>/...` through `gvfsd` | wrote | wrote |
| the FUSE tree of GVfs (`$XDG_RUNTIME_DIR/gvfs/smb-share:...`) | wrote | wrote |
| `file://` and a plain `open()` of the path | refused (not in the view) | refused (not in the sandbox, also with `--filesystem=host`) |
| `admin://` | refused (not mounted) | refused (not mounted) |
| `trash://` | refused (not supported) | refused (not supported) |

The two files written were checked from outside in both test folders (1 trial per route and format). Not tried: `sftp://localhost` (it needs a key of the machine in
its own `authorized_keys`, a change of the machine that was not made). So the write needs a mount of a location that leads to the folder; without it nothing
reaches the folder this way, in either format.

## Network locations with the permission `gvfs` (2026-11-24)

With `gvfs = true` the FUSE tree of GVfs (`$XDG_RUNTIME_DIR/gvfs`) is in the view when `gvfsd-fuse` has mounted it before the app starts, so `sftp://` and `smb://` locations open as paths of files, as in Flatpak
(`--filesystem=xdg-run/gvfs`). Status: **`sftp://` works with the real `gvfsd-fuse`. `smb://` was tried on 2026-11-30: GIMP's Python (`python-fu-eval`) wrote a file through `smb://` and
through the FUSE tree of GVfs, in Panpak and in Flatpak (a Samba server in a rootless container, 1 trial per route; "Writing through GVfs into the folder of
the installer" above); Open Location, export and save of GIMP over `smb://` were not tried.** On the Silverblue test machine (Fedora 45, GNOME 51.1, 2026-11-24, GIMP 3.2.8 converted package, `sftp://localhost`, one trial of each step): Open Location, Overwrite, Export PNG and JPEG and Save XCF all worked (the use of the portal dialog was not noted; an export got a second extension, `.png.png`, because the GIMP dialog adds one; XCF needs Save As, not Export). What was tried before: a stand-in FUSE server in `tests/view.py` (the tree is in the view as a mount, listable, only with the permission),
and, before this change, GIMP 3.2.8 on the Silverblue test machine: with the permission `https://` worked and `sftp://` failed with "No such file" because the FUSE path was not in the view (1 trial each, 2026-11-23). The
mount of a share after the app had started was not tried either.

Limits, as in Flatpak: (1) the tree is opened only if it is mounted when the app starts; a mount made later is seen at the next start of the app. (2) A stuck `gvfsd-fuse` (a share that does not answer) can stop the
app that reads it. It could also delay the start of an app that has the permission, because bubblewrap makes a `stat` of the mount for the bind and that `stat` waits for the daemon and cannot be ended; so the stub tests the mount with a `stat` in a child process (half a second at most) and leaves the tree out when it does not answer, or when its daemon is dead and the mount was left behind (without that test bubblewrap refuses the bind: `Can't get type of source ... Transport endpoint is not connected`, and the app would not start; 1 trial). What the test saw on the host (measured with a
stand-in FUSE server that stops answering, 1 trial per case: with the attributes of the root not in the cache, `stat`, `realpath` and `bwrap --bind` wait; the open for the Landlock rule does not; with the attributes in the cache nothing waits;
this section). Flatpak's `xdg-run/gvfs` was not measured; the same bubblewrap `stat` is in its path. While the daemon stays stuck, each start of an app with the permission leaves behind one small child process (the one that waits in `stat`); nobody reaps it until the daemon answers or goes away, and a plain unmount reports the mount as busy; a lazy unmount (`fusermount3 -u -z`) or an abort of the connection ends them. The number is bounded by the starts of the person. A file that the person gives on the command line, or opens with `panpak open`, inside the FUSE tree is still resolved by the stub (it is the file the person chose), so a start with such a file waits for a stuck share, as before this change. `tests/view.py` section 6i runs only at the full level of the CI (the label `full-ci`, a push to main, the weekly run).

## GIO in the view without the permission `gvfs` (measured 2026-11-30)

The GVfs module of GIO (`libgvfsdbus.so`) opens the session bus when a process first asks GIO for its file system (`g_vfs_get_default`), and talks to
`org.gtk.vfs.*`; without `permissions.gvfs` the proxy refuses those names, so the work is wasted. Measured on the Silverblue test machine (VM A: Fedora 45,
kernel 7.3.4, glib2 2.90.1, bubblewrap 0.13.1; AMD Ryzen 7 7735HS, 4 vCPU) with GIMP 3.2.8 converted from its AppImage by `panpak convert --entry AppRun` with
**no** conversion file (so without `gvfs`; the start script's `GIO_MODULE_DIR` points at the tree's modules, which hold the module), the compiled plug-in
`file-rawtherapee -query` started by GIMP itself, 9 starts of GIMP, 25 timed runs each (n = 225), the build of `main` a3ab3c4:

| | median | min | max |
|---|---|---|---|
| in the view, as GIMP starts it | 22.1 ms | 20.7 | 25.3 |
| the same with `GIO_USE_VFS=local` | 17.8 ms | 16.7 | 20.8 |
| GIMP of Flathub (commit 2ce19259, runtime org.gnome.Platform//51), same machine | 15.0 ms | 14.4 | 20.2 |

In the trace (`strace -ff`) the plug-in in the view connects to the bus, makes the whole handshake, starts the GDBus thread (3 `clone`, +161 `futex`); with the
variable it does not. So the runtime gives `GIO_USE_VFS=local` to an app that cannot reach GVfs (PANPAK-FORMAT.md §3.1.5). **An app with the permission keeps
the module and its cost**: the conversion of GIMP in `bench/silverblue/conversions/gimp.toml` declares `gvfs = true` (Open Location with `sftp://`), so GIMP
converted with it does not gain this. The Flatpak of GIMP has `org.gtk.vfs.*` too (`flatpak info --show-permissions org.gimp.GIMP` on that machine: `org.gtk.vfs.*=talk`,
`xdg-run/gvfs`, `xdg-run/gvfsd`), and its plug-in does not load the module because that build does not ask GIO for its file system at
start (`LD_DEBUG=libs` of the plug-in: no `libgvfsdbus.so`; a process of its sandbox that asks, `flatpak run --command=python3 org.gimp.GIMP`
with `Gio.Vfs.get_default()`, gets `GDaemonVfs`): a difference of the builds, not of the sandbox.

## The compiled Python files of GIMP 3.2.8 (measured 2026-11-30)

VM A (Fedora Silverblue 45: image 45.20261119.1, kernel 7.3.4-300.fc45, systemd 262; 4 vCPU), GIMP 3.2.8 converted from its AppImage, n = 3 rounds per row unless said. PANPAK-FORMAT.md §7.6.

- The list of the first files (`panpak_core::pyfirst`): 13 programs found from 14 candidates (the first line of each `.py` outside `sys.path`), 429 files in
  the list, the same as a reading with Python's `ast` and the same order; they cover the 140 files that the 13 Python plug-ins import at a start.
- Its cost at the install, which writes the files just before: the step of the install (build 09fa80f) takes 58.7 and 69.2 ms of installs of 11.36 and
  10.03 s (0.52 % and 0.69 %, n = 2); the list alone, timed by a bench of the same code, 0.0347-0.0348 s (n = 3). On a cold disk (the caches of the VM
  dropped, a tree installed 20-25 minutes before, the host idle, n = 4): 0.129-0.301 s; with one reading thread instead of eight it was 0.32-0.48 s (n = 8).
  A prototype in Python with the same rule took 0.21-0.23 s after the install and 0.50-0.57 s cold.
- The first start of GIMP (caches dropped, clean profile, the folder taken away before each round, n = 3): 8.8874, 8.8556, 8.9157 s; Flatpak's GIMP 3.2.8
  on the same VM 9.54-9.73 s; without compiled files 11.1-11.2 s. qBittorrent, which has no Python: 0.9264, 0.4337, 0.4571 s, against 0.82, 0.49, 0.50 s on
  main before this change.
- Inside a VM, dropping the caches of the guest is not enough for a cold read: the host keeps the pages of the disk image, and a tree read minutes
  before stays fast (0.04-0.05 s).

## D-Bus summary

Apps logged, 18: MuseScore, PCSX2, qBittorrent, Krita, Jitsi, Obsidian, Zulip, Bitwarden, Neovim, Audacity,
Kdenlive, QOwnNotes, Simplenote, Joplin, PrusaSlicer, GIMP, Nextcloud, Cura and Etcher (Cura, Etcher and
Neovim reached no bus). In round 1 the Electron apps did not reach the proxy because the harness did not
set `DBUS_SESSION_BUS_ADDRESS` (a test error, fixed); now they do.

| Name or interface | Apps | Rule proposal |
|---|---|---|
| `org.freedesktop.portal.Desktop` (Settings `Read`/`ReadAll`, Properties) | MuseScore, Krita, Kdenlive, Audacity, Simplenote (5 call it); 8 watch the name | allow `Settings` |
| `org.a11y.Bus` (`GetAddress`, `Properties.Get`) | MuseScore, Audacity, PrusaSlicer, GIMP, Bitwarden, Jitsi, Obsidian, Zulip (8) | deny quietly for now; real accessibility needs a separate proxy on the accessibility bus, as Flatpak does (to evaluate) |
| `org.gtk.vfs.Daemon` (`ListMountableInfo`) and volume monitors | MuseScore, Audacity, PrusaSlicer, GIMP, Bitwarden, Jitsi, Obsidian, Zulip (8); GIMP also the monitors | deny; allowed with `permissions.gvfs` (GIMP's conversion declares it: "Open Location" with `sftp://` and `https://`) |
| `org.freedesktop.DBus.StartServiceByName` | 8 | needed by the above, deny |
| `org.freedesktop.systemd1` (name watched) | Bitwarden, Jitsi, Obsidian, Zulip (4) | deny |
| `org.freedesktop.IBus` (name watched) | Bitwarden, Jitsi, Zulip, Simplenote (4) | not the IBus bus directly; through `org.freedesktop.portal.IBus`, the portal made for sandboxes, open to every app (`PANPAK-FORMAT.md` §9.5 list 1) |
| `org.kde.StatusNotifierWatcher` | qBittorrent, Zulip, Bitwarden (3) | allow with a tray permission |
| `com.canonical.AppMenu.Registrar` | MuseScore, Audacity, Kdenlive, qBittorrent (4) | deny |
| `org.freedesktop.secrets` | Bitwarden, Obsidian (2) | NEVER, not even with a permission (it exposes every password of the keyring); these two stay without a keyring until the per-app service after the beta |
| `org.freedesktop.Notifications` | qBittorrent (1) | allow with a notifications permission |
| `org.gnome.SessionManager`, `org.freedesktop.PowerManagement` | qBittorrent, GIMP (SessionManager) | deny (inhibit) |
| own name: `RequestName` and `Activate` on its own id | GIMP (`org.gimp.GIMP.UI`), Nextcloud | allow own name only, tied to the id |
| `org.freedesktop.portal.Documents` | GIMP | NEVER to the app (as a host app it could grant documents to other ids); the outer stub grants documents |
| nothing | Neovim, Cura, Etcher | none |

Joplin (no window in Xvfb) asked only for the portal name, `systemd1` and GVfs.

## Evaluation of a random first process id (not used)

Writing `/proc/sys/kernel/ns_last_pid` in the PID namespace of the view needs `CAP_SYS_ADMIN` or
`CAP_CHECKPOINT_RESTORE` in the owning user namespace. Tested on this machine (Ubuntu, kernel 7.0,
bubblewrap 0.11.1) with `bwrap --unshare-user --unshare-pid --cap-add CAP_CHECKPOINT_RESTORE` and also with
`CAP_SYS_ADMIN`: the capability is present in the process (`CapEff` set) and the write fails with `EPERM`,
because the AppArmor profile `unpriv_bwrap` (`/etc/apparmor.d/bwrap-userns-restrict`) strips the capabilities
of everything bubblewrap starts (documented there: "its children do not have capabilities"). The method
therefore cannot work on Ubuntu 24.04 and later, nor on any system with
`apparmor_restrict_unprivileged_userns`. Also: the process that runs the app is the inner stub itself (a child of it for a converted app), which
is pid 2, so it would have to fork the app and wait for it. The lock files are removed instead (see above).
Start cost of the stale-lock search: scanning at every start took 38.8 ms against 33.4 ms with the mark `userdata/<id>.in-use` (median of 40 alternating pairs, a private folder of 2,200 entries); with the mark the search runs only after a run that did not end normally.

## Size of `/tmp` and `/dev/shm` in the view (measured 2026-11-17)

During use, not only at the start: Obsidian with 50 windows of 20 MB each (opened through the debugging port, in a scope of 7 GB) kept nothing in `/tmp` or `/dev/shm` and did not crash. Not measured yet: an export in OpenShot and in Audacity; `tests/tmp_use.py` is the tool, and the next round on the VMs runs it.

How much an app writes in the `/tmp` and `/dev/shm` of its view, to set the cap of `/tmp` (256 MiB, `view::TMP_SIZE`; since 2026-12-16 the cap holds only where the shared `/tmp` of the app in the system's `/dev/shm` cannot be used, PANPAK-FORMAT.md §9.4). Method: the harness starts each app once (fast mode); a sampler on the host reads, every 0.2 s, the files under `/proc/<pid>/root/tmp` and `/proc/<pid>/root/dev/shm` of the processes of the app (the ones with the seccomp filter of the inner stub, inside the view), in disk blocks; the maximum seen is kept. The runtime folder that the harness puts in `/tmp` is left out (on a desktop it is `/run/user/<uid>`). The script is not in the repository.

| App | `/tmp` | `/dev/shm` |
|---|---|---|
| Zulip | 1.7 MiB (sockets and files of Chromium) | 36 KiB (Chromium) |
| Audacity | 0 | 372 KiB (the database of JACK) |
| Bitwarden, FreeCAD, Joplin, Kdenlive, Krita, LMMS, Obsidian, OpenShot, QOwnNotes, Shotcut, Simplenote, qBittorrent | 0 | 0 |

Limits of the measure: one start of about 12 s with no work in the app; an app that renders, downloads or exports uses `TMPDIR` (on disk) if it follows the convention, and `/tmp` only if it writes there by name. The cap is 150 times the largest value seen; an app that needs more in `/tmp` gets ENOSPC and the remedy is its `TMPDIR`. On disk `TMPDIR` has no cap (like the private home); on a machine with the cache on a small partition the disk is what fills.

## Programs that apps write and run (measured 2026-11-18)

The rule that refuses the direct start of a file that the app wrote (PANPAK-FORMAT.md §3.1.8; `exec_written` lifts it) was tried on the 15 apps of the harness, and on Joplin, Bitwarden and Jitsi in use for 45 s with `tests/exec_scan.py`.

- All 15 apps start with the rule (window times as before the rule; the first start only).
- After 45 s the private folders of each of the three apps were searched for files with an execute bit: Joplin has `.config/joplin-desktop/cache/7zip/7za` (it copies the 7-Zip program of its bundle there and runs it to unpack plug-ins and archives), Bitwarden and Jitsi have none (Obsidian, Zulip and Simplenote have none either). So Joplin asks for `exec_written` in its recipe of the harness; the others need nothing.
- Limits of the scan: Chromium makes its processes non-dumpable, so `/proc/<pid>/maps` and `environ` of most of them cannot be read by another process of the same user; the scanner saw 3 processes of Joplin and 1 of Jitsi and none of Bitwarden. It cannot see an `execve` or a mapping of a renderer. The files with an execute bit that the app left in its folders are a fact that does not depend on it, and are what the table above is made of. An app that writes a program and runs it later (an updater on a schedule, a plug-in installed by hand) is not found by a start of 45 s: the hint in the log (the line "ended with an error after it wrote the program ...") and, later, `panpak trace` are for those.
