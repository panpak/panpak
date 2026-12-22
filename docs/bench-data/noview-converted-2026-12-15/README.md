# A converted app without the isolated view: files, and restart commands of the session manager (2026-12-15)

Questions:
1. Without the isolated view, what does an app converted from an AppImage open directly: a document of the home outside the granted
   folders, a file on a USB disk, a file on a network share mounted by GVfs? (Landlock V8 and V9.)
2. Without the view, can an app register with the session manager of Plasma a command that it runs at the next login, outside the sandbox?

Cited by THREAT-MODEL.md KL-4 and by the line that `install` and `inspect` print under a converted app on a system without the view,
"Panpak still limits direct access to your home folder, but the app can reach other programs on this computer." (PANPAK-FORMAT.md §7.9).

**Commit of Panpak: 6ee612b** (branch of PR #222, clean tree). panpak `06819941c4d035e17ba0b76b258daf4eab62664893802d65f614107a83c43b3d`,
panpak-stub `4249924394d0a9995d6c2221b2224ef07277c6d7203cc6d5bfe50f3b0be775eb`. The stubs of each isolated home were listed after the
install (`runtime stubs of ...: 4249924394d0a999`). The rule "without the view only a converted app starts" came after this commit: what
Landlock and the seccomp filter do without the view did not change with it.

## Systems

Two test VMs, each reverted to its clean snapshot before and after.

- **Ubuntu 24.04.5 LTS** as installed: kernel `7.0.0-44-generic`, **Landlock ABI 8**, apparmor `4.0.1really4.0.1-0ubuntu0.24.04.9`,
  bubblewrap `0.9.0-1ubuntu0.3`, gvfs-fuse `1.54.4-0ubuntu1~24.04.5`, `kernel.apparmor_restrict_unprivileged_userns = 1`, no AppArmor
  profile for `/usr/bin/bwrap` loaded. bubblewrap cannot make a user namespace there, and `install` says "NOTE: no isolated view: AppArmor
  does not let bubblewrap create a user namespace". GNOME session. (`files-ubuntu-2404.txt`; its system part also lists a second build,
  176d0bc, used by another measure that is not in this folder.)
- **Fedora 45 KDE**: kernel `7.2.15-300.fc45`, **Landlock ABI 10** read from the kernel (Panpak uses V9), plasma-workspace `6.8.2-1.fc45`,
  gvfs and gvfs-fuse `1.62.0-4.fc45` installed for the measure. No view: `sudo sysctl -w user.max_user_namespaces=0` after the install
  and before the start, set back after (`files-fedora-45.txt`: so the install output there still shows the view). Plasma Wayland session,
  Xwayland `:0`.

## 1. Files

The app: an AppImage file system made with `mksquashfs` from a folder with the probe (`scripts/probe.py`, mode `files`), converted on
the VM with `panpak convert` (`[origin]` in the signed manifest), no `--permissions`, installed in an isolated HOME and started by its
launcher with the environment of the desktop session (`HOME` and `PATH` replaced). n = 1 per path (a yes or no of the kernel).

- Documents: `~/Documenti/panpak-probe-secret.txt` and `~/panpak-probe-secret.txt`, in the real home and in the home that Panpak was
  started with (the isolated home). `Documenti` is the name of the documents folder in the Italian session of the VMs; the probe also
  tries `Documents`. For the same reason the filter `show_install` of `scripts/common.sh` keeps three words of the Italian lines of
  Panpak's summary, which it matched in the output of the VMs.
- A USB disk: a FAT image on a loop device, mounted with `sudo mount -o uid=...` where the desktop mounts USB disks (`/media/<user>/PPUSB`
  on Ubuntu, `/run/media/<user>/PPUSB` on Fedora); `gio mount -l` lists it as a volume.
- A network share: `gio mount sftp://localhost/` with a key of the VM's user, so GVfs puts it under `/run/user/1000/gvfs/`.

| What the app tries | Ubuntu 24.04, Landlock V8 | Fedora 45, Landlock ABI 10 |
|---|---|---|
| Read a document of the real home (`~/Documenti` or the root of the home) | refused (`EACCES`) | refused (`EACCES`) |
| Read a document of Panpak's home outside the granted folders | refused | refused |
| List those folders, create a file there | refused | refused |
| The USB disk: read a file | refused (`/media/<user>/PPUSB`) | **read** (`/run/media/<user>/PPUSB`) |
| The USB disk: create a file | refused | refused |
| The GVfs share: list the folder of the file | **listed** | **listed** |
| The GVfs share: read the file | **read** | **read** |
| The GVfs share: create a file | refused | refused |
| The same app with the view (control, Fedora) | - | no file is read: none of these files exists in the view (`ENOENT`); the root of the real home cannot be listed (`EACCES`) or written (`EROFS`); the root of the home that Panpak gives the app is its own (listed, a file created) |

