# 0011. The glibc family is a farm entry, the package carries Wayland, and the floor is a check

- Status: accepted (2026-12-09)
- Date: 2026-12-06 (decision of the maintainer); measures of 2026-12-05 and 2026-12-06
- Pull requests: this record and the text of PANPAK-FORMAT.md (PR 1 of 5); code in PRs 2-5

The measures are on the maintainer's test machines. Each number below names its file in `docs/bench-data/0011/`. In those files the user name,
the host name and the private folders are replaced on the same line, so that the line numbers hold. The numbers come from the prototype branch
`proto-glibc-farm` of this repository (commits `f9e6961` and `2a47b5f`, from main `8df0a0d`). That branch is published so that the commits can be
checked; it is not merged and has no pull request, and PRs 2-5 write the code again. The prototype chose the glibc side by the earlier rule (the
newer glibc wins), which this record does not keep (D1, Alternatives); what that changes in the measures is said under Consequences.

## Context

**The problem.** A package built on a new image asks the system for more than an older system has. The case that started the work is Text Editor 51.0
from `bench/silverblue/recipes/text-editor`, built on `debian-14` (glibc 2.43, Wayland 1.26), started on Ubuntu 24.04 LTS (glibc 2.39, Wayland 1.22).
Today `install` refuses it with `PANPAK-E2005`.

**What is missing, measured.** A static check of the tree against the libraries of Ubuntu 24.04 (`floor/check-debian14-on-2404.txt`) looked at
132 files, 14 of them of the system. It found three things, and nothing else that the dynamic linker sees:

| system library | what is missing | asked by |
|---|---|---|
| `libc.so.6` 2.39 | `GLIBC_2.43` (`free_sized`, `free_aligned_sized`) | `libglib-2.0.so.0` |
| `libm.so.6` 2.39 | `GLIBC_2.43` (`sqrtf`, `atan2f`, `acosf`) | `libgtk-4.so.1`, `liborc-0.4.so.0` |
| `libwayland-client.so.0` 1.22.0 | `wl_fixes_interface` (Wayland 1.24 or newer) | `libgtk-4.so.1` |

The check was confirmed by hand with `readelf -V` and `nm -D` (`floor/cross-check.txt`). The libraries of Ubuntu 24.04 came from an
`ubuntu-toolbox` image with the packages of a desktop (`floor/system-setup.txt`).

**Why an older image does not help for Wayland.** GTK 4.19.4 and 4.20 ask `wayland-client >= 1.24.0` in their `meson.build`, GTK 4.18 asks
`>= 1.23.0`, and libadwaita 1.8 asks GTK 4.19.4 (`floor/upstream-meson/`). Text Editor 49 and later ask libadwaita 1.8. On a floor of
Wayland 1.22 the last possible combination is GTK 4.16 with libadwaita 1.6, which means Text Editor 47. So the cascade is short, glibc and Wayland,
but Wayland cannot stay on the system.

## Decision

**D1. The loader is an entry of the farm (form F).**
- `panpak build` copies the glibc family of the image (the loader and 16 libraries, 4 741 176 bytes for `debian-14`) into the reserved folder
  `.panpak/glibc/`.
- It rewrites the interpreter of every program, in place, to `/t/.farm/loader`. The segment keeps its length: the rest is NUL bytes.
- The farm gets the entry `loader`. It leads to the family's loader when the family wins, otherwise to the system's.
- The family wins only when the system's `libc.so.6` defines a lower `GLIBC_x.y` than the files of the package ask (`[host].glibc`, written by
  `pack`), that is where the app would not start without it. Wherever the system is enough, the system wins, also when the family is newer, and
  the process is the one of main.
- The whole family follows one side, through the farm and the cache of the resolution that exist today.
- No mount, no `ld.so.cache` of the family, no `ldconfig` in the sandbox, no `GCONV_PATH`.
- `[host].glibc_carried` says which glibc the package brings, so that `install` accepts the package on an older system. It does not choose the
  side.
- **Conversion modules (gconv).** `panpak build` rewrites, in the family's `libc.so.6`, the compiled gconv folder and the path of its cache to
  `/t/.farm/gconv`, and the farm gets the entry `gconv`, a link to the system's gconv folder. The build stops with an error that names the file
  and the path when either path is not found exactly once; a test keeps that error (PR 4). The family then uses the system's modules wherever
  they are (`checks/alma-*-gconv/`).

