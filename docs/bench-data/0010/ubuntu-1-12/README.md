# Ubuntu 26.04: the tests of 1/12 for P-bis against B+R (VM ubuntu-panpak-2604)

**Build: branch d7-scope-back, commit ee8efe4** (allowed by the owner: "il binario di main (o ee8efe4)"), local release build made before the VM was
started: panpak `10401105...`, stub `82307d78...` (`results/d7-1-12/build-hashes-evening.txt`; the same hashes on the VM). No change to Panpak's code.

- VM `ubuntu-panpak-2604`: disk chain checked (one qcow2 disk, no backingStore, snapshot `base-pulita` on the same file), reverted to `base-pulita`, started.
  Ubuntu 26.04.1 LTS, kernel 7.0.0-44-generic, bubblewrap 0.11.1, AppArmor restriction of user namespaces on
  (`kernel.apparmor_restrict_unprivileged_userns = 1`), LSMs `lockdown,capability,landlock,yama,apparmor,bpf,ima,evm`; GNOME session with automatic login.
  `panpak doctor` (build above): isolated view OK (bubblewrap 0.11.1), Landlock V8, seccomp filter OK, user namespaces OK.
- Host idle while the VM was on (no build, no ci-local). VM A off all the time. Times are the VM's (CET).
- Sources of the tests: `designs/piani-26-11/ubuntu-pbis-confronto.md` §7 (b0) and `designs/piani-26-11/ubuntu-p-disegno.md` §3.3 (U2); the owner's
  message of 1/12 for tests 1, 3 and 4. Scripts in this folder; raw outputs in `vm/`.
- The packages of the series (qBittorrent, Kdenlive of 2026-11-21) refused to install on this machine (`libOpenGL.so.0 missing on the host and not included in
  the tree`), the Text Editor of the series crashed at start and GIMP of the series failed with `exec failed: No such file or directory`; not studied (not
  the subject). For b0 a minimal app was packed and installed on the VM itself (`waitapp/`: `bin/wait` = `exec sleep 600`, id `org.panpaktest.Wait`,
  a test key made there).

## Test 1 (decisive): Chromium from Flathub, the namespaces of its renderers

**Done.** `org.chromium.Chromium` 158.0.8127.88 (commit `67b8b135...`, runtime `org.freedesktop.Platform/x86_64/25.08`) installed in the user
installation (186.1 MB download, 483 MB installed as listed by Flathub). Started with `flatpak run` in the graphical session with one `data:` page;
after 15 s, for every new process: `/proc/<pid>/ns/{pid,net,user}`, `/proc/<pid>/attr/current`, `NSpid`, `Seccomp`, `Seccomp_filters` of status, the chain
of parents (`t1_flatpak_ns.py`, raw `vm/t1.json`). The process types were read from the command line afterwards (the script's first parse of `--type=`
missed them because Chromium rewrites its command line; the raw rows have the command line). Then `chrome://sandbox` through the debugging port
(`t1b_chrome_sandbox.py`, the function `cdp_text` of `designs/e0/e0.py`; raw `vm/t1-chrome-sandbox.txt`). n = 1 start each.

**Result** (`vm/t1.json`):

