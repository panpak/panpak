# 0010. Apps with Chromium keep their own sandbox inside the view (`inner_sandbox = "chromium"`)

- Status: accepted (2026-12-09)
- Date: 2026-11-30 (decisions D1-D7), 2026-12-01 (text, and the part on Ubuntu), 2026-12-09 (Q1-Q5, D4, the way for Ubuntu), 2026-12-10
  (the sandbox helper on Ubuntu), 2026-12-14 (the case of a tracer without a profile, and the group of the sandbox helper), 2026-12-15 (an ACL of the folder of the sandbox
  helper instead of the group)
- Pull requests: this record; the normative text in `PANPAK-FORMAT.md` §3.1.13 and §9.10 (2026-12-09); the filter and the start in the view
  (#215, 2026-12-14); the key accepted, with the verification of the processes, the window and the lines of `inspect` and `doctor` (#217,
  2026-12-14); the sandbox helper on Ubuntu (specification 2026-12-10, code in later pull requests)

Decisions of the maintainer of 2026-11-30 (D1-D7) and 2026-12-01 (Ubuntu). The measures are on the maintainer's test machines; each number below names its file, and the files cited are in
`docs/bench-data/0010/` (`docs/bench-data/0010/X` below is `docs/bench-data/0010/X`; the user name, the host name and the private folders are replaced, on the same
line, so that the line numbers hold).

## Context

Chromium (browsers, Electron apps) protects its pages with two layers of its own: a namespace sandbox (layer 1: user, PID and network namespaces
made by the zygote) and seccomp-bpf (layer 2) in every renderer. In the Panpak view both were impossible: Panpak's filter refuses `clone` with
namespace flags, so Chromium either stops ("SUID sandbox helper ... not configured correctly") or runs with `--no-sandbox`, where its pages have
only Panpak's room around them. Flatpak keeps Chromium's layer 2 by starting the renderers through its Spawn portal, in namespaces of its own (the
Chromium of Flathub with a patch of Chromium that it carries, `flatpak-Add-initial-sandbox-support.patch`, read 2026-12-01).
Maintainer rule (2026-11-27): an app with Chromium is available only if its pages have at least Flatpak's protection (layer 2 in every renderer,
read from the real state of the processes).

## Decision

