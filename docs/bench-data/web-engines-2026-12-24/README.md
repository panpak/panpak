# Converted apps with a web engine: starts of 2026-12-24

Fourteen AppImages converted with no option but the id, name of the build and version from the file, installed and started from their launchers. The measure answers two questions: does the app still
open, and how many of its page processes have the sandbox of the app.

- Panpak: commit f2ed4383 of the branch `convert/web-engines` (stub sha256 000cd49b4b649e9d...), checked in the VM before the starts.
- Machines: two virtual machines on one computer, one at a time: Fedora Silverblue 45 (GNOME, Wayland) and Ubuntu 24.04 (GNOME, Wayland, PipeWire 1.0.5, the AppArmor profile of
  bubblewrap on). On Ubuntu one start of each app without the sandbox helper, then three with it.
- `starts.jsonl`: one line for each start. `seconds` is how long it was watched (25, or 30 for the second page in Obsidian), or how long it lived. `pages` are the processes with `--type=renderer`;
  `pages_protected` those in a PID namespace below the app and with a seccomp filter more than it. `launcher` says whether the app was still running.
- `case`: `start`; `no sandbox helper` (Ubuntu); `second page`: a `webview` with a page of the internet, put into the window of Heroic and of a vault of Obsidian through their debugging port.
- A picture of the screen was taken at every start and looked at. The pictures are kept by the maintainer.

What the numbers do not say:

- The start number 2 of Joplin ends at once with status 0 on both systems. The measure ends each app by force and starts it again after two or three seconds; Joplin refuses a second copy for 10 seconds after
  such an end (its lock file). It is the same with Panpak of main (a6054bc5, on Ubuntu).
- On Ubuntu 24.04 the windows of Logseq and Super Productivity, and the welcome window of Zettlr, are not visible in the pictures although the apps run. It is the same with Panpak of main. Cause not known.
- VSCodium shows the message of its start script, not the app, in this build.
- Two browsers without the sandbox helper show the question for the permission of the system, so they have no page.
- Nothing beyond the start was tried but the second pages.
