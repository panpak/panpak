<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Requirements

What a system needs to run Panpak apps, what each part gives, and what happens without it. `panpak doctor` checks a
system and says which part is missing and how to fix it; `panpak doctor <package>` checks one package against the system. `panpak doctor` also checks that every
installed app has its menu entry and its launcher and says what to do when one is missing; `panpak doctor --fix` puts back what is missing, and only when you run it.
The tests and the distributions behind these statements are in [COMPATIBILITY.md](COMPATIBILITY.md) and
[../distro-matrix.md](../distro-matrix.md); the sandbox rules in [../THREAT-MODEL.md](../THREAT-MODEL.md).

## To run apps

- The runtime (`panpak-stub`) comes with `panpak`: the release tarball and `target/<triple>/release` hold both files. `panpak install` puts the one
  beside the running `panpak` in `~/.local/share/panpak/runtimes/` when there is none, or the installed one has an older ABI or is of an earlier build (never in the place of one of a release or of a later build), and says so in one line;
  `panpak build` puts it in the package and installs nothing. Nothing is
  installed as root.

- **Architecture:** x86-64 Linux only. The runtime is a static musl binary built for `x86_64-unknown-linux-musl`. ARM (`aarch64`) is **not
  verified**: nothing was built, tested or measured there, no release is made for it, and the lists of system calls of the processes that
  stand beside an app (the router of the bus, the filter of the sound) are written for x86-64 alone. The format and the code name `aarch64` in some places; that is preparation, not support.
- **Kernel, with Landlock enabled** (`landlock` among the active security modules). Linux 5.13 is the minimum (Landlock 1,
  file rules): below it the runtime refuses to start an app. Later versions add rules, and the runtime uses what the kernel has:
  - Linux 6.7 (Landlock 4): TCP port rules. Without them an app that asks for no network can only be started with `--network-unfiltered`, and an
    app that lists ports is refused. An app with `network = true` and no ports starts (it asks for no filter).
  - Linux 6.12 (Landlock 6): scopes that confine abstract Unix sockets and signals.
  - Linux 7.1 (Landlock 9): rules for Unix sockets by path.

  The table with the effect of each version is in [../THREAT-MODEL.md](../THREAT-MODEL.md).

  `openat2(2)` (Linux 5.6, below that minimum): every read of the files of an app outside the sandbox that could follow a link goes through
  it, so that no link of a package can lead a read out of its tree. There is no other way: where a filter of system calls around panpak refuses it (an old container
  runtime answers `EPERM`), panpak stops with `PANPAK-E2010`.
- **glibc:** an app uses the glibc of the system unless its package carries its own. A package built from source carries the glibc family of
  its build image (`debian-13`: 2.41, `debian-14`: 2.43; a package built on `ubuntu-24.04` carries none and needs 2.39) and uses it only where the system's glibc is lower than what its files ask
  (`[host].glibc`); it needs glibc 2.39 or later (the floor of the runtime: Ubuntu 24.04, Linux Mint 22, Debian 13), and `install` and `update`
  refuse it below with `PANPAK-E2005` when the family would be needed. A package without the family (made by hand, or built on `ubuntu-24.04`) needs what its files ask, with
  the same refusal. An AppImage converted
  with `panpak convert` needs what the AppImage was built against (Cura needs 2.38 in the compatibility tests). Hosts with another libc
  (Alpine) run only packages that carry glibc and its loader, or static programs.