**D1. Panpak works with Chromium, not around it.** Chromium's namespace sandbox runs inside the view. No code of Panpak in Chromium's processes,
no lie to them; `chrome://sandbox` says the truth. Discarded, with the reason:
- the room by subtraction with a lie about the helper (a fake SUID answer): Panpak code that lies inside the app's processes;
- N+ (`--no-sandbox` plus Panpak's room only): no layer 2 in the renderers, below Flatpak;
- double bubblewrap run inside the view (a bwrap started by the app under the view's filter): needs mount and pivot_root, which the view must keep
  refusing (the second bwrap of the section "Ubuntu" is started from outside the view, by the runtime);
- `--no-sandbox` alone: below Flatpak.

**D2. A permission with a closed, public list of values: `inner_sandbox = "chromium"`.** The normative text is `PANPAK-FORMAT.md` §3.1.13 (the
field) and §9.10 (the policy); this record keeps the reasons and the measures. It opens only these exact shapes, and only for that app:
- `clone` whose `CLONE_NEW*` bits are exactly none, `CLONE_NEWUSER`, `CLONE_NEWUSER|CLONE_NEWPID|CLONE_NEWNET` or `CLONE_NEWPID` (the filter reads the
  low 32 bits of the flags, as the kernel does);
- `unshare` with exactly `CLONE_NEWUSER`, or with no namespace bit (as today);
- `chroot`;
- in Landlock, the rights `WriteFile` and `Truncate` on the whole `/proc` of the view (never the right to create files): Chromium writes the maps of its
  user namespaces (`uid_map`, `gid_map`, `setgroups`) and `oom_score_adj` of its children (through `creat`). This also makes `/proc/<child>/mem`
  writable by its parent (D5).

With the permission the filter also refuses two things that it allows today, because the app owns a network namespace of its own: raw IPv4 and IPv6
sockets (`SOCK_RAW`; since 2026-12-09 also `SOCK_PACKET` of `AF_INET`, which the kernel turns into a packet socket, with the type compared
without `SOCK_NONBLOCK` and `SOCK_CLOEXEC`), and the administration options of netfilter at `setsockopt` (level IP: 64, 65, 96, 97, 128, 129; level IPv6: 64, 65; the list is the one of the code of dd43c93; the options of IPVS at level IP, 1152 to 1167, were added
to the refused list on 2026-12-14, maintainer decision: a browser uses none of them, and they are reopened only with a reason; and the measure tried IP 64, IP 128
and IPv6 64, `docs/bench-data/0010/h3h7-20261127/README.md:17-18`). Both were in the measured build dd43c93 (the refusal of `SOCK_PACKET` was not: it was added to the text on 2026-12-09, after the security review, and is not measured), as were the other rules of this list (WriteFile on `/proc`; `Truncate` came in 9080f9d).
Mounts, `pivot_root`, `setns`, `CLONE_NEWNS` and the other namespaces stay refused, and `clone3` stays refused with `ENOSYS` (its flags are in
memory that a filter cannot read; `ENOSYS` makes the C library use `clone`, which is filtered): without that rule the check of `clone` means nothing.
A new value of the list arrives only with its shapes and its test. **Rule:** without the isolated view (bubblewrap missing, KL-4) the permission MUST open nothing: the filter and the Landlock
rules of an app without the view are the ones of today (no `WriteFile` or `Truncate` on `/proc`, which is then the host's `/proc`, KL-11).

*`chroot`.* Its argument is a pointer, so seccomp cannot bound its path: once it is allowed, any process of the app can call it on any path it can
reach, after `unshare(CLONE_NEWUSER)` has given it `CAP_SYS_CHROOT` in its own user namespace (`fs/open.c:606`). The known escapes are closed by other
layers: a user namespace made after a chroot is refused by the kernel (`kernel/user_namespace.c:106`); `CLONE_NEWUSER|CLONE_FS` is refused by the kernel
(`kernel/fork.c:1984`); `mount`, `pivot_root`, `setns` and `CLONE_NEWNS` stay refused by the filter; leaving a chroot through a descriptor or a working
folder held outside it leads only back to the root of the view's mount namespace, no wider than the view; Landlock judges files, not names, and
does not refuse `chroot` (`Documentation/userspace-api/landlock.rst:566-568`), so its decisions do not change; a set-uid file gives nothing under
`no_new_privs`. What is left: code of the runtime outside the view that follows `/proc/<pid>/root` of a process of the app sees a root that the app
chose (today only the notice of a full `/tmp`, `panpak-stub/src/view.rs:604,637`). **Rule:** code of Panpak on the host MUST NOT trust
`/proc/<pid>/root` of a process of the app: no decision about security is taken from it, and no file is opened for reading or writing through it
(nor through a path resolved under it). Today's use is allowed because it is neither: a `statvfs` for the notice of a full `/tmp`.

*The table of the shapes* (one row per shape; each row gets one test of the filter: the shape passes with the permission and is refused without it; and
one test of the refused neighbours: `CLONE_NEWNS`, `CLONE_NEWUSER|CLONE_NEWNET` without `CLONE_NEWPID`, `CLONE_NEWCGROUP`, `clone3` = `ENOSYS`, raw sockets):

| Shape | Who makes it in Chromium | Proof (H2, Brave 1.100.59, 10 pages, build dd43c93, VM A, 2026-11-27) |
|---|---|---|
| `clone` without namespace flags (fork, `CLONE_VM\|CLONE_VFORK` spawn) | browser, zygote, helpers | 30 fork-like clones (`README.md:33`); 6 `CLONE_VM\|CLONE_VFORK\|SIGCHLD` (`docs/bench-data/0010/h1h2-20261127/out/h2-brave/strace.log`) |
| `clone(CLONE_VM\|CLONE_FS\|CLONE_VFORK\|CLONE_SETTLS\|SIGCHLD)` (already allowed by today's filter, it has no `CLONE_NEW*` bit; written for completeness) | the process that engages the sandbox (`DropFileSystemAccess`), for the short-lived child that does the `chroot` (`ChrootToSafeEmptyDir`) | `strace.log:130`, then its child `chroot("/proc/self/fdinfo/") = 0` at `:131` |
| `clone(CLONE_NEWUSER\|SIGCHLD)` | `CanCreateProcessInNewUserNS` (the test before the sandbox) | 1 (`docs/bench-data/0010/h1h2-20261127/README.md:35-40`) |
| `clone(CLONE_NEWUSER\|CLONE_NEWPID\|CLONE_NEWNET\|SIGCHLD)` | the browser, to start the zygote | 1 (same) |
| `clone(CLONE_NEWPID\|SIGCHLD)` | the zygote, one PID namespace per child | 14 (same) |
| `unshare(CLONE_NEWUSER)` | `MoveToNewUserNS` in the engaging of the sandbox | 2 (same) |
| `chroot` | the child above | 1 (`strace.log:131`) |
| write of `/proc/<pid>/oom_score_adj` with truncation (`creat`) | the browser, for its children | S2: refused without Landlock `Truncate`, renderers at 300 with it (`docs/bench-data/0010/vm-27-11/README.md:18-19`) |

**D3. Verification from the real state of the processes.** `inspect` reads the state of the running copies of the app and shows it on two
levels, a line and a detail: the texts approved on 2026-12-09 are in `PANPAK-FORMAT.md` §9.10 ("Web page protection: on", "off, turned off by
the app", "off, turned off by you", and "cannot be checked while the app is closed"); the Italian ones go to `po/it.po` with the code. The check reads `/proc/<pid>/status` (seccomp filters, NSpid) of the app's
processes, not what Chromium says. That check is work at the start of an app with the permission: when it runs and how long it may wait for the
renderers are to be written with the code. **Rule:** when the check runs out of time or cannot read the state, the protection is "not on" and the
app is closed as in D4 (fail closed); it never starts as "on".

**D4. Two windows, chosen by the cause** (2026-12-09; it replaces the single window of 2026-11-30). (A) A permission of the system is
missing (no view, or on Ubuntu the sandbox helper and its profiles: section "Ubuntu"; there the user namespace is made, and the
capabilities in it are refused): the app does not start, and the person gets the dialog of a missing
system permission that every app that needs the view gets (approved 2026-12-06), browsers included. (B) The view and the permission are
there, but the sandbox of the app does not come on: a window "Web page protection for {name} is not active. To turn it on, Panpak needs an
update.", buttons "Cancel" (default) and "Start without protection". "Start without protection" starts the app again with `--no-sandbox` and
with the filter of an app without `inner_sandbox`: the view stays whole and the app gets nothing more. The choice is for that start only and
is not saved: the window comes back at every start while the cause is there. Apps that switched off the sandbox themselves (`sandbox: false`
of their authors, as Zulip) start with no question, and `inspect` says "off, turned off by the app". **Rule:** `panpak convert` does not
propose `inner_sandbox` for an app that switches its sandbox off (`--no-sandbox` in its start, `sandbox: false`), and when a package has the
permission and its app runs without the sandbox, `inspect` says so (the shapes of D2 are then open for nothing).
*Changed on 2026-12-24 for converted apps:* `--no-sandbox` in the start is no longer a reason, since AppImages carry it for systems without user namespaces, and apps that have it use the sandbox when it is dropped. `convert`
decides by the engine and by the signs in the code of the app, and only a browser is closed when its sandbox is off (`PANPAK-FORMAT.md` §3.1.13 and §7.9).

**D5. Declared costs.**
- **User namespaces as attack surface of the kernel.** Today's filter refuses them because a new user namespace gives a program capabilities of
  its own that open the rest of the kernel (THREAT-MODEL.md §3, KL-9). With the permission the app owns a user namespace, a PID namespace and a network
  namespace: every path of the kernel that checks a capability in the app's own user namespace (`ns_capable`) is reachable from the app, and so is the
  creation of PID namespaces. This cost is accepted on purpose for these apps; the filter narrows what it can (the exact shapes, no mount, no `setns`,
  no raw socket, no netfilter option), and KL-9 becomes false for them.
- The network of the app's own network namespace can be administered (H4: dummy, veth, pfifo on `lo` succeed in the new namespace, `docs/bench-data/0010/h3h7-20261127/README.md:20-22`; the surface is the
  whole of `net/sched` and the interface types of the distribution). S1 (2026-12-01) confirmed that the socket supervisor is needed: a seccomp filter cannot
  tell the namespace of the view from Chromium's own, and Chromium needs IPv4, IPv6 and netlink sockets in the view; it also showed that refusing them in
  Chromium's own namespaces breaks nothing (0 such sockets). This cost stays declared until the supervisor exists (`docs/bench-data/0010/s1-1-12/README.md`).
- `/proc/<child>/mem` is writable by its parent (Yama `ptrace_scope = 1`; a sibling's is refused; H5, `docs/bench-data/0010/h3h7-20261127/README.md`).
- Chromium's GPU sandbox: to verify on real hardware (`Sandboxed: false` in the VM with virgl, also native).

**D6. Maintenance.**
- A weekly test in CI with Chrome stable and beta, and Electron stable, beta and the oldest supported.
- `doctor` recognises Chromium's fatal messages (for example the SUID helper message).
- One table of the shapes, with one test per shape.
- Checked before writing this (2026-12-01): in about five years no commit changed which `clone`/`unshare` flags or `chroot`
  the namespace sandbox uses (`namespace_sandbox.cc`, `namespace_utils.cc`, `credentials.cc`; read by a research agent on 2026-12-01, whose report
  is not kept, so no count is given here). Rating: rare. To read first if it changes: the 2026 commits on
  `sandbox/policy/linux/sandbox_linux.cc` (OnDeviceModelExecution sandbox).
- GitHub runners: `ubuntu-24.04` (and, by inference, `ubuntu-latest`, now 26.04) restrict unprivileged user namespaces through AppArmor
  (`kernel.apparmor_restrict_unprivileged_userns`); a job step `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` lifts it (the CI of
  Panpak already does it, `.github/workflows/ci.yml`); a container job cannot. No hosted Fedora runner exists (RHEL only on paid larger runners).
  So the weekly test runs on an Ubuntu runner with the sysctl step, and a Fedora run on the VM (or a self-hosted runner) when a release is near.

**D7. The numbers** (all on virtual machines: Fedora Silverblue 45, kernel 7.3.4, 4 vCPU, about 5.9 GiB; test builds of branch e-h-filter, never
published: dd43c93 without Truncate, 9080f9d with Truncate and read-only `/proc/sys`; each number with the build it was measured on):

| What | Number | Build | File |
|---|---|---|---|
| H1: Brave starts with its sandbox in the view | 10 of 10; `chrome://sandbox`: Namespace, PID and network namespaces, Seccomp-BPF, TSYNC, "adequately sandboxed"; renderers 2 seccomp filters | dd43c93 | `docs/bench-data/0010/h1h2-20261127/README.md:18` |
| H1: Brave on main without the permission | 0 of 1 (fatal SUID helper message) | main binaries `15fcb35d...` and `37d649ec...` (the file gives their hashes; ee58ce5, the base of dd43c93, is inferred: `docs/bench-data/0010/h3h7-20261127/README.md:4`) | same, `:19,22` |
| H1: Zulip | 10 of 10; its renderer has 1 filter and `--no-sandbox` (Zulip 5.14.3 sets `sandbox: false`) | dd43c93 | same, `:20,23` |
| H2: system calls (Brave, 10 pages) | clone NEWUSER\|NEWPID\|NEWNET 1, NEWPID 14, NEWUSER 1, unshare NEWUSER 2, chroot 1; setns and mount 0 (Zulip, 1 page: one clone with 7 namespaces refused with EPERM, its glycin) | dd43c93, 2026-11-27 | same, `:28-44` |
| H7, three series: first window (median) | native 0.480 s (0.450-0.507), Flatpak 0.786 s (0.700-1.208), Panpak 0.481 s (0.454-0.560): Panpak +0.2% against native, -38.8% against Flatpak; 3 series of 20 rounds | 9080f9d (inferred), 2026-11-27 | `docs/bench-data/0010/vm-27-11-b/three-series.txt:13-15,34` |
| H7: new tab (median of the three medians per series, each over all tabs) | native 85.1 ms, Flatpak 92.9 ms, Panpak 82.2 ms (ranges 48.1-149.2, 64.9-150.6, 48.5-130.0 ms) | 9080f9d (inferred: same machine and harness as S2) | `docs/bench-data/0010/vm-27-11-b/README.md:21`, `three-series.txt:25-27` |
| H7: memory PSS, 10 tabs (series 2 and 3) | Panpak 526.3 MB, native 546.9 MB: -3.8%; Flatpak 548.65 MB: -4.1% (medians of series 2 and 3; the range of Panpak over all three series, series 1 included, is 523.9-538.8);  the difference is file-backed pages, cause not tested | 9080f9d (inferred) | `docs/bench-data/0010/vm-27-11-b/README.md:9`, `three-series.txt:28-32` (that README says -4.0%, from series 2 alone) |
| S5: Panpak's part of the cost of the sandbox | +7.0 / +7.5 / +8.0 ms per series (median 7.5 ms), +1.58-1.81% of the first window of Panpak without Chromium's sandbox (0.438-0.443 s), +1.45-1.66% of the one with it (0.476-0.482 s); criterion "<= 1%" not met in any series and dropped by the maintainer (2026-11-27) | 9080f9d (inferred) | `docs/bench-data/0010/vm-27-11-b/three-series.txt:2-9`; the decision: the maintainer, 2026-11-27 |
| G: GPU (virgl) | native, Flatpak and Panpak all accelerated; 10 of 10 starts, sandbox adequate; WebGL frames in 4 s, cold/warm medians: native 230/246, Flatpak 244/246, Panpak 246/245 (10 starts per variant and mode; wide ranges, for example cold 168-247 for Flatpak, single low starts under load: the load before a start was 0.49-4.20, above the rule of 0.5 of the measures); 0 refused calls on `/dev/dri` (one trace of 25 s) | dd43c93 | `docs/bench-data/0010/vm-a-gpu-28-11/README.md:20-47` |
| G: `chrome://gpu` | `Sandboxed: false` in native, Flatpak and Panpak (to check on real hardware) | dd43c93 | same, `:90` |
| OOM with Truncate (S2) | before: 23 `creat` refused, all processes at 0; after: renderers 300 (15 of 15), GPU and utility 200 | dd43c93 / 9080f9d | `docs/bench-data/0010/vm-27-11/README.md:18-19` |
| OOM with the GPU on | 3 of 3 starts: renderers 300, GPU and utility 200, main and zygotes 0; 0 refused writes | 9080f9d | `docs/bench-data/0010/vm-a-gpu-28-11/README.md:97-100` |
| Flatpak, same check | renderers and helper zygote 200, main and GPU 0 (VM B, n = 1: not the same VM as the Panpak rows) | Brave of Flathub (version not written in the file) | `docs/bench-data/0010/h3h7-20261127/README.md:33` |
| S1: sockets in Chromium's own network namespaces | 0 IPv4, 0 IPv6, 0 netlink; 65 `socketpair(AF_UNIX)`; 0 calls without a namespace (in the view: 58 IPv4, 50 IPv6, 5 netlink); VM A from its base of 2026-11-29, n = 1 | 9080f9d | `docs/bench-data/0010/s1-1-12/README.md` |

Warnings: measures on VMs (2026-11-27: H1, H2, H7, S5, S2; 2026-11-28: G, OOM with the GPU; 2026-12-01: S1), n = 1 series per row unless written; the build of H7 and S5 is not written in their files and is inferred (same machine and harness as S2, variant "test2"); MB of PSS as the files give it; the two VMs are not identical; earlier comparisons across VMs
(`docs/bench-data/0010/h3h7-20261127/README.md:57`, -39.5% etc.) are marked not publishable and are not used here.

## Decisions of 2026-12-09 (the pull request of the specification)

Numbered Q1-Q5, so that they are not mistaken for D1-D7. Q1, Q2 and Q5 are about the same table `[permissions]` and were decided together.

- **Q1. Remote desktop.** `permissions.remote_desktop` (`PANPAK-FORMAT.md` §3.1.5) opens only the remote desktop portal. The router does not
  refuse a request to remember the choice (`persist_mode`, `restore_token`), as Flatpak does not: without it, control of a computer with no
  one in front of it would not exist. The sentence at install says so. To verify in the pull request of the code, with real RustDesk: that it
  uses the token for access with no one at the computer, and how the choice is revoked on GNOME and on KDE (for `doctor` or the documentation).
- **Q2. Camera.** `devices = ["camera"]` means the camera of the computer: its capture devices (the `/dev/video*` nodes that capture video and do nothing else, asked with `VIDIOC_QUERYCAP` at each start; V4L2, which Chromium uses by
  default; not the nodes that only output video, the memory-to-memory encoders and decoders, nor `/dev/media*`) and the camera portal. It is not open to every app: a program that opens the device is never asked, and xdg-desktop-portal before
  1.21 gives the camera to an app outside Flatpak without a question (1.20.3, `src/camera.c:189-197`; per app again from 1.21.0,
  xdg-desktop-portal pull request 1762). Level Attention, as the microphone. A node that captures and also outputs video is left out (security
  review); a virtual camera that shows only its capture side at the start is given, and the app can feed it if its producer detaches later:
  a declared limit (THREAT-MODEL.md, KL-40), as with Flatpak's `--device=all`. Leaving virtual cameras out would remove a function that
  Flatpak has. The pull request of the camera tests it with real OBS: the virtual camera seen in Chromium, and the producer that detaches.
- **Q3. `inner_sandbox` at install.** Level Attention, with a sentence that says what it gives and a detail that says, without technical
  words, that Panpak enables system features that it normally keeps disabled (`PANPAK-FORMAT.md` §3.1.13). The technical cost stays here
  (D5) and in THREAT-MODEL.md (KL-9).
- **Q4. "Start without protection".** As in D4: `--no-sandbox` and the filter of an app without the permission; the choice is not saved.
- **Q5. `[permissions.portal]`.** Removed from the specification (`files` and `camera` were read and never used), with no rule for the old
  form: no release ever had it, so no package has it. A package that had it would meet the general rule on unknown keys
  (`PANPAK-FORMAT.md` §3.1.9).

## Ubuntu (2026-12-01)

**Decision of 2026-12-10: the sandbox helper.** Way 1 stays (below), in this form. Panpak's system package installs the sandbox helper,
`/usr/libexec/panpak/sandbox-helper`, and three AppArmor profiles in `/etc/apparmor.d/panpak-sandbox-helper`. The sandbox helper, in this
order: sets `no_new_privs`; installs a seccomp filter that returns `ENOSYS` for the eight calls of the new mount API (428 to 433, 442, 467)
and for the same numbers with the x32 bit, `EPERM` for every call of another architecture, and lets every other call pass; checks
`/usr/bin/bwrap`, a path fixed in the program, with the rules of every program of the system that Panpak runs (THREAT-MODEL.md §2.7; the
maintainer, 2026-12-22), and executes it. It is written in Rust, static as the stub, with the filter code of `panpak-core` (one list of
the eight calls for both filters). The runtime uses it only for the view of an app with `inner_sandbox`, and only when the three profiles
are loaded in enforce mode; every other app uses `bwrap` of the system as before (`PANPAK-FORMAT.md` §9.10; since 2026-12-22 found by the one search of the programs of the system, THREAT-MODEL.md §2.7). Since 2026-12-15 only root and the
accounts given the permission may run it: its folder `/usr/libexec/panpak/` and the file (root, both made with mode 0700) have one
ACL entry `u:<account>:--x` for each such account, and the system package copies the ACL of the folder to the file after each update
(Costs, below; from 2026-12-14 to 2026-12-15 it was the group `panpak`).

- **Why not a private copy of bubblewrap in a profile of Panpak** (measured on 2026-12-09, `docs/bench-data/0010/sandbox-helper-2026-12-10/`,
  `mount/`). Chromium's sandbox needs `sys_admin` and `sys_chroot` in its own user namespace: without `sys_chroot` the zygote stops, without
  any capability Chrome stops as under Ubuntu's own profile for bubblewrap (`mount/Bfix-3-capabilities.txt`). With `sys_admin`, AppArmor refuses `mount(2)`, `move_mount` and `pivot_root`, but
  it does not mediate `fsopen`, `fsconfig`, `fsmount` and `mount_setattr`: a program of the app made a new tmpfs and changed the read-only
  flag and the propagation of its mounts (`mount/2404-2-Bfix2-negative.txt`, `mount/2404-3-setattr.txt`; the same on 26.04). Ubuntu's own
  profile for bubblewrap closes this path by giving no capability at all. The filter of the sandbox helper closes it for every process
  below it, bubblewrap included, which an AppArmor profile cannot do.
- **No `deny mount` rule in Panpak's profiles.** With parser 4.0.1 (Ubuntu 24.04) a profile with an explicit `deny mount` rule lets every
  mount through, even for root, with no log line; the same profile with no mount rule refuses them (`mount/B-9-mounttest.txt`,
  `mount/B-10-mounttest2.txt`; parser 5.0.2 of 26.04 refuses as it should, `mount/2604-5-B-as-given.txt`). It is not CVE-2016-1585 (Ubuntu
  24.04 is "not affected" there). The profiles refuse mounts by having no mount rule.
- **Whole labels in every rule that changes the profile at `exec`.** With a target that begins with `&`, the kernel first takes the
  profile that the system attaches to the executed path and stacks the target on it: a program bound over `/usr/bin/bwrap` inside the view
  ran in Ubuntu's `bwrap` profile stacked with Panpak's (F5 of `door-ampersand-targets/`). A stack is an intersection, so no right was added, but the label
  was not the one the decision chose. With whole labels the same program stays in `panpak-bwrap//&panpak-door//&panpak-inner` (F5 of
  `door-whole-labels/`, the old name; with the new name it is printed `panpak-bwrap//&panpak-inner//&panpak-sandbox-helper`, `ptrace/*-F5-fix2.txt`). In a stack each profile applies its own rules to the `exec` of its children, so the rule `/**` of
  `panpak-sandbox-helper` has the whole label too. Labels are printed in alphabetical order.
- **The name.** "Sandbox helper", not "door": in a list of security profiles "door" can be read as a back door.
- **Who may trace the sandbox helper and bubblewrap.** `panpak-sandbox-helper` and `panpak-bwrap` allow every capability, so they do not
  give `allow ptrace,` (which also lets any confined program trace them): they may trace and read others, and of the confined programs only
  Panpak's profiles may trace or read them (`allow ptrace (tracedby, readby) peer=panpak-*`, which includes `panpak-inner`, the profile of the app; bubblewrap reads the `/proc` files of its other process, which has the same label, and without this line it
  gets `readby` refusals, `ptrace/2404-F2-fix1.txt`). AppArmor then refuses the `exec` of the sandbox helper under a confined tracer
  ("ptrace prevents transition", `ptrace/*-control-fix2.txt`). It does not refuse it under a tracer that has no profile
  (`ptrace/*-tracer-*.txt`): THREAT-MODEL.md, KL-41. `panpak-inner` keeps `allow ptrace,`: Chrome's processes may trace each other as before.
  No `deny` rule is used for this. Measured on 2026-12-10, with the same F1, F2, F3 and F5 results as before the change (below).
- **The text of the profiles** (`data/apparmor/panpak-sandbox-helper` with the code; the same text was measured as
  `docs/bench-data/0010/sandbox-helper-2026-12-10/ptrace/tools/panpak-sandbox-helper-fix2`, and before 2026-12-10 without the two ptrace
  lines as `tools/panpak-sandbox-helper`):

```
abi <abi/4.0>,
include <tunables/global>

profile panpak-sandbox-helper /usr/libexec/panpak/sandbox-helper flags=(attach_disconnected,mediate_deleted) {
  allow capability,
  allow file rwlkm /{**,},
  allow network,
  allow unix,
  allow ptrace (trace, read),
  allow ptrace (tracedby, readby) peer=panpak-*,
  allow signal,
  allow mqueue,
  allow io_uring,
  allow userns,
  allow mount,
  allow umount,
  allow pivot_root,
  allow dbus,
  /usr/bin/bwrap Px -> panpak-sandbox-helper//&panpak-bwrap,
  allow pix /** -> panpak-sandbox-helper//&panpak-inner,
  include if exists <local/panpak-sandbox-helper>
}

profile panpak-bwrap flags=(attach_disconnected,mediate_deleted) {
  allow capability,
  allow file rwlkm /{**,},
  allow network,
  allow unix,
  allow ptrace (trace, read),
  allow ptrace (tracedby, readby) peer=panpak-*,
  allow signal,
  allow mqueue,
  allow io_uring,
  allow userns,
  allow mount,
  allow umount,
  allow pivot_root,
  allow dbus,
  allow pix /** -> panpak-sandbox-helper//&panpak-bwrap//&panpak-inner,
  include if exists <local/panpak-bwrap>
}

profile panpak-inner flags=(attach_disconnected,mediate_deleted) {
  allow file rwlkm /{**,},
  allow network,
  allow unix,
  allow ptrace,
  allow signal,
  allow mqueue,
  allow io_uring,
  allow userns,
  allow dbus,
  allow pix /** -> panpak-sandbox-helper//&panpak-bwrap//&panpak-inner,
  allow capability sys_admin,
  allow capability sys_chroot,
  deny capability sys_ptrace,
  include if exists <local/panpak-inner>
}
```

- **The result** (2026-12-09 and 10; Ubuntu 24.04, parser 4.0.1, bubblewrap 0.9.0; Ubuntu 26.04.1, parser 5.0.2, bubblewrap 0.11.1; kernel
  7.0.0-44-generic on both; Google Chrome 159.0.8154.58; the prototype of the local branch `proto/door-1012`, commits 1783526 and 8191a38,
  never published; until 2026-12-10 the sandbox helper was called "the door", and its files keep that name):

| Check | Result (the same on 24.04 and 26.04) | File |
|---|---|---|
| F1 parser | exit 0 for the three files (`&` targets, whole labels, new name); the only warning: "io_uring rules not enforced" | `door-ampersand-targets/*-F1.txt`, `door-whole-labels/*-F1.txt`, `helper-f1/` |
| F2 labels | bubblewrap `panpak-bwrap//&panpak-door`; its children `panpak-bwrap//&panpak-door//&panpak-inner`; `NoNewPrivs` 1, one filter, `CapEff` 0 | `door-whole-labels/*-F2.txt` |
| F3 Chrome | 10/10 starts "adequately sandboxed" in each of two rounds (`&` targets, then whole labels); 11 pages with their own user, PID and network namespaces; 0 DENIED lines; real use (10 pages, a download, the file chooser, a PDF) works | `door-whole-labels/*-F3-starts.txt`, `door-ampersand-targets/*-F3-use*.txt` |
| F3 the Yama line | `chrome://sandbox` says "Ptrace Protection with Yama LSM (Non-broker): No" through the sandbox helper, and "Yes" for the Chrome of Flathub on the same VM. The cause is Chrome's own layer, not the view: Chromium computes "Non-broker" as Yama enforcing and the renderers not in a user namespace of Chrome's own (`chrome/browser/ui/webui/sandbox/sandbox_internals_ui.cc`: "Yama does not enforce in user namespaces"; the page marks it as a medium state, "that is fine"). Through the sandbox helper the layer is "Namespace"; Flathub's Chrome reports the layer "SUID", so the line is Yes there. The view shows `ptrace_scope` 1 to the app (`ptrace/*-yama.txt`), and the Broker line is Yes in both | `door-whole-labels/*-F3-starts.txt:26`, `state/2404-state3-flatpak.txt:50`, `ptrace/*-yama.txt` |
| A tracer before the filter | a parent without a profile that traces its child from the `exec` (`PTRACE_TRACEME`) gets it stopped after the `exec` of the sandbox helper in `panpak-sandbox-helper`, `NoNewPrivs` 0, no filter: AppArmor does not refuse the `exec`, with or without the ptrace rules; at the second stop (bubblewrap) the tracer is still attached, `NoNewPrivs` is 1 and the filter is on, in `panpak-bwrap//&panpak-sandbox-helper` (every capability allowed). Read in the source, not measured: bubblewrap's monitor stays in that label and dumpable for the whole run, so an ancestor without a profile could also attach later (KL-41). A confined tracer is refused with the ptrace rules. Only the state at the stops was read; no code was run in the traced process (THREAT-MODEL.md, KL-41) | `ptrace/*-tracer-*.txt`, `ptrace/*-control-fix2.txt` |
| The ptrace rules (2026-12-10) | with the two ptrace lines in `panpak-sandbox-helper` and `panpak-bwrap`: F1 exit 0 (only "io_uring rules not enforced"); F2 as before, no DENIED line; F3 10/10 "adequately sandboxed", 0 DENIED, real use works; F5 as before | `ptrace/*-F1.txt`, `ptrace/*-F2-fix2.txt`, `ptrace/*-F3-*`, `ptrace/*-F5-fix2.txt` |
| F4 the calls | the eight calls and their x32 numbers: 16/16 `ENOSYS`; `int 0x80`: `EPERM`; `mount`, `umount`, `pivot_root`, `net_admin`: refused by AppArmor | `door-ampersand-targets/*-F4.txt` |
| F5 the path of bwrap | a file bound over `/usr/bin/bwrap` in the view stays in `panpak-inner` (whole labels, no `bwrap` of Ubuntu): only `sys_admin` and `sys_chroot` | `door-whole-labels/*-F5.txt` |
| F6 the rest of the system | `/usr/bin/bwrap` run directly stays `bwrap//&unpriv_bwrap`; the Chrome of Flatpak works | `door-ampersand-targets/*-F6*.txt` |
| F7 Chrome under `strace` | none of the eight calls | `door-ampersand-targets/*-F7.txt` |
| F8 `LD_PRELOAD` | not loaded, the variable removed (the secure `exec` of `Px`) | `door-ampersand-targets/*-F8.txt` |
| F9 lifecycle | reload and replacement with Chrome open: it goes on; profiles removed: as under Ubuntu's own profile for bubblewrap (the reload with the same text is a no-op of the kernel; the replacement with another text is real); after a reboot the profiles are loaded before the session | `door-ampersand-targets/*-F9-*.txt` |
| F10 bubblewrap main | as it comes: the view is built (`ENOSYS`, then `mount(2)`); with `-Dassume_kernel=6.8.0`: it is not built | `door-ampersand-targets/*-F10.txt` |
| F11 sysctl | 24.04: `restrict_unprivileged_userns` 1, `_unconfined` 0; 26.04: 1, 1 | `door-ampersand-targets/*-F11.txt` |
| `deny capability sys_ptrace` | refused, with no log line (without the rule: refused with a DENIED line; with `allow`: succeeds) | `door-ampersand-targets/*-PTRACE.txt` |

  Paths are under `docs/bench-data/0010/sandbox-helper-2026-12-10/`.
- **Costs.** One more seccomp filter on every process of such an app (the browser has 2, the pages 2 or 3). A program of Panpak, run as the
  user, whose profile allows every capability, and children with `sys_admin` and `sys_chroot` in their own user namespace: what any program of
  an account that may run it gets through it is written in THREAT-MODEL.md, KL-41 (only the accounts with an entry in the ACL of its folder and of the file). Measured on 2026-12-10: a parent without a profile
  that traces the sandbox helper from its start gets it stopped in `panpak-sandbox-helper` before the filter, and stays attached to
  bubblewrap after it (every capability allowed by `panpak-bwrap`, the new mount API closed); by the source, an ancestor without a profile
  could also attach to bubblewrap's monitor at any time. The ptrace rules do not change that. Decision of the maintainer of 2026-12-14: the limit
  is written in KL-41 and accepted until a question that the maintainer handles outside this record is answered, and then decided again;
  and only root and the accounts of the group `panpak` may run the sandbox helper (owner root, group `panpak`, mode 0750), which closes the
  case for every other account of the machine and not for the person's own programs. Decision of the maintainer of 2026-12-15: an ACL of
  the folder replaces the group ("Who may run it", below), with the same effect on the case. bubblewrap 0.13 or later built with `-Dassume_kernel` 5.12 or higher has
  no fallback for `ENOSYS` and cannot build the view under the sandbox helper (F10); the weekly CI test runs every supported bubblewrap
  under it.
- **Without the system package.** The dialog of the system permission installs the same two files after one password (`pkexec`); the
  step that runs as root runs no program of Panpak, only programs of the system (`install`, `setfacl`, `apparmor_parser`), and how one password
  covers its steps is written with the code. The files come from the user's store, so another program of the user could change them
  before the password; THREAT-MODEL.md, KL-42 says why this is accepted. Where the view works and only the sandbox helper is missing, a
  variant of the dialog also offers to start without protection, for that start only (`PANPAK-FORMAT.md` §9.10, texts approved on
  2026-12-10).
- **Who may run it (2026-12-15).** Under the group `panpak` of 2026-12-14 the person would have had to close every session, or restart,
  before the first protected start: a new member of a group gets the membership only at a new login, and the programs started from the
  desktop keep the groups of the login at boot. The maintainer chose an ACL of the
  folder instead (`u:<account>:--x` on `/usr/libexec/panpak/`), and then the same entry on the file too (below). Measured on Ubuntu 26.04 from a process with
  the groups of the login at boot, as a browser started from the desktop (`docs/bench-data/0010/sandbox-helper-acl-2026-12-15/`):
  - with the entry on the folder, Brave started with its own sandbox ("You are adequately sandboxed") with no new login; an account
    without an entry could not run the sandbox helper, list the folder or link the file;
  - two updates with `dpkg` (the file replaced; then a package that ships the folder with mode 0755) kept the folder with mode 0750 and its
    entry, while an entry on the file was lost; the removal of the entry counted at the next start;
  - under the group, a member added by the package (`SUDO_USER` is set under `sudo apt`) could not run the sandbox helper from the session
    already open (the programs started from the desktop keep the groups of the login at boot; a new login has the group), and Brave
    stopped with E2009; `newgrp` and `sg` are not installed on the test VM; a removed member kept the group in a login already open.
  - with the entry on the folder alone (the file mode 0755), a descriptor of the file opened with `O_PATH` by the account with the entry
    and passed to another account ran with `execveat`, and a descriptor kept open ran after the entry was removed (a finding of the review
    of the text). With the same entry on the file (mode 0750) both were refused, and so after an update with `dpkg` whose `postinst` copies
    the ACL of the folder to the file (which left the file with the mask `--x`); with the folder created with mode 0700 the group of the
    folder (root) has no right on it, and the file is made with mode 0700 too, so that with the entry its mask is `--x` and the group
    root cannot run it through a descriptor either. Brave
    started with its own sandbox in this form, the file made with mode 0700 (own sandbox on after 2062 ms), and a descriptor passed to an
    account whose group is root was refused too. The maintainer adopted it on 2026-12-15: so the ACL closes as much as the group, with
    immediate revocation in addition (THREAT-MODEL.md, KL-41).
  Two other ways worked as mechanisms and were not chosen, because each adds privileged code to the start: `pkexec` run as the person, with
  a polkit rule on the group (a file descriptor and a variable of the caller did not reach the program, and the stub passes both), and a sandbox helper that is
  setgid and reads the group from the user database at each start.
- **Before the sandbox helper** (2026-12-09), Chrome in the view under Ubuntu's own profile for bubblewrap (`bwrap-userns-restrict`, turned on as `docs/REQUIREMENTS.md` asks) stops at once: its namespace sandbox fails (the user
  namespace is made, then `uid_map`, `gid_map` and `chroot` are refused by AppArmor), and Chrome falls back to its SUID helper, which cannot
  be setuid in the view (`no_new_privs`): "The SUID sandbox helper binary was found, but is not configured correctly"
  (`state/2404-state1-panpak.txt`, `state/2604-state1-panpak.txt`).

**Decision of 2026-12-09: way 1.** On Ubuntu, apps with Chromium need Panpak's system package, which installs an AppArmor profile for
Panpak; with it Ubuntu follows the way H with the same code as Fedora. Without it the app does not start (D4, window A). The test of real
Chromium in the way H on Ubuntu with Panpak's profiles (test U) was made on 2026-12-09 and 10 and succeeded (above), so P-bis, the "bell",
B+R and the three untrue answers below are abandoned, not only "not built". The rest of this section stays as the record of what was studied
and measured on 2026-12-01.

On Ubuntu 26.04 AppArmor restricts the unprivileged user namespaces (`kernel.apparmor_restrict_unprivileged_userns = 1`), so Chromium cannot make its
own inside the view as it does on Fedora.

- **The variant "P" is abandoned.** The rule for Ubuntu is **"equal to Flatpak, measured"**: the pages of an app with Chromium get what Flatpak gives
  them on the same machine, read from the real state of the processes, and not less.
- **What Flatpak gives, measured on 2026-12-01, one start** (the Ubuntu test VM, Ubuntu 26.04.1, kernel 7.0.0-44-generic, bubblewrap 0.11.1, the Chromium of Flathub
  158.0.8127.88): its renderers have a PID namespace of their own (one more level of `NSpid`) but **not** a network namespace of their own (the
  network namespace of the host); 2 seccomp filters in each renderer. **Correction (2026-12-10):** this holds for that Chromium on that day,
  not for every browser of Flathub. The Chrome of Flathub (159.0.8154.58, Ubuntu 24.04, 2026-12-09) gives its pages a PID **and** a network
  namespace of their own (only `lo`), with 2 seccomp filters (`docs/bench-data/0010/sandbox-helper-2026-12-10/state/2404-state3-flatpak.txt`);
  the difference is not studied. Its second bwrap is started by `flatpak-portal`, enters as the owner of the
  PID namespace it joins (deduced from the owner of the new PID namespace, not seen: its arguments are in a descriptor), and its processes end in the app's inner user namespace as the normal user. `chrome://sandbox` says "Network namespaces:
  Yes" because the patch of Flathub sets that bit when `/.flatpak-info` says `sandbox=true`, without a check of the kernel (patch lines 1245-1253;
  the Spawn call asks for no `NoNetwork`, lines 971-973). (`docs/bench-data/0010/ubuntu-1-12/README.md`, test 1 and the afternoon parts A and C.)
- **So parity needs P-bis in the form with `--userns2`**, as Flatpak does (`flatpak run` passes `--userns`, `--userns2` and `--pidns`, Flatpak
  `common/flatpak-run.c:3879-3906` at `56e30d6`, read in the design §1.3; in the measure above its arguments were not visible, passed in a descriptor): a second bwrap nested in the view, started from outside the view (below), that enters through the user
  namespace that owns the view's PID namespace and switches to the app's inner user namespace, in a PID namespace of its own whose parent is the view's
  (`--userns <owner> --userns2 <app's> --pidns <view's> --unshare-pid` with `--proc /proc`; the whole form is in the requirement below).
- **Rule (normative): the second bwrap MUST use `--unshare-pid` with a `/proc` of its own PID namespace** (never the view's `/proc` bound in), and its
  test MUST fail if a process of the view is visible from it, or if `/proc/<pid>/environ`, `root` or `fd` of a process of the view can be opened. In a
  form that joins the view's PID namespace, reading those files of a process of the view succeeds (they are checked with `PTRACE_MODE_READ`,
  `fs/proc/base.c:1002`, 708-718, which Yama's scope 1 does not restrict), and with them the descriptors and the files of the view could be reached;
  that form is refused. Landlock's check of ptrace (all modes, `security/landlock/task.c:85-100`) would be a second barrier, not measured yet:
  **rule:** it MUST be measured with b2 (Brave with the prototype): in a test-only setup of the form that joins the view's PID namespace, with
  Panpak's Landlock on, reading `/proc/<pid>/environ`, `root` and `fd` of a process of the view must be refused (in the chosen form those processes
  are not visible, so the backstop is not reached).
- **Measured** with bare bwrap (without Panpak's Landlock and seccomp, on purpose: the barriers under them; the view of the Panpak builds ee8efe4 and 6c0ac32, 2026-12-01 14:35-15:53), 10 runs each: label `bwrap//&unpriv_bwrap`,
  `CapEff` 0, `NoNewPrivs` 1, only `lo`, 0 AppArmor refusals, uid and gid 1000 inside (`uid_map` and `gid_map` `1000 0 1`), one level of `NSpid`
  more than the view, and the processes of the view not visible (its own PID namespace). In a form that joins the view's PID namespace instead
  (a process of the view visible), `setns` to the view's mount namespace and to the outer user namespace are refused (EPERM) and `PTRACE_ATTACH` on a
  process of the view is refused (EPERM), but reading its `/proc/<pid>/environ` succeeds (the same user in the same user namespace).
  (`docs/bench-data/0010/ubuntu-1-12/README.md`, afternoon 2 and 3.)
- **Requirement: the launcher of the second bwrap is on the host side** (the "bell" of the maintainer's design of P-bis
  of 2026-12-01, a private note in Italian that is not in the repository; section numbers below are of that design). `--userns` and
  `--pidns` join namespaces, so the second bwrap cannot run under the view's filter (D2 keeps `setns` refused); it is started by the runtime
  outside the view. The requirements:
  - the outer stub stays alive for the apps with `inner_sandbox` (for the other apps nothing changes: no socket, no process, no `--info-fd`; §1.4);
  - one socket per start (`SOCK_SEQPACKET`), bound only in the view of that app and never in the reduced room of the second bwrap (§1.7);
  - two requests of a fixed shape, read and checked by a confined receiver, not by the outer stub (§1.7): start the zygote (at most 256 arguments of
    8 KiB each, 512 variables, 256 KiB in all; at most 16 descriptors, numbered 0-255, no duplicates, descriptor 3 present, never read), and set
    the OOM value of a process given by a `pidfd` (only 0-1000; the target's PID namespace must be a live zygote namespace of this app; the `pidfd`
    checked alive again after `/proc/<pid>/oom_score_adj` is opened; §1.9); limits on live zygotes, requests per minute, connections and time;
  - the room checks a zygote request before it runs anything (§1.7): `argv[1]` opened with `openat2(RESOLVE_BENEATH)` under the signed tree, an ELF
    file, run with `execveat` on that descriptor; `--type=zygote` among the arguments; `LD_PRELOAD`, `LD_AUDIT` and the `SBX_*` variables removed;
  - the caller is checked with `SO_PEERPIDFD`: its user namespace must be the app's inner one and its PID namespace the view's (§1.8);
  - nothing that the caller sends goes into the arguments of bwrap: they are a pure function of the plan, and the request travels in a sealed
    `memfd` (§1.6);
  - the handles of the namespaces come from bwrap's `--info-fd` and a `pidfd` of the view's first process, not from a PID number alone: the PID namespace
    from `PIDFD_GET_PID_NAMESPACE`, the outer user namespace as its owner (`NS_GET_USERNS`), the inner one accepted only if it differs from the
    outer one, its parent is the outer one and its owner is the user; otherwise the start is refused (§1.5). On a kernel without the `ioctl`s of
    the `pidfd` (before 6.11; Ubuntu 26.04 has them) the design opens `/proc/<pid>/ns/*` of that first process and then checks that the `pidfd` is still
    alive (§1.5 point 6);
  - the processes started by the second bwrap get Panpak's layers from the same functions as the inner stub: Landlock with a reduced access (no
    writable folder but `/tmp`, no socket, no network) and every scope, then Panpak's seccomp filter; descriptors closed before Landlock (§1.10);
  - the second bwrap's form: `--userns <outer> --userns2 <inner> --pidns <view's> --unshare-pid --unshare-net --unshare-ipc --die-with-parent
    --new-session --info-fd <n>`, a reduced room (system folders and the app's tree read-only; no data folder, home, `/dev/dri`, sockets) and
    `--proc /proc` of its own PID namespace (§1.6).
  The design MUST be reviewed as security code before any code is written; the measures it asks for (b0-fine, b-man, b2-b10, §7) are not made yet.
  How the browser ends its renderers (the scope of signals) stays open (below).
- **A cost of Ubuntu: a temporary, declared exception to D1.** D1 holds for the way H (Fedora and the systems that let Chromium make its own
  namespaces in the view). On Ubuntu, P-bis and B+R tell Chromium three things that are not true, decided by the maintainer on 2026-11-27 as "the
  smallest lie for the largest gain", until Ubuntu ships an AppArmor profile for Panpak:
  - `st_uid = 0` on `chrome-sandbox`, said only to the main process of the browser, by a small library of Panpak loaded into that process
    (`LD_PRELOAD`); it runs with the browser's own rights, so it widens nothing, and the room removes `LD_PRELOAD` from the zygote's environment, so
    it is never in the zygote or the renderers (the only code of Panpak in a process of Chromium, on Ubuntu only);
  - the greetings `ZYGOTE_BOOT` and `ZYGOTE_OK`, written by the room on descriptor 3 as Chromium's setuid helper would;
  - a real setuid bit, on a file of the user (so it gives no power: the owner is the user, and `no_new_privs` holds), only in a private folder
    that is mounted `nosuid` in the view.
  With them `chrome://sandbox` says less than the truth on Ubuntu (PID and network namespaces "No", "not adequately sandboxed"), never more; the
  real state is what `inspect` reads (D3). With an AppArmor profile for Panpak the exception goes away, and Ubuntu follows the way H. The
  exception is these three things: any further untrue answer to Chromium, or any other code of Panpak in its processes, needs a new decision.
- **B+R stays as the fallback of the same code** (the same room, without the second bwrap), for a system where the second bwrap fails before the
  `exec`.
- **The variant that stays in the outer user namespace of the view is discarded**, by the rule of the owner of a user namespace: a process in the
  parent user namespace whose effective uid is the owner of the child has every capability in the child, even with `CapEff` 0 (`security/commoncap.c`,
  `cap_capable_helper`, lines 92-96 of Linux v7.0). That variant put the second bwrap in the outer user namespace as uid 0 (the user on the host); in
  the run of 2026-12-01 its `PTRACE_ATTACH` on a process of the view was refused, and the kernel log has 10 AppArmor refusals of `sys_ptrace` for those runs
  (`apparmor="DENIED" ... capname="sys_ptrace"`, profile `unpriv_bwrap`): the barrier that held was AppArmor; that the user namespaces alone would not
  hold follows from the rule above and was not run (`docs/bench-data/0010/ubuntu-1-12/vm-pm2/sec-log.txt`).
- **Still open: how the browser ends its renderers** (Landlock, the scope of signals: a process in a signal-scoped domain can signal only processes
  of its own domain or of domains nested in it, and the renderers' domain is not nested in the browser's). The way of a common fence (one Landlock domain D0 shared by the view, under the browser's and the renderers' own
  domains) is discarded on Ubuntu 26.04: with D0 present, a rename of a file between two folders that the browser's domain allows fails with
  "Invalid cross-device link", and without D0 it succeeds (test R0, kernel 7.0.0-44-generic, Landlock ABI 8, one run each:
  `docs/bench-data/0010/ubuntu-1-12/README.md`, R0; raw `docs/bench-data/0010/ubuntu-1-12/vm-pm3/r0-out.txt`). The choice is for a later record.

## Consequences

- On Ubuntu the way is the one of the section "Ubuntu" above: way 1 (2026-12-09), with the sandbox helper (2026-12-10). Panpak gets a second
  static program, `/usr/libexec/panpak/sandbox-helper` (only root and the accounts with an entry in the ACL of its folder and of the file may run it), and a file of AppArmor profiles,
  installed by the system package or by the dialog of the system permission (`pkexec`); `doctor` says whether they are there and loaded. The weekly CI test runs bubblewrap under the sandbox
  helper.
- The filter of the stub gets a second table of shapes, chosen by the permission. The text of PANPAK-FORMAT.md is written (§3.1.13, §9.10, and §9.8
  that points to them); the pull request of the code changes with it: THREAT-MODEL.md §3 (the text on seccomp) and KL-9, KL-10, KL-11 (user namespaces, writes to `/proc`), and the install text of
  the permission in `panpak-core/src/permissions.rs`, with the sentence and the detail approved on 2026-12-09 (`PANPAK-FORMAT.md` §3.1.13).
- The socket supervisor (seccomp-notify, IPv4/IPv6/netlink only in the network namespace of the view) is the next step to remove the cost of H4;
  S7, S8 and S10 test it.
- Every new Chromium shape is a change of the table with its test, and the weekly CI test is what sees it first.

## Alternatives that were not chosen
See D1 (room by subtraction with a lie, N+, double bubblewrap, `--no-sandbox`) and, for Ubuntu, the variant "P" and the variant that stays in
the outer user namespace (section "Ubuntu").

## Sources
- Decisions: the maintainer, 2026-11-30 (D1-D7), 2026-12-01 (Ubuntu), 2026-12-09 (way 1) and 2026-12-10 (the sandbox helper, whole labels,
  the name, the dialogs, the `pkexec` fallback), 2026-12-14 (the case of a tracer without a profile accepted as a limit, the group
  `panpak`), 2026-12-15 (the ACL of the folder and of the file instead of the group, the second sentence of the variant dialog).
- Measures of the sandbox helper: `docs/bench-data/0010/sandbox-helper-2026-12-10/README.md`; who may run it:
  `docs/bench-data/0010/sandbox-helper-acl-2026-12-15/README.md`.
- Measures: the files of the table of D7 and of the section "Ubuntu", in `docs/bench-data/0010/`. Not published: the designs of the maintainer
  (private notes in Italian: the design of P-bis, the earlier drafts of this record), and the raw files that the cited files name but the record does
  not cite.
- Chromium source (GitHub mirror, main, read 2026-12-01): `sandbox/linux/services/namespace_sandbox.cc` (`ns_types(CLONE_NEWUSER | CLONE_NEWPID |
  CLONE_NEWNET)`, `ForkInNewPidNamespace`), `sandbox/linux/services/credentials.cc` (`CanCreateProcessInNewUserNS`: `clone(CLONE_NEWUSER | SIGCHLD)` and
  `unshare(CLONE_NEWUSER)`; `ChrootToSafeEmptyDir`: `chroot("/proc/self/fdinfo/")` in a child of `clone(CLONE_FS | SIGCHLD [| CLONE_VM | CLONE_VFORK |
  CLONE_SETTLS])`), `sandbox/policy/linux/sandbox_linux.cc` (`EngageNamespaceSandboxInternal`), `base/process/memory_linux.cc` (`AdjustOOMScore`),
  `content/browser/zygote_host/zygote_host_impl_linux.cc`. Electron: `shell/app/electron_main_delegate.cc` (`ELECTRON_DISABLE_SANDBOX` turns into
  `--no-sandbox`); Zulip `app/main/index.ts:84` (`sandbox: false`).
- Chromium source (GitHub mirror, main, read 2026-12-10; the tag of Chrome 159 not checked): `chrome/browser/ui/webui/sandbox/sandbox_internals_ui.cc:53-57`
  (`yamaNonbroker` = `kYama` and not `kUserNS`), `chrome/browser/resources/sandbox_internals/sandbox_internals.ts:168-177`,
  `sandbox/policy/linux/sandbox_linux.cc:240-241,259` (`kUserNS` when the process is in a new user namespace; `kYama`).
- GitHub runners: actions/runner-images issues 10443 and 12096, PR 11489 (not merged), issue 14748 (`ubuntu-latest` to 26.04).
- Chromium's guidance for Ubuntu: `docs/security/apparmor-userns-restrictions.md`.
- Linux v7.0 (`torvalds/linux` at the tag): `security/commoncap.c:81-82,92-96`, `security/yama/yama_lsm.c:364-367`, `kernel/ptrace.c:268-272,324,342-343`.
- Flathub `org.chromium.Chromium` at `5d82b1812ee30817afc636d65dfcf07e10e19bc1`: `patches/chromium/flatpak-Add-initial-sandbox-support.patch`.