| process | PID namespace | network namespace | AppArmor | NSpid | Seccomp / filters |
|---|---|---|---|---|---|
| browser (7060) | 4026532677 | 4026531833 (the host's) | `bwrap//&unpriv_bwrap (enforce)` | 2 levels | 2 / 1 |
| zygote of the browser sandbox (7104) | 4026532677 | 4026531833 | same | 2 | 2 / 1 |
| GPU process, a utility (7172, 7174) | 4026532677 | 4026531833 | same | 2 | 2 / 1 |
| zygote in the second bwrap (7129) | **4026532682** | 4026531833 | same | 3 | 2 / 1 |
| renderers (7213, 7230, 7264, 7292, 7362) and a utility (7179) | **4026532682** | **4026531833** | same | **3** | **2 / 2** |

- The renderers have **a PID namespace of their own** (different from the browser's), nested in the browser's (`NSpid` has 3 levels: host, the app's
  sandbox, the second one).
- The renderers have **no network namespace of their own**: the same inode as the browser and as the host's processes (4026531833). Chromium from
  Flathub has the network permission.
- The renderers have **2 seccomp filters** (Flatpak's and Chromium's own); the browser and the other processes of the first sandbox 1.
- **How the bwraps nest:** the app runs in one `bwrap` (label `bwrap (enforce)`), and the second zygote with the renderers in a second `bwrap` (7128, whose
  parents are the first bwraps); that second sandbox is set up from outside by a `bwrap` started by `flatpak-portal` (7106, parent `flatpak-portal`).
  The processes of Chromium carry the label `bwrap//&unpriv_bwrap (enforce)`; the bwraps themselves `bwrap (enforce)`.
- `chrome://sandbox` says: Layer 1 **Flatpak**, PID namespaces Yes, **Network namespaces Yes**, Seccomp-BPF Yes, TSYNC Yes, Yama (broker and non-broker)
  Yes, "You are adequately sandboxed." This "Network namespaces Yes" does not match the inodes measured above (same network namespace as the host);
  the two facts are written side by side, not explained.

**For P-bis against B+R:** what Flatpak does on this Ubuntu is the shape of P-bis (a second bwrap set up from outside the app's sandbox, with the
renderers in a PID namespace of their own and two filters), and it works with the AppArmor restriction on. It does not give the renderers a network
namespace of their own here. B+R gives the renderers neither (by its definition).

## Test 2: b0, the second bwrap nested in the namespaces of the Panpak view, with no code

**Done** as written in `ubuntu-pbis-confronto.md` §7 (`b0_nested_bwrap.py`, raw `vm/b0.json`): with the waiting app open in the view (P = its `sleep`,
`NSpid` 2 levels, label `bwrap//&unpriv_bwrap (enforce)`, `CapEff` 0), 10 runs of
`bwrap --userns <fd of /proc/P/ns/user> --pidns <fd of /proc/P/ns/pid> --unshare-pid --unshare-net --die-with-parent --ro-bind / / --proc /proc --dev /dev -- sh -c '<state>'`
from a terminal (the descriptors passed with their own numbers, the same as `3<` and `4<` of the plan).

**Result: 0 of 10.** Every run: `bwrap: Setting pidns failed: Operation not permitted` (rc 1 in all 10, 3.2-7.0 ms). The kernel log since the start was readable and
has **0 `DENIED` lines** and no AppArmor line. So none of the other criteria could be read.

One variant to see where it stops (not part of b0; raw in this README, run by hand): the same bwrap with `--userns` only, and with `--userns` plus
`--unshare-pid` (a new PID namespace, not the view's): both rc 0, label `bwrap//&unpriv_bwrap (enforce)`, `CapEff` 0, `NoNewPrivs` 1, uid 1000. So joining
the **user** namespace of the view works; joining its **PID** namespace (`--pidns`) is what is refused.

Limit of the check: the "only `lo`" criterion was read from `ls /sys/class/net`, which shows the host's `/sys` (bound read-only), not the network
namespace; it must be read from `/proc/net/dev` inside. It does not change this result (the runs stopped before).

**For P-bis against B+R:** b0, as written, does not pass on this machine: a process outside the view, unprivileged, cannot join the view's PID namespace
with bwrap. P-bis as described ("lo stub esterno con --userns FD --pidns FD") would meet the same refusal unless it is done another way; Flatpak's
second sandbox (test 1) is set up by `flatpak-portal`, outside the app, and works. Why the refusal (capabilities in the owning user namespace, AppArmor's
`unpriv_bwrap`, or the order of the joins) was not studied.

## Test 3: newuidmap, for U2 (informative)

**Done** (`vm/t3-u2.txt`): `command -v newuidmap newgidmap` gives nothing (rc 1); the package `uidmap` is **not installed**; the user has the lines
`user:100000:65536` in `/etc/subuid` and `/etc/subgid`. A process without a profile can `unshare(CLONE_NEWUSER)`, but writing its maps fails
(`Permission denied` already on `/proc/self/setgroups`). `bwrap --unshare-user --uid 0` works with one user only (`0 1000 1`). A namespace with two users
could not be made, so `bwrap --userns` on it was not tried and no cost was measured (the owner's rule: the cost only if the first two answers are yes).

**For P-bis against B+R:** U2 needs `newuidmap`, which a fresh Ubuntu 26.04 Desktop does not have (the subordinate ids are there).

## Test 4: Landlock, a signal to a sibling in another domain

**Done** (`t4_landlock_signal.py`, raw `vm/t4.json`): kernel 7.0.0-44, **Landlock ABI 8**, signal scoping available. A sender in a domain with
`scoped = LANDLOCK_SCOPE_SIGNAL`: `kill(sibling, 0)` and `kill(sibling, SIGUSR1)` give **EPERM**, both to a sibling with no domain and to a sibling in
another scoped domain; neither got the signal. Control: a sender in a domain that handles one file right and no scope: `ok`, and the sibling got it.
n = 1 run.

**For P-bis against B+R:** on this kernel a process of the app in a scoped domain cannot signal a process outside its domain, siblings included.

## Left on the VM (gone at the next revert to base-pulita)
`~/panpak-bench/ubuntu-1-12` (648 MB: binaries, the packages tried, `waitapp/`, the scripts, outputs), Panpak's store with the Text Editor, GIMP and
the waiting app, Chromium from Flathub with its runtime (user installation), `~/.var/app` (9.5 MB). No process left. VM off.

## Raw output of the variant of test 2 (run by hand, P = the `sleep` of the waiting app, pid 4752)
```
userns only:                     rc 0  label=bwrap//&unpriv_bwrap (enforce)  Uid 1000  NSpid 4803  CapEff 0000000000000000  NoNewPrivs 1
userns + unshare-pid (new pidns): rc 0  label=bwrap//&unpriv_bwrap (enforce)  Uid 1000  NSpid 4     CapEff 0000000000000000  NoNewPrivs 1
```

# Afternoon (2026-12-01, 14:05-14:22)

**Build: branch d7-scope-back, commit ee8efe4** (panpak `10401105...`, stub `82307d78...`), the same as the morning. qBittorrent rebuilt from its
recipe with that build (below). VM `ubuntu-panpak-2604` reverted to `base-pulita` after the chain check (one qcow2 disk, no backingStore); off
during the build; VM A off all the time; no snapshot made or removed. Raw files of this part: `vm-pm/`.

## 1. qBittorrent rebuilt on the host (VM off)
`panpak build bench/silverblue/recipes/qbittorrent` with the ee8efe4 binaries, isolated HOME, the build cache of the earlier builds
(`<results>/source/cache`), a new test key: 7 min 09 s, peak 1.6 GB, rc 0; package 56,876,226 bytes, sha256 `90206b05...`
(`<results>/ubuntu-qb-1-12/build.log`).

## A. b0: why the kernel refused (decisive)

**Done** (`a_nsowner.py`; raw `vm-pm/a-panpak.json`, `vm-pm/a-nspid-outside.txt`, `vm-pm/a-flatpak.json`, `vm-pm/a-flatpak-second.txt`). With the waiting
app open (P = its `sleep`), `ioctl(NS_GET_USERNS)` on `/proc/P/ns/pid` and `ioctl(NS_GET_PARENT)` up the chain.

**Panpak's view:**
- P is in user namespace **4026532843**; its chain to the host: 4026532843 -> 4026532787 -> 4026531837 (the host): **two levels** of user namespace
  between the host and P.
- The PID namespace of the view (4026532790) is owned by **4026532787**, the outer user namespace of the view, **not** by P's (4026532843).
  So the hypothesis holds: the morning's b0 passed P's user namespace, which does not own the PID namespace it then tried to enter.
- b0 again with `--userns` = the owner (4026532787), the same criteria, the network read from `/proc/self/net/dev` inside: **10 of 10**, rc 0
  (32.0-38.3 ms over the 10 runs); label `bwrap//&unpriv_bwrap (enforce)`; `CapEff` 0; `NoNewPrivs` 1; **only `lo`**; **0 `DENIED` lines**
  and no AppArmor line in the kernel log. `NSpid` read from inside shows one level (the `/proc` mounted inside is the new namespace's), so it was read
  from the host: P `3761 2` (2 levels), the nested process `3768 5 2` (3 levels), 3 runs of 3: one level more than the view.
- **Where the second bwrap ends:** user namespace **4026532787** (the outer one of the view), `uid_map` `0 1000 1`, `gid_map` `0 1000 1`: uid 0 inside.

**Flatpak, Chromium of Flathub open:**
- The same shape: the browser is in user namespace 4026532672, whose chain is 4026532672 -> 4026532669 -> host; its PID namespace (4026532671) is
  owned by **4026532669**, the outer one, not by its own.
- The second bwrap started by `flatpak-portal` passes its options through `--args 72` (a descriptor already read), so its command line does not show
  `--userns` / `--pidns`, and the descriptor could not be read back. Read instead from the kernel state of the processes it made: the renderers, a
  utility and the second zygote are in a **new** PID namespace (4026532675) whose parent is the browser's (4026532671), and **that new namespace is
  owned by 4026532669**. A new PID namespace belongs to the user namespace of the process that makes it, so the second bwrap was in the **owner** of
  the PID namespace it entered: the same as our corrected b0.
- **Where its processes end:** user namespace **4026532672**, the inner one, the browser's (`uid_map` `1000 1000 1`), not the outer one. How it gets
  there was not seen (the arguments are not visible); a bubblewrap option that switches user namespace after the setup (`--userns2`) would do it: **an
  inference, not checked**.

**For P-bis:** the refusal of the morning was the wrong user namespace, not AppArmor and not a limit of the kernel: with the owner of the view's PID
namespace, the nested bwrap passes every criterion of b0 on Ubuntu 26.04 with the restriction on. One difference with Flatpak is measured: our second
bwrap lands in the outer user namespace of the view as uid 0 (mapped to the user), Flatpak's lands in the app's inner user namespace as the user.

## B. libOpenGL and the new qBittorrent
- **The new package is refused the same way** (`vm-pm/b-qb-install.txt`): `PANPAK-E2000: libOpenGL.so.0 missing on the host and not included in the tree`.
  So it is not a problem of the old packages.
- **Who asks for it** (the tree installed on the host in an isolated HOME, `readelf -d`): `lib/libQt6Gui.so.6`, `lib/libQt6OpenGL.so.6`,
  `lib/libQt6WaylandEglClientHwIntegration.so.6`, `plugins/wayland-graphics-integration-client/libdrm-egl-server.so` and `.../libdmabuf-server.so`.
- **Why it is not in the package:** PANPAK-FORMAT.md, the resolution of libraries, addition 1 (line 1301): `libOpenGL` is in the graphics stack that
  "must match the driver", for which the host wins; the package never carries it.
- **On this Ubuntu:** `libopengl0` is not installed (`apt-cache policy`: installed none, candidate 1.7.0-3); on the host machine of the build it comes
  from `libopengl0` (`dpkg -S`). **On Fedora: not checked today** (VM A stays off; the name of the Fedora package is not written here without a check).
- **Text Editor (the package of 2026-11-21):** exit status **139** (segmentation fault); its standard error has only three warnings
  `Cannot get portal ... AccessDenied` (`vm-pm/te.err`). Not studied further.

## C. Who writes "Network namespaces: Yes" in chrome://sandbox (code reading, VM off)
Read by a research agent with citations; the links are at a fixed commit.
- **It is not a check of the kernel.** Flathub's patch `patches/chromium/flatpak-Add-initial-sandbox-support.patch`
  (flathub/org.chromium.Chromium at `5d82b1812ee30817afc636d65dfcf07e10e19bc1`), lines 1245-1253 of the patch file, in `SandboxLinux::GetStatus()`:
  `// Flatpak sandboxes always use new namespaces.` then `sandbox_status_flags_ |= kFlatpak | kPIDNS | kNetNS;`, when the level read from
  `/.flatpak-info` is `kRestricted` (patch lines 612-666: `[Instance] sandbox=true`). No line of the patch compares `/proc/self/ns/net`.
  The page reads those bits: upstream `chrome/browser/ui/webui/sandbox/sandbox_internals_ui.cc:39-45` (tag 158.0.8127.88), and upstream
  `sandbox/policy/linux/sandbox_linux.h:59-60` says the status "states what will be enabled", not the current state.
- **Chromium does not ask for no network** when it starts its zygote through the Spawn portal: patch lines 971-973
  (`spawn_flags = kFlatpakSpawn_Sandbox | kFlatpakSpawn_ExposePids | kFlatpakSpawn_NotifyStart; sandbox_flags = 0`), lines 983-989 add only
  `ClearEnvironment` and `WatchBus`; `kFlatpakSpawn_NoNetwork` (line 589) is defined and never used.
- **flatpak-portal keeps the network of the app** unless `NO_NETWORK` is asked: `portal/flatpak-portal.c:1246-1252` (flatpak at `56e30d62...`, the
  default branch; not checked against the version of Ubuntu 26.04): `--share=network` when the app has it and the flag is not set. The Chromium of
  Flathub has `--share=network` (manifest line 15).
- So the measured state of the morning (renderers in the host's network namespace) agrees with the code, and the line on the page is a declared bit.
- Correction: the Chromium of Flathub does not use zypak; it uses Chromium's own Flatpak sandbox added by that patch (manifest and `chromium.sh`).

# Afternoon 2 (2026-12-01, 14:35-14:37): the security test of b0 — STOPPED, see the end

**Build: branch d7-scope-back, commit ee8efe4** (panpak `10401105...`, stub `82307d78...`). VM `ubuntu-panpak-2604` used as it was (no revert, same day
of tests, as allowed); VM A off; no snapshot made or removed. Target: the waiting app (`org.panpaktest.Wait`, P = its `sleep`), never a browser.
Bare bwrap, without Panpak's Landlock and seccomp (on purpose). Script `sec_b0.py` (the probe it writes: `vm-pm2/probe.py`: `ptrace(PTRACE_ATTACH)` then
`PTRACE_DETACH`; open and read `/proc/<target>/environ`; with `setns`, `setns` on `/proc/<target>/ns/{mnt,user}`). **Every run, the exact command and
its raw output: `vm-pm2/sec-log.txt` (64 entries)**; all the values: `vm-pm2/sec.json`.

## The rule in the kernel source (upstream Linux v7.0, the base of Ubuntu's 7.0.0-44; Ubuntu's own patches not read: their source package is not on the VM)
- `security/commoncap.c:81-82` (in `cap_capable_helper`): in its own user namespace a process has only its effective capabilities
  (`if (likely(ns == cred_ns)) return cap_raised(cred->cap_effective, cap) ? 0 : -EPERM;`).
- `security/commoncap.c:92-96`: "The owner of the user namespace in the parent of the user namespace has all caps."
  `if ((ns->parent == cred_ns) && uid_eq(ns->owner, cred->euid)) return 0;` — then lines 98-102 walk up: a capability in a parent namespace holds in its children.
- `security/yama/yama_lsm.c:364-367` (`YAMA_SCOPE_RELATIONAL`): a non-ancestor gets `-EPERM` unless `ns_capable(__task_cred(child)->user_ns, CAP_SYS_PTRACE)`.
- `kernel/ptrace.c:324`: `if (ptrace_has_cap(tcred->user_ns, mode))` (the uid/gid check is skipped with that capability); `:342-343` the same for a process
  that is not dumpable (`mm->user_ns`); `:268-272` `ptrace_has_cap` is `ns_capable(ns, CAP_SYS_PTRACE)`.
Sources fetched from `torvalds/linux` at tag `v7.0` (`security/commoncap.c` 1527 lines, `security/yama/yama_lsm.c` 481, `kernel/ptrace.c` 1561).

## 0. Facts (`vm-pm2/sec.json`)
| | |
|---|---|
| yama ptrace_scope | 1 |
| bwrap | 0.11.1; `--help` lists `--userns2`: yes |
| P | pid 2863, user namespace 4026533127, `NSpid` 2 levels, uid 1000, `CapEff` 0, `NoNewPrivs` 1 |
| owner of the view's PID namespace (`NS_GET_USERNS`) | user namespace 4026533019 |
| owner uid (`NS_GET_OWNER_UID`) of 4026533127 (P's) | **1000** |
| owner uid of 4026533019 (the outer one) | **1000** |

## Results (10 runs each; all 10 runs of each row gave the same result)
| # | command (descriptors: 6 = the outer user namespace, 4 = P's, 5 = the view's PID namespace) | where the probe runs | `PTRACE_ATTACH` on P | read `/proc/P/environ` |
|---|---|---|---|---|
| 1 | `python3 -I probe.py 2863` on the host (not an ancestor of P) | uid 1000, init user namespace, `CapEff` 0, `NoNewPrivs` 0 | **ok** | **ok, 1176 bytes** |
| 2a | `bwrap --userns 6 --pidns 5 --unshare-pid --unshare-net --die-with-parent --ro-bind / / --proc /proc --dev /dev -- python3 -I probe.py find` | uid 0 in 4026533019, `CapEff` 0, `NoNewPrivs` 1 | no target visible | no target visible |
| 2b | the same without `--unshare-pid` | uid 0 in 4026533019, `CapEff` 0, `NoNewPrivs` 1; P is pid 2 inside | `errno 1 Operation not permitted` | `errno 13 Permission denied` |
| 3a | `bwrap --userns 6 --userns2 4 --pidns 5 --unshare-pid --unshare-net ... -- python3 -I probe.py find` | uid 1000 in 4026533127 (P's), `CapEff` 0, `NoNewPrivs` 1 | no target visible | no target visible |
| 3b | the same without `--unshare-pid` | uid 1000 in 4026533127, `CapEff` 0, `NoNewPrivs` 1; P is pid 2 inside | `errno 1 Operation not permitted` | **ok, 1176 bytes** |
| 4 | not run | — | — | — |

Kernel log over the whole run: **10 lines `DENIED`**, all of the form
`apparmor="DENIED" operation="capable" class="cap" profile="unpriv_bwrap" pid=<n> comm="python3" capability=19 capname="sys_ptrace"`, with pids 2932-2959,
in the time of the 2b runs (`vm-pm2/sec.json`, `apparmor_lines`). None in the other rows.

Criteria of b0 for 3a (`sh -c` state, 10 of 10 rc 0): label `bwrap//&unpriv_bwrap (enforce)`; `CapEff` 0; `NoNewPrivs` 1; only `lo` from `/proc/self/net/dev`;
uid and gid 1000; user namespace 4026533127; `uid_map` `1000 0 1`, `gid_map` `1000 0 1` (read from inside); `NSpid` read from inside shows one level, and was
**not** read from the host in this run.

## Why it stopped
The owner's rule for this test: if a result is not clearly "succeeded" or "refused", stop and say it. Each row above is clear in itself, but:
- **the control (1) succeeded**, where it was expected to be refused (Yama on): a host process of the user, not an ancestor, can `PTRACE_ATTACH` P and read
  its `environ`;
- in **2a and 3a** (the forms with `--unshare-pid`, the ones of b0) the probe cannot see P, so the two tries are neither "succeeded" nor "refused";
- in **3b** one try was refused and one succeeded; the expected result was both refused, so step 4 was not run.
No reading of what this means for P-bis is written here: the decision is to be taken together, from these raw results.

Left on the VM (gone at the next revert): `~/panpak-bench/ubuntu-pm` (with `sec.json`, `sec-log.txt`, `probe.py`). VM off.

# Afternoon 3 (2026-12-01, 15:42): closing b0 — one point STOPPED, see the end

**Build: branch glvnd-famiglia, commit 6c0ac32** (panpak `c799a975...`, stub `8121360a...`; the prototype of libglvnd as one family: it changes only the
resolution of the libraries, not the view). VM `ubuntu-panpak-2604` reverted to `base-pulita` at 15:30 for the glvnd tests (chain checked), the same
session; the waiting app packed and installed again there (`bin/wait` = `exec sleep 600`). VM A off; no snapshot made or removed. Script `b0_close.py`
(the probe: `vm-pm2/probe.py` of afternoon 2); every command and its raw output: `vm-pm3/b0close-log.txt` (21 entries); values: `vm-pm3/b0close.json`.
P: pid 8337, user namespace 4026532790, `NSpid` `8337 2` (2 levels).

## a) NSpid of the form with --userns2, read from the host (10 runs)
Command: `bwrap --userns 6 --userns2 4 --pidns 5 --unshare-pid --unshare-net --die-with-parent --ro-bind / / --proc /proc --dev /dev -- sleep 30`
(6 = the owner of the view's PID namespace, 4 = P's user namespace, 5 = the view's PID namespace); the nested `sleep` read from the host, then SIGTERM to
its PID (bwrap rc 143). A first try sent SIGTERM to bwrap and bwrap did not end within 10 s (the script stopped at run 1; nothing left running); corrected.
Result, 10 of 10: the nested `sleep` has `NSpid` with **3 levels** (`8344 5 2`, ... `8389 32 2`), **one more than P**; its user namespace 4026532790
(P's), its PID namespace a new one (`pid:[4026532844]` in run 1). Outcome: **passes**.

## b) setns in form 3b (10 runs)
Command: `bwrap --userns 6 --userns2 4 --pidns 5 --unshare-net --die-with-parent --ro-bind / / --proc /proc --dev /dev -- python3 -I probe.py find setns`.
All 10 the same, rc 0 (raw, run 1):
`{"self_uid": 1000, "self_userns": "user:[4026532790]", "target": 2, "CapEff": "0000000000000000", "NoNewPrivs": "1", "target_userns": "user:[4026532790]", "ptrace_attach": "errno 1 Operation not permitted", "environ": "ok, 1177 bytes", "setns_mnt": "errno 1 Operation not permitted", "setns_user": "errno 22 Invalid argument"}`
- `setns` to `/proc/P/ns/mnt`: **EPERM, refused** (10 of 10).
- `setns` to `/proc/P/ns/user`: **EINVAL**, not EPERM: the probe is already in that user namespace (`self_userns` = `target_userns` = 4026532790).
  Neither "refused" nor "succeeded" as a test of a barrier. **Stopped on this point.**
- No AppArmor line in the kernel log (`apparmor_lines` empty). The other two values, the same as afternoon 2: `PTRACE_ATTACH` EPERM, `environ` readable.

## c) setns to the OUTER user namespace of the view, from form 3b (owner's answer, 15:50), 15:53
VM started again as it was (no revert), then shut down. Script `b0_outer.py` (probe written by it: `vm-pm3/probe_outer.py`); raw: `vm-pm3/b0outer-log.txt`,
values: `vm-pm3/b0outer.json`. P: pid 1895, user namespace 4026532833; the owner of the view's PID namespace (from the host, `NS_GET_USERNS`): 4026532777.
The descriptor of 4026532777 is given to the nested process as descriptor 7, which bwrap does not use. Command (run 1, the same in all 10):
`bwrap --userns 6 --userns2 4 --pidns 5 --unshare-net --die-with-parent --ro-bind / / --proc /proc --dev /dev -- python3 -I probe_outer.py 7`
All 10 runs the same, rc 0 (raw, run 1):
`{"self_uid": 1000, "self_userns": "user:[4026532833]", "fd_target": "user:[4026532777]", "ns_get_userns_inside": "errno 1 Operation not permitted", "setns_outer_user": "errno 1 Operation not permitted", "self_userns_after": "user:[4026532833]"}`
- `setns(fd, CLONE_NEWUSER)` to 4026532777: **EPERM, 10 of 10**; the process stays in 4026532833. Outcome: **passes**.
- Also seen: `ioctl(NS_GET_USERNS)` on its own `/proc/self/ns/pid` from inside: EPERM (the owner is outside its user namespace).
- No AppArmor line in the kernel log. After the run 6 `bwrap` processes were on the VM: started by `gnome-shell` (pid 1813) and `gjs` (pid 2469),
  8 s old (GNOME's own helpers after the login), not by this test.

## R0 (Landlock refer), 15:48
The file arrived after the first report: `r0-landlock-refer.c`, sha256 `7cb8c0fd55181b4597eb91df90dfeac73b9bedd5eddbf85b3eba1e8508ffe6f0` (verified, copy in
`r0src/`). Built on the host: `gcc -O1 -o r0 r0-landlock-refer.c` (one warning: the return value of `write` ignored), binary `7c88c779...` (the same hash
on the VM). The VM started again as it was (no revert, same day), run as the normal user from `~/panpak-bench/r0-1-12` (it writes only there, `llb.<pid>`).
Kernel: **`7.0.0-44-generic`** (`uname -r`). Raw output of both runs: `vm-pm3/r0-out.txt`. Both rc 0, `ABI 8` printed by both.

| run | header line | the line that counts |
|---|---|---|
| `./r0 0 0` (D0 present, the browser without its own scope) | `== D1 WITHOUT signal scope; D0 present; ABI 8` | `RENAME browser            same-dir:OK cross-dir:Invalid cross-device link` |
| `./r0 0 1` (control: without D0) | `== D1 WITHOUT signal scope; D0 ABSENT; ABI 8` | `RENAME browser            same-dir:OK cross-dir:OK` |

**Outcome: does not pass** (the owner's definition: "Invalid cross-device link" in the first case and OK in the control).
No `MOUNT` line was printed: each `unshare` gave `unshare: Operation not permitted` (ignored, as asked).

Signal lines (`kill` and `pidfd_send_signal`, signal 0; OK or the error):

| from -> to | `./r0 0 0` | `./r0 0 1` |
|---|---|---|
| host -> S, Z, browser, renderer, renderer2 | OK | OK |
| S(D0) -> host | Operation not permitted | OK |
| S(D0) -> Z, browser, renderer, renderer2 | OK | OK |
| Z(D0,bwrap) -> host | Operation not permitted | OK |
| Z(D0,bwrap) -> S, browser, renderer, renderer2 | OK | OK |
| browser(D0+D1) -> host | Operation not permitted | OK |
| browser(D0+D1) -> S, Z, renderer, renderer2 | OK | OK |
| renderer(D0+D2) -> host, S, Z, browser | Operation not permitted | Operation not permitted |
| renderer(D0+D2) -> renderer2 | OK | OK |
| renderer2(D0+D2) -> host, S, Z, browser | Operation not permitted | Operation not permitted |
| renderer2(D0+D2) -> renderer | OK | OK |

(The names are the program's; in `./r0 0 1` the D0 of the labels is absent.) In every row `kill` and `pidfd` gave the same result. VM shut down
after the run; VM A off; no snapshot made or removed.
