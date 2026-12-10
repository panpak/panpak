# The sandbox helper on Ubuntu 24.04 and 26.04 (2026-12-09 and 2026-12-10)

Raw data of decision record 0010, section "Decision of 2026-12-10: the sandbox helper". Copied from the maintainer's results folder. Each file
keeps its lines: the user name and the host name of the test VMs are replaced on the same line (`/home/user`, `test-vm`), and the title of a
new Chrome window, shown in the language of the VM, is written in English ("Untitled - Google Chrome"). The SHA-256 sums written inside some
files are those of the files before these replacements. Times are those of the host clock (CET).

Other lines of the VMs stay in Italian, the language of their desktop, as the programs printed them: "Avviso da" (a warning of
`apparmor_parser`, `door-ampersand-targets/*-F9-boot.txt:17`), "Stato: ACTIVE" (`*-F9-after-boot.txt:1`), "impossibile leggere ... File o
directory non esistente" ("cannot read ... No such file or directory", `state/2604-state1-panpak.txt:1`), "Apri file" (the title of the file
chooser, "Open file", `*-F3-use-summary.txt:5`), "Funzione non implementata" and "Operazione non permessa" (`ENOSYS` and `EPERM` as `strace`
prints them, `door-ampersand-targets/2404-F7.txt:19-35`), the title of a page of gnu.org in Italian (`*-F3-use-summary.txt:2`), and three lines of `machine/2404-system.txt`: the message of `sudo` that a password is
required (line 31), "gruppi" ("groups", line 35) and the month "set" (September, line 37).

Until 2026-12-10 the sandbox helper was called "the door": the program `door`, the file and profile `panpak-door`. The texts of the profiles
are the same apart from the name (`tools/panpak-door-full` and `tools/panpak-sandbox-helper` differ only in the name; the maintainer asked
to repeat only the parser check, F1, after the change of name). Some folders and files had Italian names in the results folder; the raw
output names them so:

| Name in the raw output | Name here |
|---|---|
| `porta/` | `door-ampersand-targets/` |
| `porta-intera/` | `door-whole-labels/` |
| `blocco.c`, `bin/blocco` | `tools/calls.c` |
| `chiave2.py` | `tools/chrome_starts.py` |
| `porta.sh` | `tools/steps.sh` |
| `profilo-door.sh` | `tools/load-profile.sh` |
| `*-negativi2.txt` | `mount/*-negative.txt` |
| `Bfix-3-capacita.txt` | `mount/Bfix-3-capabilities.txt` |
| `out-stato1-panpak.txt`, `diecibis/2604-1-stato1.txt` | `state/2404-state1-panpak.txt`, `state/2604-state1-panpak.txt` |
| `out-stato3-flatpak.txt` | `state/2404-state3-flatpak.txt` |

The outputs also name files that are not copied: the source of the namespace probe of the state 1 runs, `preload.so` of F8, `f10-inner.sh`,
the profile variants `panpak-door-ptrace-allow` and `panpak-door-ptrace-none` (the `sys_ptrace` check: one line changed), and the earlier
scripts of 2026-12-09. Notes in the copied tools that say "local, not in the repository" or "never published" were true of the results folder.

**Builds.** Prototype of the local branch `proto/door-1012`, never pushed or published: **1783526** (the door) for every run of `door-ampersand-targets/` and
`door-whole-labels/`, and **8191a38** (the same code with the new name, `panpak-core/src/view.rs` only) for `helper-f1/`, which runs only the
parser. Release builds with musl, 8 jobs; not the reproducible build. The sandbox helper of the runs is the C program `tools/door.c`
(static, musl through zig); `tools/sandbox-helper.c` is the same program with the new name in its messages, not run on the VMs. The product
will be written in Rust (decision 0010).

**Machines.** VM "24.04": Ubuntu 24.04.5, AppArmor parser 4.0.1, bubblewrap 0.9.0 (`machine/2404-system.txt`, written on the snapshot
`base-pulita-profilo` of the VM, which has no `sudo` without a password; the door runs used `base-pulita-profilo-sudo`, the same system
with `sudo` without a password, whose packages were not listed again; F1 there shows the same parser, 4.0.1). VM "26.04": Ubuntu 26.04.1, parser 5.0.2, bubblewrap 0.11.1 (`machine/2604-system.txt`). Kernel 7.0.0-44-generic on
both (the same files). On both, Ubuntu's own profile for `/usr/bin/bwrap` (`bwrap-userns-restrict`) is loaded: 26.04 ships it turned on; on
24.04 the snapshot of the VM has it turned on by hand, as `docs/REQUIREMENTS.md` asks for the view (`door-ampersand-targets/2404-F6.txt:2`:
`bwrap//&unpriv_bwrap`). So "state 1" below is not Ubuntu 24.04 as shipped: there the view itself does not work. Google Chrome 159.0.8154.58 (the `.deb` of Google) in a Panpak package made from it; the
same Chrome from Flathub (`com.google.Chrome`) for the comparison. Every run starts from a clean snapshot of the VM and ends with a revert to it.

