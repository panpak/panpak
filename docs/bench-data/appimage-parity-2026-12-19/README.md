# The parity model against the model of #231: 39 AppImages (2026-12-19)

The numbers of docs/COMPATIBILITY.md ("The parity model: 39 AppImages") and of PANPAK-FORMAT.md §7.9 that cite this folder.

Machines: test VMs, Fedora Silverblue 45 (kernel 7.3.4-300.fc45, glibc 2.44, no FUSE 2) and Bluefin 44 (kernel 7.2.7-200.fc44, glibc
2.43, FUSE 2 present); the lines of `systems.jsonl` give each run its system, the sha256 of `panpak` and of the stub that ran, and the
session. Every run had the same session environment: `WAYLAND_DISPLAY=wayland-0`, `DISPLAY=:0`, `XDG_SESSION_TYPE=wayland`.

Builds (all release musl, not -dirty):
- `current`: the model of #231. The 19 apps of the first sample: branch convert/compat-appimage at 20fe2f2 (code of 7bc8c81) on
  Silverblue and cf94079 on Bluefin (commits of the branch of #231), and on Bluefin KeePassXC again at 29b2968 (branch of #231, after
  the rule for an `AppRun` that runs `systemd-run`; its row replaces the one at cf94079, which is kept with `superseded_by`); the 20 apps
  of the second sample: main at b82c3b1.
- `parity1`: a local prototype, commit 068ede3 (start always the `AppRun`, `x11` always, the `systemd-run` of the view). Not published.
- `parity2`: a local prototype, commit ac172fd on top of 068ede3 (the arguments of `Exec=` kept when it names AppRun, Wayland first for
  every app, X11 by the path socket with the scope of abstract sockets on). Not published. On Bluefin it ran only on the apps whose
  result can change (X11 in parity 1, or changed on Silverblue): 15 of the 39; the other 24 values of that column are the parity 1
  results.
The prototypes are the base of the parity pull request but not its code: its final table, measured on its own build, replaces these
numbers.

Method: each app converted with no option but `--id`, installed, started from its launcher, and looked at after 30 s. `alive`: a process
of the app is still running. Window: the app asked the compositor for a toplevel and acked its configure (`wl_toplevels`), or a new X11
window is in `_NET_CLIENT_LIST` (`x11_window`). `convert_rc` and `install_rc`: the exit codes of `panpak convert` and `panpak install`.

Files:
- `results.jsonl`: one line per app, system and column, with only these fields and `source`, the results file of the measuring machine
  it comes from (the raw logs stay there: they hold paths of the test account); `compare.py` skips a line with `superseded_by`;
- `systems.jsonl`: the system lines of each run (the path of the Xwayland cookie left out);
- `compare.py`: the table from `results.jsonl` (`python3 -I compare.py`); `compare-out.txt`: its output.

Alive (the apps that had a process after 30 s): Silverblue 27 (current), 29 (parity 1), 28 (parity 2); Bluefin 28, 29, 29. Apps on X11
in parity 2, the same on both: AppImageUpdate, Audacity, Cryptomator, FreeCAD, Hydrogen, MuseScore, Nextcloud, Opal, RawTherapee,
Vision, Whatsie.
