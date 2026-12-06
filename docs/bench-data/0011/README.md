# Raw data of decision record 0011 (the glibc family is a farm entry, the package carries Wayland, the floor is a check)

The files that `docs/decisions/0011-glibc-family-in-the-farm.md` cites, copied from the maintainer's results folder. Each file keeps its lines: the
user name, the host name and the private work folders are replaced on the same line (`user`, `/home/user`, `test-host`, `<results>`, `<work>`), so
that the line numbers hold. The five scripts (`*.sh` and `*.py`) have one line more: the license header of the repository, after the
first line when that is `#!`. Files that hold the environment of a process (`environ*.txt`), a tar of modules and one compiled test program are not
copied. Times are CET.

**The code.** The numbers come from the prototype branch `proto-glibc-farm` of this repository, which is published so that its commits can be checked
(not merged, no pull request): `f9e6961` (the prototype) and `2a47b5f` (no `GCONV_PATH` and no copy of the gconv modules), both from main `8df0a0d`.
The prototype chose the glibc side by the earlier rule (the newer glibc wins), which the record does not keep. Release binaries built from a clean
tree with 8 jobs:

| commit | panpak (sha256) | panpak-stub (sha256) |
|---|---|---|
| main `8df0a0d` | `7638cecd0289f047…` | `f0c9e83e6537e0f4…` |
| `f9e6961` (run 1 of `farm/`) | `c77f21bc…` | `572d8c71…` |
| `2a47b5f` (run 2 of `farm/`, and `checks/`) | `ae6a74ace61c8b1e…` | `8a09b1c218031841…` |

The build of each folder:
- `floor/`: main `8df0a0d` (the package of Text Editor, sha256 `1c2e72cb81de12c7…`). The check itself is a local script of the maintainer,
  `floor-check.py` (221 lines, sha256 `49c7cb6d…`), not in this repository: PR 2 of the series made the check the command `panpak floor-check`,
  which runs the code of the start instead of rules of its own.
- `two-mounts/`: no binary of Panpak; the views of bwrap are made by hand by the scripts next to the outputs, on main `8df0a0d`. The size of that
  prototype (680 lines added, 22 removed) is of the local branch `proto-glibc-family` (commits `aaed799` and `1bea055`, from `8df0a0d`), which is
  not published.
- `farm/`: `f1/`, `f2/`, `startup*`, `setup.txt` and `sizes.txt`: `2a47b5f` against main `8df0a0d`; `w/`: `f9e6961` (W does not depend on the
  gconv change of `2a47b5f`).
- `checks/`: `2a47b5f` against main `8df0a0d`; the probe and the two scripts are in `checks/tools/`.

| Folder | What | Date | Machine |
|---|---|---|---|
| `floor/` | The static check of Text Editor 51.0 (`debian-14`) against the libraries of Ubuntu 24.04 (`check-debian14-on-2404.txt`), the check by hand with `readelf -V` and `nm -D` (`cross-check.txt`), the setup of the system libraries (`system-setup.txt`), the `meson.build` files read (`upstream-meson/`, with `SHA256SUMS`) | 2026-12-05 | the maintainer's computer (Ubuntu 26.04); the libraries from an `ubuntu-toolbox` 24.04 image with the packages of a desktop |
| `two-mounts/` | The cost per start of the earlier design (`/bin/true`, 30 starts per case after 5 of warm-up, alternated, 3 runs): two file mounts (`two-files/cost.txt`), a third mount over the gconv folder (`gconv-covered/gconv3.txt`), the family's gconv folder mounted over its compiled path (`gconv-family/toolbox.txt`, `gconv-family/fedora-cost.txt`) | 2026-12-05 | VM A (Fedora Silverblue 45, kernel 7.3.4), Ubuntu 24.04 toolbox in it |
| `farm/` | F1: Text Editor 51 in the Ubuntu 24.04 toolbox with the family (`f1/`: maps, farm, arguments of bwrap, `/bin/sh` in the view); F2: the same package on Fedora 45 with main and with the prototype (`f2/`); the start to the first frame, n = 10 alternated (`startup.jsonl`, `startup-summary.txt`); W: an EGL client on Wayland with the system's libraries, the package's four and three (`w/`); the sizes (`sizes.txt`) | 2026-12-05 | VM A, Fedora Silverblue 45, and an Ubuntu 24.04 toolbox in it |
| `checks/` | Seccomp and Landlock: 51 checks of a probe, compared across cases (`probe-compare.txt`, `<case>/probe.json`); the state of Text Editor in `/proc` (`<case>/te-status.txt`); gconv on AlmaLinux 10 with only the base modules and with `glibc-gconv-extra` (`alma-*`), and with the rewrite of the gconv path (`alma-*-gconv/`); the private symbols of the gconv modules (`gconv-abi/`); the setup of the toolboxes (`setup/`) | 2026-12-06 | VM A, Fedora Silverblue 45, with Ubuntu 24.04 and AlmaLinux 10 toolboxes |
| `optional-group.md` | The design of the optional group, which the record postpones (translated from the maintainer's notes) | 2026-12-05 | none |

All the toolboxes run on the kernel of the VM (7.3.4-300.fc45), so the kernel is the same in every case: a limit of the checks of seccomp and Landlock.
"Ubuntu 24.04 toolbox" is not a real Ubuntu 24.04: it has the libraries of 24.04 and the kernel of Fedora.
