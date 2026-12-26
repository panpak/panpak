# Converted apps after the change of the starts, 2026-12-25

The 39 AppImages of `final-parity-2026-12-19`, converted with no option but the id, installed, started from their launchers and looked at after 30 s in a picture of the screen. One VM at a time on one computer.

- Commits: b33d0712 on Fedora Silverblue 45, fda7bc28 on Ubuntu 24.04 (PipeWire 1.0.5, the AppArmor profile of bubblewrap on, with the sandbox helper), both of the branch `start/converted-starts`; "main" is
  f2ed4383. fda7bc28 differs from b33d0712 in the starts: an app is never started a second time, and a command that goes past its own start script leads to it. The runtime was checked by its sha256 in each VM.
- `starts.jsonl`: one line for each app and system. `own_window` was decided by looking at the picture. For Heroic on Ubuntu the picture of this round failed; it was looked at in two other starts.
- `windows.jsonl`: the starts made to find why a window does not show or an app does not open: original and Panpak. `nogpu` is `--disable-gpu`, `x11` is `--ozone-platform=x11`, `trace` prints the Wayland
  messages, `software` is the software OpenGL of Mesa. `first_frame_s` empty: the desktop never got a window of the app. Xournal++ gets one, but it is its crash window.
- `krita.jsonl`: seconds from the start to the main window; `first` is a start with new data. Three starts of the original in the first round of the first series are left out: the script did not see their main window.
- The pictures are kept by the maintainer.

What the numbers do not say: an app that opens was not used further. The 39 apps were not started with main on Ubuntu. The lines of Azahar, Hydrogen and Heroic in `windows.jsonl` for the original run it unpacked, without FUSE.