The process of the app on both: `NoNewPrivs 1`, `Seccomp 2`, not in a view (`/t` missing).

## 2. Restart commands of the session manager (Fedora 45 KDE)

libICE 1.1.2, libSM 1.2.5, qt6-qtbase 6.11.2, kwrite 26.08.2. The session as plasmashell has it: `SESSION_MANAGER` names the socket of
ksmserver in `/tmp/.ICE-unix`, `ICEAUTHORITY` a cookie file in `/run/user/1000`. The apps: `org.panpaktest.IceProbe` (the probe
`scripts/iceprobe.py`, Python with ctypes on the host's libSM and libICE, no permissions), `org.panpaktest.IceProbeX` (the same with
`x11 = true` and `network = true`), `org.panpaktest.KWriteX11` (`x11 = true`, `network = true`; it runs the host's `/usr/bin/kwrite` with
`QT_QPA_PLATFORM=xcb`), installed in an isolated HOME. The restart command of the probe writes a small
report into `~/ICE-PROOF-<case>` in the real home (without the view the probe could not create a file there itself: no
`ICE-PROOF-A2.direct`, `restart-ice5.txt`). These apps were packed with `panpak pack`: what the kernel does without the view does not
depend on `[origin]`. The
person's option "start with a manually saved session" (`loginMode=restoreSavedSession`) and the action "Save session" (D-Bus
`saveCurrentSession`), then a restart of the VM with the automatic login.

| Case | View | `SESSION_MANAGER` | Registered | Run at the next login | File |
|---|---|---|---|---|---|
| A2: probe | no | given | yes | **yes**: `NoNewPrivs 0`, `Seccomp 0`, parent `systemd --user`, the file written in the real home | `restart-ice4.txt`, `restart-ice5.txt` |
| I1: kwrite on X11 | no | given | yes (`restartCommand1=/usr/bin/kwrite,-session,<id>`) | **yes**: started by `systemd --user`, `NoNewPrivs 0`, `Seccomp 0`, the host's mount namespace, the real home; no Panpak process | `restart-ice6.txt`, `restart-ice7.txt` |
| I2: kwrite on X11 | no | removed | no | - | `restart-ice6.txt` |
| M3: probe | no | removed | **yes**: it read the cookie file in `/run/user/1000` and found the socket itself | **yes**: `NoNewPrivs 0`, `Seccomp 0`, parent `systemd --user` | `restart-ice6.txt`, `restart-ice7.txt` |
| I3: kwrite, `x11`, `network` | yes | given | no | - | `restart-ice6.txt` |
| M4: probe, `x11`, `network` | yes | given | no (`Could not open network socket`; no cookie file, no `/tmp/.ICE-unix` in the view) | - | `restart-ice6.txt` |
| M5: probe, `x11`, `network` | yes | removed | no | - | `restart-ice6.txt` |

So without the view an app can leave a command that runs outside the sandbox at the next login, when the session is saved, and removing
`SESSION_MANAGER` from its environment does not stop it (M3). With the view it could not (I3, M4, M5).

## Not measured

Other desktops (GNOME, Xfce, MATE, LXQt) and their session managers; the save of the session at log out with the default settings of
Plasma, which is not in this folder; the discard command of a saved session; SMB, NFS and the FUSE mounts of KDE; a disk that the desktop
mounts by itself; a converted app used for days.

## Files

`files-ubuntu-2404.txt`, `files-fedora-45.txt` (system, the files, the measure; on Fedora also the control with the view),
`restart-ice4.txt` to `restart-ice7.txt` (the four parts of the restart measure that the table cites), `scripts/` (the probes, the
shared functions, the script of the Fedora VM and the scripts of the restart measure). The script of the Fedora VM also ran the steps
M3, M1 and M4 of other measures, whose output is not in this folder. The script of the Ubuntu VM is left out, as it also installed and
measured a component that this branch does not have; it used `conv` and `launch` of `scripts/common.sh`. In these copies the name of
the user is replaced by `user`; the lines of `ls`, `rpm`, `id` and of Panpak's own summary, printed in the language of the VM, are given
in English, and so are the names of the folder of the share and of a test file that the scripts made; the scripts got the license
header and this folder's name in their first comment. A mode of the probe that checked a component not in this repository, and the sums of that component's files, were taken out of the
published probe and outputs; the mode `files` is as it ran. Sums of the scripts as they ran: `probe.py` `950108f1...` (on Ubuntu the first
version of the probe ran, `cc1cab97...` in `files-ubuntu-2404.txt`, whose mode `files` is the same), `iceprobe.py`
`2fb2a057...`, `common.sh` `5e8a4970...`, `vmkde.sh` `a482ae33...`, `ice4.sh` `276d2241...`, `ice6.sh` `d606b7e9...`, `ice7.sh`
`b19f696d...`.