| Folder | What | Date |
|---|---|---|
| `mount/` | The new mount API under a private copy of bubblewrap in a profile with `sys_admin` (`2404-*`: 24.04; `2604-*`: 26.04), the `deny mount` defect of parser 4.0.1 (`B-8`, `B-9`, `B-10`), and Chrome without `sys_chroot` or without any capability (`Bfix-3-capabilities.txt`) | 2026-12-09 |
| `state/` | Chrome with Ubuntu's profile for bubblewrap (`bwrap-userns-restrict`) and without the sandbox helper (state 1): Panpak (`2404-state1-panpak.txt`, `2604-state1-panpak.txt`) and Flatpak (`2404-state3-flatpak.txt`) | 2026-12-09 |
| `door-ampersand-targets/` | The door with the profiles of the maintainer (targets that begin with `&`): F1 to F11 and the `sys_ptrace` check | night of 2026-12-09 to 10 |
| `door-whole-labels/` | The same with whole labels in every rule that changes the profile (the decision): F1, F2, F3, F5 | 2026-12-10, 05:34-05:41 |
| `helper-f1/` | The file with the new name: F1 only | 2026-12-10, before 05:58 |
| `machine/` | The system facts of the two VMs: Ubuntu release, kernel, package versions, sysctl values | |
| `tools/` | The programs, scripts and profile files of the runs (below); they keep, inside, the names they ran with | |

**The checks.**
- F1: `apparmor_parser -Q -K --warn=all` on the profile file.
- F2: the labels and the state (`NoNewPrivs`, seccomp filters, `CapEff`) of bubblewrap and of a child, read from the host.
- F3: Chrome started 10 times by Panpak through the door (`chrome://sandbox`, the namespaces and filters of every page, the AppArmor log), and
  one real use (10 pages, a download, the file chooser, a PDF, close and open again).
- F4: `tools/calls.c` in the view: the eight calls of the new mount API and the same numbers with the x32 bit, two calls through `int 0x80`,
  then `mount`, `umount`, `pivot_root` and `ip link add`.
- F5: a program bound over `/usr/bin/bwrap` inside the view: its label and its capabilities.
- F6: `/usr/bin/bwrap` run directly, and the Chrome of Flatpak, with the profiles loaded.
- F7: Chrome under `strace`: does it call any of the eight calls?
- F8: `LD_PRELOAD` given to the door.
- F9: reload and replacement of the profiles with Chrome open, removal (`apparmor_parser -R`), reboot.
- F10: bubblewrap main (`10041dc`, 0.13.2 in development) under the door, built as it comes and with `-Dassume_kernel=6.8.0`.
- F11: the sysctl values of the restriction.

**Results** (`door-ampersand-targets/` with the `&` targets; `door-whole-labels/` with whole labels):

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
| F9 | reload and replacement with Chrome open: it goes on; profiles removed: as in state 1 (Chrome stops, the SUID error); the reload with the same text is a no-op of the kernel ("same as current profile, skipping"), the replacement with another text is real (`*-F9-replace.txt`); after a reboot the profiles are loaded before the session | the same |
| F10 | as it comes: the view is built (`mount_setattr` gives `ENOSYS`, then `mount(2)`); with `-Dassume_kernel=6.8.0`: fails (`mount_setattr() failed at "/newroot": Function not implemented`) | the same |
| `deny capability sys_ptrace` | refused, with no line (without the rule: refused with a DENIED line; with `allow`: succeeds) | the same |

Labels are printed in alphabetical order: `panpak-bwrap//&panpak-door` is the stack `panpak-door//&panpak-bwrap` of the rule.

**The mount runs (`mount/`, 2026-12-09).** A shell started by a private copy of bubblewrap in the profile `panpak-bwrap` (all
capabilities) whose children run in `panpak-inner` with `sys_admin` and `sys_chroot`, then `unshare -Urm`:
- with the profile as first written (`tools/B-panpak-bwrap`, three rules `audit deny mount`, `umount`, `pivot_root`), every mount succeeds
  on 24.04, with no log line (`2404-1-B-as-given-negative.txt`; on 26.04 the same rule refuses, `2604-5-B-as-given.txt`);
- the cause, on parser 4.0.1: a profile with an explicit `deny mount` rule lets every mount through, even for root; the same profile with no
  mount rule refuses them (`B-9-mounttest.txt`, `B-10-mounttest2.txt`, profiles `tools/panpak-mounttest`, `-none`, `-fstype`); a profile
  with one more unrelated `allow mount` rule compiles to the same bytes (`B-8-parser-mount.txt`);
- with the rules removed (`tools/B-fix2-panpak-bwrap`), AppArmor refuses `mount(2)`, `move_mount` and `pivot_root`, but `fsopen`, `fsconfig`
  and `fsmount` make a new file system, `open_tree` copies a tree, and `mount_setattr` changes the read-only flag and the propagation of a
  mount (`2404-2-Bfix2-negative.txt`, `2404-3-setattr.txt`, `2604-3-*`, `2604-4-*`): AppArmor does not mediate these calls. This is why the
  sandbox helper exists. `2404-4-overlay.txt`: `fsconfig(CREATE)` of an overlay fails on file permissions, which does not show that overlay
  is closed.

**Tools.**
- `door.c`: `prctl(PR_SET_NO_NEW_PRIVS)`; a fixed seccomp filter (another architecture: `EPERM`; 428 to 433, 442 and 467, and the same
  numbers with the x32 bit: `ENOSYS`; everything else allowed; 22 BPF instructions); then `execve("/usr/bin/bwrap", argv, envp)`. Each failed
  step: a message and exit 1.
- `sandbox-helper.c`: the same, with the new name.
- `calls.c` (F4, F5), `mnt2.c` (the mount runs), `steps.sh` (the steps), `load-profile.sh` (loads a profile file), `chrome_starts.py` (starts
  Chrome N times and reads the state of every process).
- `panpak-door`: the profiles of the maintainer with `&` targets. `panpak-door-full`: whole labels. `panpak-sandbox-helper`: whole labels and
  the new name; this is the text of the decision.
