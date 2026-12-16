# Apps with X11 and the network: the abstract sockets of the session manager and of the X server (2026-12-15)

The question: an app with `x11 = true` and `network = true` keeps the abstract Unix sockets of the host (Landlock cannot scope them for X11
alone, THREAT-MODEL.md §3). In the isolated view, does it reach the abstract socket of the session manager, and can it register there and
leave a command that the session runs at the next login, outside the sandbox? And can Panpak keep the scope of abstract sockets for every
app by giving X11 its socket by path (`DISPLAY=/tmp/.X11-unix/X0`)?

## Build and systems

- Build: commit `6ee612b` (`COMMIT`), the sums of `panpak` and `panpak-stub` in `SHA256SUMS` (also printed at the start of
  `out/kde1-output.txt` and `out/u2-output.txt`).
- Fedora 45 KDE (a VM, reverted to the same state before and after): kernel 7.2.15-300.fc45, Landlock ABI 10, plasma-workspace 6.8.2
  (ksmserver), libICE 1.1.2, libSM 1.2.5, libxcb 1.17.0, libX11 1.8.13, qt6-qtbase 6.11.2, gtk4 4.24.1, zenity 4.2.2, kwrite 26.08.2,
  xwininfo 1.1.7, bubblewrap 0.13.1. Plasma Wayland session, Xwayland `:0`.
- Ubuntu 24.04.5 (a VM, reverted the same way; the isolated view works there): kernel 7.0.0-44-generic, Landlock ABI 8, gnome-shell 46.0,
  gnome-session 46.0, libICE 1.0.10, libSM 1.2.3, libxcb 1.15, libX11 1.8.7, libgtk-4-1 4.14.5, zenity 4.0.1, featherpad 1.4.1 with
  Qt 5.15.13, x11-utils 7.7, bubblewrap 0.9.0. GNOME Wayland session, Xwayland `:0`.
- Without the view: `sysctl -w user.max_user_namespaces=0`, set back after.
- The apps are packages made with `pack`, with `x11 = true` and `network = true`; the entry runs a program of the host (`kwrite` or
  `featherpad` with `QT_QPA_PLATFORM=xcb`, `zenity` with `GDK_BACKEND=x11`, `xwininfo -root`) through `scripts/xwrap.py`, or the probe
  `scripts/icev.py`. Scripts: `scripts/` (`kde1.sh`, `kde2.sh`, `u1.sh`, `u2.sh`, `u3.sh`, `common.sh`; `kde3.sh` was written for a check
  after a restart and not run). Outputs: `out/` (`u1` lacked `DISPLAY`, so its part b does not count; `u2` is the run that counts).
- Edited after the measure: the name of the user is replaced by `user`; the system messages that the VMs printed in Italian are given in English
  (the text of `EACCES`, "Permission denied", and the title of a new FeatherPad window, "Untitled"); the scripts got the license line and the names of
  the local folders of the measure.

## The session manager, with the view

| Case | Where | Abstract ICE socket | Cookie of ICE seen by the app | Registered |
|---|---|---|---|---|
| a program of the user, outside Panpak, with no cookie | KDE | connected | not used | no: "None of the authentication protocols specified are supported" |
| view, `network = true`, no X11 (scope on) | KDE | `EPERM` | none | no |
| view, `x11 = true`, `network = true` | KDE | connected | none (not in the runtime folder of the view, no `~/.ICEauthority`) | no, same message |
| a program of the user, outside Panpak, with no cookie | Ubuntu, gnome-session | connected | not used | no, same message |
| view, `x11 = true`, `network = true` | Ubuntu, gnome-session | connected | none | no, same message |

The app reaches the abstract socket of the session manager, but both session managers refuse a client without the cookie, and the cookie
file is not in the view. On KDE a session saved by hand after that case held nothing to run at the next login; on GNOME only the
registration was tried. Not measured: a login after a restart (`kde3.sh` was not run); whether an app in the view can get the cookie
another way; a client that keeps many connections open to the socket.

## The scope of abstract sockets kept, with `DISPLAY` as a path

A: as Panpak starts an app with `x11 = true` (no scope); B: the scope of abstract sockets, `DISPLAY=:0`; C: the same scope,
`DISPLAY=/tmp/.X11-unix/X0`.

| System | | Qt (A / B / C) | GTK 4 (A / B / C) | xcb (A / B / C) |
|---|---|---|---|---|
| Fedora 45, libxcb 1.17.0 | view | window / none / window | window / none / window | ok / fail / ok |
| | no view | window / none / window | window / none / window | ok / fail / ok |
| Ubuntu 24.04, libxcb 1.15 | view | window / none / none | window / none / none | ok / fail / fail |
| | no view | window / none / none | window / none / none | ok / fail / fail |

With libxcb 1.15 every form of `DISPLAY` that it accepts tries the abstract socket first and stops on `EPERM`, and the path form is not
parsed (`out/u3-output.txt`). So the scope cannot be kept for X11 apps on Ubuntu 24.04: Panpak does not change it.
