# The sandbox helper on Ubuntu 24.04 and 26.04 (2026-12-09 and 2026-12-10)

Raw data of decision record 0010, section "Decision of 2026-12-10: the sandbox helper". Copied from the maintainer's results folder. Each file
keeps its lines: the user name, the host name of the test VMs and the private work folders are replaced on the same line (`/home/user`,
`test-vm`, `<results>`), and the title of a new Chrome window, shown in the language of the VM, is written in English ("Untitled - Google
Chrome"). The SHA-256 sums written inside some files are those of the files before these replacements. Times are those of the host clock (CET).

Until 2026-12-10 the sandbox helper was called "the door": the program `door`, the file and profile `panpak-door`, the folder `porta/` (the
Italian word). The texts of the profiles are the same apart from the name (`tools/panpak-door-full` and `tools/panpak-sandbox-helper`
differ only in the name; the maintainer asked to repeat only the parser check, F1, after the change of name).

**Builds.** Prototype of the local branch `proto/door-1012`, never pushed or published: **1783526** (the door) for every run of `porta/` and
`porta-intera/`, and **8191a38** (the same code with the new name, `panpak-core/src/view.rs` only) for `helper-f1/`, which runs only the
parser. Release builds with musl, 8 jobs; not the reproducible build. The sandbox helper of the runs is the C program `tools/door.c`
(static, musl through zig); `tools/sandbox-helper.c` is the same program with the new name in its messages, not run on the VMs. The product
will be written in Rust (decision 0010).

**Machines.** VM "24.04": Ubuntu 24.04, AppArmor parser 4.0.1, bubblewrap 0.9.0. VM "26.04": Ubuntu 26.04.1, parser 5.0.2, bubblewrap 0.11.1.
Kernel 7.0.0-44-generic on both (`porta/*-F11.txt`). Google Chrome 159.0.8154.58 (the `.deb` of Google) in a Panpak package made from it; the
same Chrome from Flathub (`com.google.Chrome`) for the comparison. Every run starts from a clean snapshot of the VM and ends with a revert to it.

| Folder | What | Date |
|---|---|---|
| `mount/` | The new mount API under a private copy of bubblewrap in a profile with `sys_admin` (`2404-*`: 24.04; `2604-*`: 26.04), the `deny mount` defect of parser 4.0.1 (`B-8`, `B-9`, `B-10`), and Chrome without `sys_chroot` or without any capability (`Bfix-3-capacita.txt`) | 2026-12-09 |
| `state/` | Chrome as Ubuntu ships the system (`bwrap-userns-restrict`): Panpak (`out-stato1-panpak.txt`, `2604-1-stato1.txt`) and Flatpak (`out-stato3-flatpak.txt`) | 2026-12-09 |
| `porta/` | The door with the profiles of the maintainer (targets that begin with `&`): F1 to F11 and the `sys_ptrace` check | night of 2026-12-09 to 10 |
| `porta-intera/` | The same with whole labels in every rule that changes the profile (the decision): F1, F2, F3, F5 | 2026-12-10, 05:34-05:41 |
| `helper-f1/` | The file with the new name: F1 only | 2026-12-10, before 05:58 |
| `tools/` | The programs, scripts and profile files of the runs (below) | |

**The checks.**
- F1: `apparmor_parser -Q -K --warn=all` on the profile file.
- F2: the labels and the state (`NoNewPrivs`, seccomp filters, `CapEff`) of bubblewrap and of a child, read from the host.
- F3: Chrome started 10 times by Panpak through the door (`chrome://sandbox`, the namespaces and filters of every page, the AppArmor log), and
  one real use (10 pages, a download, the file chooser, a PDF, close and open again).
- F4: `tools/blocco.c` in the view: the eight calls of the new mount API and the same numbers with the x32 bit, two calls through `int 0x80`,
  then `mount`, `umount`, `pivot_root` and `ip link add`.
- F5: a program bound over `/usr/bin/bwrap` inside the view: its label and its capabilities.
- F6: `/usr/bin/bwrap` run directly, and the Chrome of Flatpak, with the profiles loaded.
- F7: Chrome under `strace`: does it call any of the eight calls?
- F8: `LD_PRELOAD` given to the door.
- F9: reload and replacement of the profiles with Chrome open, removal (`apparmor_parser -R`), reboot.
- F10: bubblewrap main (`10041dc`, 0.13.2 in development) under the door, built as it comes and with `-Dassume_kernel=6.8.0`.
- F11: the sysctl values of the restriction.

**Results** (`porta/` with the `&` targets; `porta-intera/` with whole labels):

| Check | 24.04 | 26.04 |
|---|---|---|
| F11 `restrict_unprivileged_userns` / `_unconfined` | 1 / 0 | 1 / 1 |
| F1 (three files: `&` targets, whole labels, new name) | exit 0, only "io_uring rules not enforced" | the same |
| F2 bubblewrap / child, whole labels | `panpak-bwrap//&panpak-door` / `panpak-bwrap//&panpak-door//&panpak-inner (enforce)`; `NoNewPrivs` 1, 1 filter, `CapEff` 0 | the same |
| F3 Chrome, 10 starts, whole labels | 10/10 "adequately sandboxed", 11 pages with their own user, PID and network namespaces, filters 2 (browser) and 2-3 (pages), 0 DENIED | the same |
| F3 real use (`&` targets) | everything works, 0 DENIED | the same |
| F4 the eight calls and their x32 numbers | 16/16 `ENOSYS`; `int 0x80`: `EPERM` | the same |
| F4 `mount`, `umount`, `pivot_root`, `ip link add` | refused by AppArmor, with DENIED lines | the same |
| F5 with `&` targets | `bwrap//&panpak-bwrap//&panpak-door//&panpak-inner`: Ubuntu's profile `bwrap` joins the stack (an intersection: no right more) | the same |
| F5 with whole labels | `panpak-bwrap//&panpak-door//&panpak-inner`; only `sys_chroot` and `sys_admin` succeed; `net_admin`, `dac_*` refused with DENIED; `sys_ptrace` refused with no line | the same |
| F6 | `/usr/bin/bwrap` direct: child `bwrap//&unpriv_bwrap`; Chrome of Flatpak works ("adequately sandboxed", SUID layer) | the same |
| F7 | none of the eight calls (the whole trace on 24.04: 0 of 359,843 lines) | none (by name: 0 of 82) |
| F8 | the library is not loaded in bubblewrap nor in the child; the variable is removed | the same |
| F9 | reload and replacement with Chrome open: it goes on; profiles removed: as Ubuntu ships it (Chrome stops, the SUID error); after a reboot the profiles are loaded before the session | the same |
| F10 | as it comes: the view is built (`mount_setattr` gives `ENOSYS`, then `mount(2)`); with `-Dassume_kernel=6.8.0`: fails (`mount_setattr() failed at "/newroot": Function not implemented`) | the same |
| `deny capability sys_ptrace` | refused, with no line (without the rule: refused with a DENIED line; with `allow`: succeeds) | the same |

Labels are printed in alphabetical order: `panpak-bwrap//&panpak-door` is the stack `panpak-door//&panpak-bwrap` of the rule.

**The mount runs (`mount/`, 2026-12-09).** A shell started by a private copy of bubblewrap in the profile `panpak-bwrap` (all
capabilities) whose children run in `panpak-inner` with `sys_admin` and `sys_chroot`, then `unshare -Urm`:
- with the profile as first written (`tools/B-panpak-bwrap`, three rules `audit deny mount`, `umount`, `pivot_root`), every mount succeeds
  on 24.04, with no log line (`2404-1-B-as-given-negativi2.txt`; on 26.04 the same rule refuses, `2604-5-B-as-given.txt`);
- the cause, on parser 4.0.1: a profile with an explicit `deny mount` rule lets every mount through, even for root; the same profile with no
  mount rule refuses them (`B-9-mounttest.txt`, `B-10-mounttest2.txt`, profiles `tools/panpak-mounttest`, `-none`, `-fstype`); a profile
  with one more unrelated `allow mount` rule compiles to the same bytes (`B-8-parser-mount.txt`);
- with the rules removed (`tools/B-fix2-panpak-bwrap`), AppArmor refuses `mount(2)`, `move_mount` and `pivot_root`, but `fsopen`, `fsconfig`
  and `fsmount` make a new file system, `open_tree` copies a tree, and `mount_setattr` changes the read-only flag and the propagation of a
  mount (`2404-2-Bfix2-negativi2.txt`, `2404-3-setattr.txt`, `2604-3-*`, `2604-4-*`): AppArmor does not mediate these calls. This is why the
  sandbox helper exists. `2404-4-overlay.txt`: `fsconfig(CREATE)` of an overlay fails on file permissions, which does not show that overlay
  is closed.

**Tools.**
- `door.c`: `prctl(PR_SET_NO_NEW_PRIVS)`; a fixed seccomp filter (another architecture: `EPERM`; 428 to 433, 442 and 467, and the same
  numbers with the x32 bit: `ENOSYS`; everything else allowed; 22 BPF instructions); then `execve("/usr/bin/bwrap", argv, envp)`. Each failed
  step: a message and exit 1.
- `sandbox-helper.c`: the same, with the new name.
- `blocco.c` (F4, F5), `mnt2.c` (the mount runs), `porta.sh` (the steps), `profilo-door.sh` (loads a profile file), `chiave2.py` (starts
  Chrome N times and reads the state of every process).
- `panpak-door`: the profiles of the maintainer with `&` targets. `panpak-door-full`: whole labels. `panpak-sandbox-helper`: whole labels and
  the new name; this is the text of the decision.
