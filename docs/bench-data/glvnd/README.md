# Raw data of the libglvnd family (PANPAK-FORMAT.md §7, addition 1b)

The files that `PANPAK-FORMAT.md` §7 (additions 1a and 1b), `docs/COMPATIBILITY.md` (graphics libraries of a default install) and
`docs/SOURCE-BUILD.md` §6.7 cite. The files of the VMs were copied from the maintainer's results folder of 2026-12-01; `mixed-dispatchers/` was made
again on 2026-12-02, and `qbittorrent/` was made on that day. Each file keeps its lines: the user name in the home folders is replaced on the same line (`/home/user`, `/var/home/user`); in
the build logs of `qbittorrent/` the folders are `<main>`, `<branch>`, `<work>` and `<key>` (`qbittorrent/packages.txt` says what each is). The output of `panpak install` is not copied: the test VMs
ran in Italian, and the installs are not one of the tests. Times are CET.

The rule was measured with a prototype: commit 6c0ac32 of a local branch, never published (`ubuntu-26.04/`, `fedora-45/`). `qbittorrent/`
names its two commits in `packages.txt`; `mixed-dispatchers/` and `programs/` hold no Panpak code (libglvnd, Mesa and test programs). The pull request that adds the rule implements the same
table (the seven names, the system first, never a mix).

| Folder | What | Date | Machine |
|---|---|---|---|
| `ubuntu-26.04/` | Tests 6, 5, 1 and 2 on Ubuntu 26.04.1 LTS (kernel 7.0.0-44-generic, GNOME on Wayland, Mesa 26.0.8-1ubuntu0.3, llvmpipe, `libopengl0` and `libgles1` not installed) | 2026-12-01 | the Ubuntu test VM |
| `fedora-45/` | Tests 6 and 4 on Fedora 45 Silverblue 45.20261119.1 (kernel 7.3.4-300.fc45, GNOME on Wayland, libglvnd 1.7.0, Mesa 26.2.7, virgl) | 2026-12-01 | VM A |
| `programs/` | The programs of the tests: `t.c` (the GL test, EGL and GLX modes), `t5.c` (test 5), `vm_glvnd.py` (tests 6, 1, 2 and 5: every command and its raw output) | 2026-12-01 | |
| `qbittorrent/` | qBittorrent 5.3.0 built with main (ba3015c) and with this branch (34c08de), the same recipe: sizes, sha256, build logs | 2026-12-02 | the maintainer's computer (Linux 7.0.0-44) |
| `mixed-dispatchers/` | The dispatchers of two releases of libglvnd mixed: `glvnd-mix.sh`, `t.c` (EGL mode only) and the output | 2026-12-02 | the maintainer's computer (Linux 7.0.0-44), inside the Debian build image |

## The tests

- **Test 6, `ldconfig -p` on a default install** (addition 1a, and the members of the family that a system has):
  - Ubuntu: `ubuntu-26.04/glvnd-log.txt` lines 1-28 and `glvnd.json`;
  - Fedora: `fedora-45/glvnd-log.txt` lines 1-28 and `glvnd.json`.
  - Ubuntu has no `libOpenGL.so.0` and no `libGLESv1_CM.so.1`. Neither system has `libglapi.so.0`. Ubuntu has no `libxcb-dri2.so.0`.
- **Test 5, `dlopen("libGL.so.1")` from a program that needs only `libOpenGL.so.0`** (Ubuntu): `ubuntu-26.04/glvnd-log.txt` from line 305. All four
  loaded dispatchers come from the package's tree, the same side.
- **Test 1, EGL on Wayland with the package's dispatchers and the host's Mesa** (Ubuntu):
  - the command is `ubuntu-26.04/t-egl.cmd`;
  - the output is `t-egl.out`: the pixel is right, `glGetError=0x0`;
  - `LD_DEBUG=libs` is `t-egl.err`. The dispatchers (and `libX11`) come through the farm at lines 161-173, and `libgallium` and `libEGL_mesa.so.0` come from
    `/usr/lib/x86_64-linux-gnu` at lines 493-496;
  - `farm-t.txt`: all seven names lead to the package.
- **Test 2, GLX on Xwayland** (Ubuntu):
  - `t-glx.*` is the run without the `x11` permission: `XOpenDisplay FAILED`, so it is not a test of GLX;
  - `t-glx2.*` and `t-glx3.*` are two runs with the permission. The pixel is right, and `libgallium` and `libGLX_mesa.so.0` come from the host at
    `t-glx2.err` lines 504-507.
- **Test 4, Fedora: the system is complete, so all seven come from the system** (`fedora-45/`):
  - qBittorrent's mapped dispatchers are in `glvnd-log.txt` from line 29, and its `LD_DEBUG=libs` output is `1-wayland.stderr`;
  - the GL program in EGL and GLX: `t-egl.*` and `t-glx.*`, with `libEGL_mesa.so.0` and `libGLX_mesa.so.0` from `/lib64` (line 456 of each `.err`);
  - `farm-t.txt`: all seven names lead to `/usr/lib64`, though the package carries all seven.
- **Tests 1 and 2 with qBittorrent on Ubuntu** (`ubuntu-26.04/glvnd-log.txt` lines 29-304) did not decide anything. In 10 s qBittorrent opened no vendor
  library, and the qt6 toolkit sets `QT_QPA_PLATFORM=wayland`, so the xcb run was Wayland again. The GL program above replaced them.

## The size of a package (`qbittorrent/`)

`packages.txt`: with the family, the package of qBittorrent is 57,175,658 bytes against 56,877,088 with main, +298,570 bytes (+0.52 %), and the
build counts 89 libraries against 82: the seven dispatchers. The binaries, the commits and the conditions are in the same file; the raw output of the
builds is `build-main.log` and `build-branch.log`.

## Mixed dispatchers (`mixed-dispatchers/`)

`glvnd-mix.sh <image rootfs> <work folder>` builds the official sources of libglvnd 1.5.0 and 1.7.0 with meson inside the Debian build image of
`panpak build` (read-only, without network and without devices). The sources are the tag archives from `gitlab.freedesktop.org/glvnd/libglvnd`:
- `libglvnd-v1.5.0.tar.gz`, sha256 `8c246d573bdaabbab32874befa79c8b92b12c05d3eb4bbefbe62afa630842793`;
- `libglvnd-v1.7.0.tar.gz`, sha256 `2b6e15b06aafb4c0b6e2348124808cbd9b291c647299eaaba2e3202f51ff2f3d`.

The script then builds `t.c` against the image's headers and runs it five times in each of three cases. Every run uses Mesa 26.1.6 of the image,
surfaceless, with llvmpipe. The first line of the output gives the date, the kernel, the image (`380a6d380c455e62ad72` of the build cache) and its
Debian version (forky/sid).

| case | result (`glvnd-mix-output.txt`) |
|---|---|
| all seven of 1.7.0 | 5 of 5 exit 0, `pixel=255,0,0,255 glGetError=0x0` |
| all seven of 1.5.0 | 5 of 5 exit 0, the same output |
| `libOpenGL.so.0` of 1.5.0, the other six of 1.7.0 | 5 of 5 exit 139 (SIGSEGV) |

In the mixed case `glGetString` returns NULL (`GL_VERSION=(null)`) and the framebuffer is not complete (`fb status ok=0`). The process then dies.
The calls land in the wrong slots of `libGLdispatch`. Two earlier tries of the same day are not kept:
- the first did not give the folder of the EGL vendors, which a libglvnd built with another prefix needs, so every run failed at `eglInitialize`;
- the second had buffered output, so the lines printed before the crash were lost.