**D2. The package carries Wayland.**
- `panpak build` copies `libwayland-client`, `-egl`, `-cursor` and `-server` of the image into `.panpak/wayland/` (229 168 bytes).
- The package's copy wins when its `libwayland-client` exports every symbol of the system's copy and at least one more. The system wins on a tie.
- When neither contains the other, the side wins whose copy has the symbols that the files ask for; if both have them, or neither does, the system.
- `prefer_host` on a member keeps the whole family on the system.
- The whole family follows one side, so the process has one copy, which the system's Mesa uses too.

**D3. The floor is a check, not an image.** A command for the CI, `panpak floor-check` (PR 2; not in the help), resolves the undefined symbols and versions of a package against the
real libraries of a target system with the code of the start (`abi::resolve_tree` on a folder with that system's libraries), so the check and the start cannot
differ; `tools/floor/prepare.py` only prepares the target systems. It runs in the CI on a test package against Ubuntu 24.04 (PR 2), and against Debian 13 and AlmaLinux 10 as well, so that the floor of D7 is
checked on more than one system of its age. It also checks that the `GLIBC_PRIVATE` symbols that the system's gconv
modules ask of `libc.so.6` are all defined by the family's `libc.so.6` (`checks/gconv-abi/`), so that a change of that interface between versions
is seen before a package is published. The build image stays
free: `debian-14` is allowed because D1 and D2 cover what it asks above the floor, and the check shows what is still missing.

**D4. The isolated view is required for every built package.** `/t` exists only in the view (PANPAK-FORMAT.md §7.4), so a built package does not
start on layer 3 of §9.2. This holds for built packages, that is the packages whose programs name `/t/.farm/loader`. A converted package whose
programs keep their own interpreter starts without the view, as today. Where the view does not work, `install` installs the package with a warning, not a refusal; the warning says that the app
cannot start yet because it needs a permission from the system, and that `panpak doctor` tells how to give it.

**D5. `[runtime].min_runtime = 2`** for every package with at least one program whose interpreter is `/t/.farm/loader`: a runtime of level 1
does not make the entry `loader`, so such a program would not start. Today these are the packages that have `.panpak/glibc/`, because
`panpak build` always copies the family. Also, `[host]` is a critical section and a closed table. A panpak from before `glibc_carried`
(before 0386207, 2026-12-06) refuses the package, but with a manifest reading error ("unknown field `glibc_carried`"), not with
`PANPAK-E0002`: the closed table stops the reading before `[format].critical` and `min_runtime` are checked. None of those versions was
distributed. Since 15a623d (2026-12-09), a key of `[host]` that a panpak does not know and that `[format].critical` names is refused with
`PANPAK-E0002`, "update panpak".

**D6. The optional group is postponed.** The family is always in the package. Downloading it only where it wins is designed and not done.

**D7. The runtime has a floor.**
- The floor is a constant of the runtime, today glibc 2.39 (Ubuntu 24.04, Linux Mint 22): the same target system as the check of D3.
- The floor counts only where the family would be needed, that is where the system's glibc is lower than `[host].glibc`. There `install` and
  `update` accept the package only if the system's glibc is at least the floor; below it they refuse it before anything is downloaded or written,
  with `PANPAK-E2005`, as main refuses today a package whose glibc the system does not have.
- Where the system's glibc is at least `[host].glibc`, the package runs on it as in main, also below the floor.
- The floor goes up with an update of the runtime. No key of the format is added.
- Why: the static check of D3 promises only the floor. Below it nothing checks what the package asks of the other libraries of the system
  (`libdrm`, Mesa, X11), and those stay on the system: the family cannot cover them. So the family goes only where it is checked. Main refuses
  today every package that would need the family, so the floor takes nothing away: the result is never worse than main.
- The price: the glibc is a sign of the age of a system, not a proof of its other libraries. The matrix of the check in the CI (Ubuntu 24.04,
  Debian 13, AlmaLinux 10) narrows that gap; it does not close it.
- A package without the family (converted, or made by hand) is not affected.
- `prefer_host` stays allowed with the family. A library of the system that it names (`libGL`, Mesa) is built for the system's glibc and runs with
  the family's, which is newer whenever it wins: Text Editor ran with the system's Mesa 25.2.8 and the family in the Ubuntu 24.04 toolbox
  (`farm/f1/`). The refusal of `prefer_host` with a glibc included in the tree (world B) stays. A `prefer_host` that names a member of the glibc
  family is refused by `pack`, because the family is atomic.

## Alternatives that were not chosen

- **The newer glibc wins** (the rule of the prototype: the family wins when the system's glibc is older than the family's, whatever the files ask).
  - It loads the family also where the system is enough. The probe package of the checks asks `GLIBC_2.34` and carries 2.43: with that rule it ran
    on the family in the Ubuntu 24.04 and AlmaLinux 10 toolboxes (glibc 2.39), where the system's glibc runs it (`checks/probe-compare.txt`).
  - Every cost of the family is then paid without need: two glibc in the view, the gconv folder of another glibc, and the system's security
    updates of glibc that do not reach the app.
  - With the rule of D1 those costs come only where the app would not start otherwise, and everywhere else the behaviour is the one of main.
  - What the rule of D1 gives up: a fix of the newer glibc does not reach the app on a system whose glibc is enough. That is the behaviour of
    main, and the system's updates reach it.
- **The glibc family with two mounts** (the loader and an `ld.so.cache` made by the family's `ldconfig`, put over the system's in the view; prototype
  `proto-glibc-family`, 680 lines added and 22 removed).
  - It also needed a sandbox for `ldconfig`, the cleanup of `LD_LIBRARY_PATH` and `GCONV_PATH`, a check of `RUNPATH` in the signed index, and a copy
    of the gconv modules (8 079 038 bytes).
  - Measured cost per start in the toolbox: +1.3 to +1.7 ms, +1.9 to +2.4 ms with the gconv folder mounted (`two-mounts/`).
  - Form F needs none of these parts: 368 lines added, 13 removed, the same start time (D1, Consequences).
- **An old base image (the floor as the image).** Building every app on the oldest supported system means building GTK, libadwaita, GLib and about
  nine other modules from source in every recipe, and keeping them and their security fixes. Panpak would become the maintainer of a toolkit
  stack. The check (D3) keeps the useful part.
- **The glibc family in the runtime of Panpak.** One copy for all apps, but Panpak does not update itself. A central glibc that the person updates by
  hand is worse than a Flatpak runtime. Every package built on a newer image would also be refused until Panpak is updated, and the runtime would
  have to follow Wayland and every later member: it would become a full runtime.
- **Cutting the distributions at the build image** (no support below the build image: today's `PANPAK-E2005`; D7 cuts at the floor instead). Ubuntu 24.04 LTS has standard security maintenance until May 2029 (<https://ubuntu.com/about/release-cycle>, read on 2026-12-06). Refusing it fails Gate 1 for apps that Flatpak runs there.
- **The optional group now** (download the family only where it wins, into a shared store folder). It saves about 2 MB per app and costs 390 to 580
  lines: a new store folder, `gc`, `repair`, the rotating check, and a new start error when the system goes back to an older glibc. Postponed until
  packages are many, or a family is heavier (`optional-group.md`).

## Consequences

**Measured with the prototype** (`docs/bench-data/0011/`):
- **Size:** Text Editor grows from 51 162 561 to 53 329 828 bytes (+4.2 %) (`farm/sizes.txt`).
- **Fedora 45 (glibc 2.44, Wayland 1.26):**
  - the system wins both families;
  - the libraries in the process are the same as with main;
  - bubblewrap gets 136 arguments in both cases, with no mount added (`farm/f2/`);
  - the start to the first frame takes a median of 447.8 ms with main and 450.1 ms with the prototype (n = 10, alternated, load under 0.5; standard
    deviation 6.8 and 7.9 ms), the same within the noise (`farm/startup.jsonl`, `farm/startup-summary.txt`).
- **Ubuntu 24.04 toolbox:**
  - Text Editor 51 starts with the family's loader, `libc` and `libm`, Wayland 1.26 of the package and the system's Mesa 25.2.8;
  - the process has one copy of each;
  - `/bin/sh` in the same view keeps glibc 2.39 (`farm/f1/`).
- **EGL on Wayland:** a client got 5 of 5 starts with the system's 1.22, with the package's four libraries, and with three (without `-server`).
  `libwayland-server` was never loaded (`farm/w/`).
- **Seccomp and Landlock:** the same 51 checks give the same result as main on Fedora: with the family winning (Ubuntu 24.04 and AlmaLinux 10
  toolboxes), with the system winning, and with main on those systems (`checks/probe-compare.txt`). Text Editor in the Ubuntu 24.04 toolbox, with
  the family's loader and `libc` mapped, has the same `NoNewPrivs`, `Seccomp`, filters and capabilities as with main on Fedora
  (`checks/*/te-status.txt`).
- **What the rule of D1 changes in these measures.** Text Editor asks `GLIBC_2.43` (`[host].glibc = "2.43"`, the same as `glibc_carried`), so
  both rules choose the same side on every system measured: the system on Fedora 45 (2.44), the family on Ubuntu 24.04 and AlmaLinux 10 (2.39).
  The size, F1, F2, the start times and W hold as they are; W does not depend on the glibc rule. The probe package asks `GLIBC_2.34`: with
  the rule of D1 it runs on the system's glibc in the two toolboxes, so its runs with the family are a forced case. They still show the sandbox
  with the family loaded, which is the state the rule of D1 makes for Text Editor there.

**Harder, or a known limit:**
- **The view is required** (D4). On a stock Ubuntu 24.04 with a per-user install the view does not start: the user namespaces are restricted and
  there is no AppArmor profile for bubblewrap. A built package then does not start there, which is exactly where the family is meant to help. The
  system package of Panpak with its AppArmor profile is needed.
- **Two glibc in the view when the family wins.**
  - Each process is consistent, but a program of the system cannot load a native module of the tree.
  - A program of the tree started with an empty `LD_LIBRARY_PATH` stops at once.
- **Conversion modules (gconv).**
  - The family looks for them in the folder compiled into its `libc.so.6` (`/usr/lib/x86_64-linux-gnu/gconv`).
  - On Debian and Ubuntu it finds the system's modules, and the conversions work.
  - On AlmaLinux 10 (modules in `/usr/lib64/gconv`) it finds none, so ISO-8859-1, SHIFT_JIS and EUC-KR fail where the system's programs convert
    them (`checks/alma-*`).
  - A farm entry `gconv`, with that path rewritten at build, made the conversions work there, as the system converts (`checks/alma-*-gconv/`;
    measured outside the view, with the probe's conversions: D1). The rewrite in the view is tested in PR 4.
  - Modules of glibc 2.39 with the family's 2.43 ask one private symbol, `__gconv_transliterate`, which 2.43 defines, and `gconv.h` is the same.
    The risk is low but not nil (`checks/gconv-abi/`).
- **Security.**
  - Where the family wins, the system's security updates of glibc do not reach the app. The fix comes when the author builds again, and the app's
    update brings it.
  - The same holds for Wayland: where the package's copy wins, the system's security updates of `libwayland` do not reach the app, and the fix
    comes with the author's new build. The risk is lower, because `libwayland` talks to the compositor, which is trusted.
  - THREAT-MODEL.md must say both (PR 4).
- **Not measured:** NVIDIA's own driver, aarch64, a system older than glibc 2.39, a system without glibc (musl).
- **Measured in PR 4:**
  - the start time where the family wins: in the Ubuntu 24.04 toolbox, the same program built on `debian-13` (the system's glibc) and on
    `debian-14` (the family); the family may add at most 2 ms;
  - a package that the system's glibc is enough for while it carries a newer family: a package built on `debian-13`, glibc 2.41, in the Ubuntu
    24.04 toolbox, which must run on the system's glibc.
- **Later:** the optional group (D6). The translations of GTK apps, which stayed in English because gettext looks in `/usr/share/locale`,
  were a separate defect: the build now points them at the tree (PANPAK-FORMAT.md §7.4, "The translations of a built package").

## Sources

- PANPAK-FORMAT.md §3.1.11 (`glibc_carried`), §6.1 (`min_runtime` 2), §7 (list 1a, the entry `loader`, the cache), §7.4 (the interpreter, the
  required view), §7.7 (the families, the floor), §9.2 (layer 3).
- `docs/bench-data/0011/`:
  - `floor/`: the static check against Ubuntu 24.04, the check by hand, the setup and the `meson.build` files read;
  - `two-mounts/`: the costs of the earlier design;
  - `farm/`: F1, F2, W, the start times and the sizes;
  - `checks/`: seccomp and Landlock, gconv on AlmaLinux 10, the private symbols;
  - `optional-group.md`: the design that is postponed.
- Decisions 0004 (the frozen format: `glibc_carried` is a key of a critical section, `min_runtime` a runtime level, so no change of generation).
