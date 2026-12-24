# The parity model, final build: 39 AppImages and 4 built packages (2026-12-19 and 2026-12-20)

**Corrected on 2026-12-24:** the window of VSCodium in `results.jsonl` (both systems) was an error message of its start script, not the app; the
raw rows are left as they were measured, and docs/COMPATIBILITY.md has the corrected totals.

The numbers of docs/COMPATIBILITY.md ("The parity model: 39 AppImages, final build") and the Cura case of PANPAK-FORMAT.md §9 and
THREAT-MODEL.md cite this folder.

Build: commit 74b45dc (branch convert/parity-model), `./build.sh --no-install`, release musl, not -dirty: panpak
e496ad5535690ae6afc28d605627c3c1c6fa2a4d01ad343e1fb9734fdefba964, panpak-stub
9fa9d29dbe812b3cf2c120f352f6ded4a048cb51e23e7dc13d31964b28bf207c. The runtime was installed with `install-runtime` on each machine, and
the inner stub of every start whose app was still running at the look was checked against it (`stub_ok`).

Machines (test VMs; `systems.jsonl`): Fedora Silverblue 45.20261119.1 (kernel 7.3.4-300.fc45, glibc 2.44, no FUSE 2), with
the GNOME session of its base; Bluefin 44.20261029.1 (kernel 7.2.7-200.fc44, glibc 2.43, FUSE 2), with GNOME Shell started
without a screen (`gnome-shell --headless --wayland --virtual-monitor 1280x800`, as in the earlier measures). Both runs had the same
session environment: `WAYLAND_DISPLAY=wayland-0`, `DISPLAY=:0`, `XDG_SESSION_TYPE=wayland`. Silverblue 2026-12-19 22:54 to 2026-12-20
00:05; Bluefin 2026-12-20 00:19 to 01:35. No other load: no build, no fuzz, one VM at a time; each start waited for a load below 0.5 on
the host and the VM before the run began, and the one-minute load read just before each start is the `load` field (it rises during the
run, left by the apps before).

Method: for each app the AppImage started as downloaded (`native`), then converted with `--id` only, installed, started from its launcher
(`panpak`), and looked at after 30 s; then removed. `alive`: a process of the app is still running. Window: the app acked a Wayland
toplevel (`wl_toplevels`) or a new X11 window is in `_NET_CLIENT_LIST` (`x11_new`). `xsock`: the new ends of the X server since the start
(`ss -xp`; `@` is the abstract socket; an app in its own network namespace is not seen). `scope`: the line of the start on the isolation of
abstract sockets (empty: on). Built packages (group `built`): GNOME Text Editor with `GDK_BACKEND=x11`, rofi 2.1.2 built with only xcb
(with and without the network), qBittorrent with `QT_QPA_PLATFORM=xcb`, all with `x11 = true`.

On both systems the system's `libxcb.so.1.1.0` has the sign (the `doctor` lines of the built packages: "it reaches the display by the
path of its socket"); its version is not recorded here.

Each cell is one try, looked at once after 30 s.

Files:
- `results.jsonl`: one line per app, run and path, with only these fields; paths of the test account are written as `$HOME`. The raw
  logs stay on the measuring machine (they hold paths of the test account).
- `systems.jsonl`: the system line of each run.
- `table.py` (`python3 -I table.py`): the table and the counts; `table-out.txt`: its output.

Cura 5.14.1's libxcb, read as data from its image (`unsquashfs -o 944632`, nothing run): `usr/lib/x86_64-linux-gnu/libxcb.so.1.1.0`,
sha256 aabc489094abd96c876d1c989a2da8a8aa6d28f5a676c4a84dd6d0a0c34aec5d, without the sign `\0unix:\0`; its `AppRun.env` sets
`LD_LIBRARY_PATH=$APPDIR:$APPDIR/runtime/compat/:$APPDIR/usr/lib/x86_64-linux-gnu:...`, the folders of the app first. Its exact libxcb
version is not recorded.