- **bubblewrap** (`bwrap`, a program of the system as THREAT-MODEL.md §2.7 says, optional) with unprivileged user namespaces. It provides the isolated view (needed by a package whose programs find their loader at `/t`: every package built from source on a Debian image, whose programs start from `/t/.farm/loader`, and a conversion of GIMP 3.2: PANPAK-FORMAT.md §7.4; `install` warns when it is missing), and any version will do: the view uses only options that bubblewrap 0.8 (Debian 12) already has, so Ubuntu 24.04 (0.9) and Debian 13 and Fedora (0.11) work the same; no overlay is used. Without it only an
  app converted from an AppImage starts, and only without isolation, after the person allowed it (PANPAK-FORMAT.md §7.9); every other app refuses
  to start (`PANPAK-E2009`). Such an app runs with Landlock and the seccomp filter and Panpak promises nothing about them: below Landlock 9 it
  can reach the session bus and the agents through their sockets, it sees the real `/proc`, `/sys`, `/run` and `/tmp`, it has no process and IPC
  namespaces of its own, links it opens go to the system `xdg-open` from inside the sandbox, and an app with no network permission can still
  send UDP (THREAT-MODEL.md KL-4). On Ubuntu 24.04 and later an AppArmor profile for `bwrap` is needed: Ubuntu 26.04 has it turned on;
  on Ubuntu 24.04 it comes with the package `apparmor-profiles`, which does not turn it on, so it has to be turned on once, with the commands that
  `panpak doctor` gives (copy it into `/etc/apparmor.d/` and load it). Apps with `inner_sandbox` (Chromium and Electron apps that keep their
  own sandbox) also need, on Ubuntu 24.04 and later, the sandbox helper: `/usr/libexec/panpak/sandbox-helper` and the AppArmor profiles
  `/etc/apparmor.d/panpak-sandbox-helper`, installed by Panpak's system package (the recommended way) or from the dialog of the system
  permission (one password), with an entry for the person in the ACL of `/usr/libexec/panpak/` and of the sandbox helper (only the accounts with
  an entry may run it; an entry counts at the next start, with no new login; the file system of `/usr` needs POSIX ACLs). bubblewrap MUST fall back to `mount(2)` when `mount_setattr` returns `ENOSYS`: releases before 0.13 do not
  call `mount_setattr`, and 0.13 or later falls back unless it is built with `-Dassume_kernel` 5.12 or higher (bubblewrap `NEWS.md`,
  0.13.0, #756 and #785; measured with bubblewrap main 10041dc, decision 0010, F10). Not implemented yet: the dialog of Ubuntu 24.04 as
  shipped (the first row of the table of `PANPAK-FORMAT.md` §9.10), and the dialog coming back when a newer `panpak` brings a different
  sandbox helper or different profiles. A converted app that is no browser starts without the sandbox helper too, and then without its own sandbox.
- **The private D-Bus bus of each app** (step 13p) needs all of these, and `doctor` says which one is missing:
  - the isolated view (bubblewrap);
  - `xdg-dbus-proxy` 0.1.5 or newer, a program of the system (THREAT-MODEL.md §2.7: in `/usr/bin`, `/bin`, `/usr/sbin`, `/sbin` or
    `/run/current-system/sw/bin`, owned by root; a dependency of Flatpak, so usually present where Flatpak is);
  - a systemd user manager reachable on `$XDG_RUNTIME_DIR/bus`, which gives the app its own scope (the identity the portals read), and the
    session bus socket.

  The router that serves the bus is a process of the runtime itself: there is nothing more to install, and it needs no privilege. For the portals to
  know the app as `panpak.<id>`, `xdg-desktop-portal` must be there and the menu entry `panpak.<id>.desktop` that `install` writes must exist (portal
  1.21 and later check it). Without the bus the app has no session bus: no portals, notifications, tray icon or media keys, and its single-instance
  name is not shared between copies. Accessibility works when the host has the AT-SPI bus; if not, the app is not visible to screen readers.
- **systemd** is therefore needed for the bus. Without the bus, the runtime does not need systemd: if it exists, the journal socket and the
  systemd-resolved socket are made available to the app (the resolver only if the app asks for network), and `XDG_RUNTIME_DIR` is used for the sockets.
  The `/tmp` and `/dev/shm` that the copies of an app share are in the system's `/dev/shm` (`/dev/shm` falls back to `XDG_RUNTIME_DIR`).
- **The sound server** (pipewire-pulse or PulseAudio) serves the PulseAudio socket of `audio`. With PipeWire, the user's systemd and
  `pw-config` (in `pipewire-utils` on Fedora, `pipewire-bin` on Debian and Ubuntu, `pipewire-tools` on openSUSE, `pipewire` on Arch), Panpak starts a
  sound server of its own for the apps, where they cannot change the volume or the output of other programs or load modules, and where
  they can still stop the sound of other programs. Below PipeWire 1.1.81, or when its version cannot be read (also while that server is still starting), a filter of the runtime, one process for each copy of an app,
  keeps them from loading modules. Without one of them, or without `pipewire` among the programs of the
  system, the apps use the socket of the session. `panpak doctor` says which of the two the apps get (PANPAK-FORMAT.md §9.2,
  THREAT-MODEL.md KL-30).
- **Also used:** `xdg-open` of the system (THREAT-MODEL.md §2.7) to open links (the app is told if it fails; on a system whose only browser is a Flatpak, `XDG_DATA_DIRS` must
  list the Flatpak export folders, which the runtime adds when the variable is unset), a Wayland or X11 session for graphical apps, and for `convert` an AppImage
  with a squashfs 4 image or a DwarFS image compressed with zstd (or not compressed).

- **To convert an AppImage, or pack an app, whose icon is an SVG** (optional): Python 3 with `gi`, and GdkPixbuf with its description for `gi` and its reader of SVG
  (`python3-gi`, `gir1.2-gdkpixbuf-2.0`, `librsvg2-common` on Debian and Ubuntu). Without them the package gets a smaller PNG of the app, or the app shows its initial, and the command names what to install.
  The tests of the icons (`cargo test -p panpak`, `tests/icon_pictures.py`) need them too.

## To build Panpak

- `build.sh` (run as ./build.sh) does everything below and says what is missing. It needs `rustup` (the Rust toolchain of `rust-toolchain.toml`, 1.99.1, and the target
  `x86_64-unknown-linux-musl` are installed by it), `python3` with `venv` (Debian and Ubuntu: `python3-venv`) and network access (PyPI for Zig,
  `static.rust-lang.org` for the toolchain, crates.io). It prepares Zig 0.17.0, the C compiler and linker: the pinned one that
  `scripts/zig-env.sh` finds (the one place that looks for it for every script), else the pinned wheel installed in `target/zig-venv`
  (`pip install --require-hashes -r ../tools/requirements-zig.txt`). `scripts/repro-build.sh` builds twice and compares the bytes; the
  reference hashes are in [../REPRODUCIBLE-HASHES.md](../REPRODUCIBLE-HASHES.md).
  At its end `build.sh` updates the panpak and the runtime installed for the user; `./build.sh --no-install` builds and leaves them as they are.

## To build an app from source (`panpak build`)

- bubblewrap with user namespaces (the build runs in a sandbox with no network), network access to the registry and to the Debian snapshot service
  for the first build of an image, and the memory the recipe declares (`build.memory`; the build checks it and runs in a systemd scope with a cap when
  it can). No root, no Docker, no daemon.
- The build image `debian-13` is made from the pinned base image and the dated package snapshot of `panpak.lock`. GTK 4 in it is rebuilt once per
  image version with a one-line patch (defect 54, [PRIVATE-BUS.md](PRIVATE-BUS.md)); the patch is recorded in the lock and in the manifest.
  See [SOURCE-BUILD.md](SOURCE-BUILD.md).

## To run the tests

- The tests that use bubblewrap, `xdg-dbus-proxy`, a systemd user manager, `xdg-desktop-portal` and `python3-gi` skip with a message when one is
  missing. The app harness also needs `xwininfo` and `Xvfb` for X11 apps and `sway` 1.9 or newer for Wayland apps ([APP-HARNESS.md](APP-HARNESS.md)); its check of the time to the
  window (`tests/apps/check_window_timing.py`) needs `foot` too.
