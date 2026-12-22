# Unix sockets with Landlock V9 and without the isolated view (2026-12-15)

Question: with Landlock V9 and without the isolated view, can an app reach the session bus by its path, a socket in the shared /tmp, and
a socket in /var/tmp (the case of the unit test `sandbox_unix_allow_path`)? Cited by THREAT-MODEL.md KL-4.

**Commit of Panpak: 9993982** (branch of PR #222; `git describe --always --dirty` gave `9993982`, with no `-dirty`). `cargo build --release --locked --target x86_64-unknown-linux-musl -p
panpak -p panpak-stub`: panpak `bba46fe3d7e405f72bf907671cc9cfb6cf1615abd8afbf0e05ef826f9369595a`, panpak-stub
`afa3ceb61295a7eee13d415987236ea8e3f51e73f8575103a7dd329d61bb13ab`. The only runtime of the isolated home, `runtimes/2/panpak-stub`, has
that sha256 (`vm-output-2.txt`); in the run with the view the inner stub is seen at that path (`vm-output.txt`, case 2).

## System

A test VM, reverted to its clean snapshot before and after: Fedora Linux 45 (KDE Plasma Desktop Edition), kernel
**7.2.15-300.fc45.x86_64**, LSMs `lockdown,capability,yama,selinux,bpf,landlock,ipe,ima,evm`, bubblewrap 0.13.1, a real Plasma Wayland
session (autologin) with its session bus at `/run/user/1000/bus` and Xwayland `:0`. **Landlock ABI read from the kernel**
(`landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION)`): **10**; Panpak uses at most V9, and `panpak doctor` says "Landlock V9".

## Without the view

`sudo sysctl -w user.max_user_namespaces=0` (the value was 15344 and was set back after each case): a system where unprivileged user
namespaces are off. bubblewrap fails (`Creating new namespace failed: ... (ENOSPC)`) and Panpak takes its path without the view:
`install` and `inspect` say "Reduced isolation", `isolation layers: Landlock path sockets (V9) + Landlock abstract-socket scope (V6)`,
`NOTE: no isolated view: the kernel does not allow user namespaces for ordinary users` and `session bus: none (no isolated view)`; the app
ran in the namespaces of the host.

## Results

The app is a Python script packed with `panpak pack` (no `[permissions]`), installed in an isolated HOME with the real
`XDG_RUNTIME_DIR=/run/user/1000`, started by its launcher. n = 1 per socket (a yes or no of the kernel).

| Socket | Connected | Exact result |
|---|---|---|
| session bus `/run/user/1000/bus` | no | `EACCES: Permission denied` |
| `/tmp/panpak-v9probe.sock`, not listed | yes | the listener answered |
| `/var/tmp/panpak-v9probe.sock`, not listed | no | `EACCES: Permission denied` |
| Xwayland `/tmp/.X11-unix/X0` | yes | X11 setup without a cookie: `Failed (refused)`; with the cookie the app read from `/run/user/1000/xauth_*`: `Success (connection accepted)` |

Every stream socket the app could see under `/run/user/1000` (three levels) and `/tmp` (two levels), connect only (`vm-output-3.txt`):
the session bus, PipeWire, PulseAudio, ssh-agent, at-spi and the stream sockets of systemd are denied with `EACCES`, and the same probe
from a shell of the host connects to them, except `systemd/inaccessible/sock`, which refuses the host too; in /tmp the X server and the session manager of Plasma (`/tmp/.ICE-unix/*`) connect.
Datagram sockets were not tried (`systemd/notify` answers `EPROTOTYPE` to a stream and a seqpacket connect, inside and outside), and the
router socket of an app that was not running refuses everyone (`ECONNREFUSED`). The run had no `WAYLAND_DISPLAY`, so it says nothing
about Wayland. With the view (case 2) /tmp, /var/tmp and
/tmp/.X11-unix are not in the app's file system, and `/run/user/1000/bus` is the filtered bus of Panpak.

Why: the stub gives `/run` only read rights, without `ResolveUnix`, which Landlock V9 checks on `connect()`; the shared /tmp gets the
read-write rights, which at V9 include `ResolveUnix`; the X cookie is readable because `/run` is.

Not measured: what the app can do as an X client after the setup, whether the session manager accepts it (its cookie is under
`/run/user/1000` too), other desktops and other kernels with V9.

## Files

`vm-output.txt` (system, package, case 1 without the view, case 2 with it), `vm-output-2.txt` (stub files, X11 setup inside and
outside), `vm-output-3.txt` (every socket), `scripts/` (the probe apps and the scripts run on the VM). In these copies the name of the
user is replaced by `user`, the 24 recovery words of the throwaway test key are left out, the total line and the dates of `ls`, printed
in the language of the VM, are given in English, the scripts got the license header, and the three probe apps got this folder's name in
their first comment.
