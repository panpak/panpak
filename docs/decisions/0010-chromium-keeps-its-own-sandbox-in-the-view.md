# 0010. Apps with Chromium keep their own sandbox inside the view (`inner_sandbox = "chromium"`)

- Status: proposed
- Date: 2026-11-30 (decisions D1-D7), 2026-12-01 (text, and the part on Ubuntu)
- Pull requests: this record only; no code yet

Decisions of the maintainer of 2026-11-30 (D1-D7) and 2026-12-01 (Ubuntu). The measures are on the maintainer's test machines; their raw files are not
in the repository, and each number below names its file in the maintainer's results folder (`results/...`).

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
- double bubblewrap (bwrap inside the view): needs mount and pivot_root, which the view must keep refusing;
- `--no-sandbox` alone: below Flatpak.

**D2. A permission with a closed, public list of values: `inner_sandbox = "chromium"`.** It opens only these exact shapes, and only for that app:
- `clone` without namespace flags; `clone` with `CLONE_NEWUSER`; with `CLONE_NEWUSER|CLONE_NEWPID|CLONE_NEWNET`; with `CLONE_NEWPID`;
- `unshare` with `CLONE_NEWUSER` only, or with no flag;
- `chroot`;
- writing files of `/proc` with truncation (Landlock `Truncate` on `/proc`: `oom_score_adj` through `creat`).

Mounts, `setns` and the other namespaces stay refused. A new value of the list arrives only with its shapes and its test.
The short-lived child that does the `chroot` (`ChrootToSafeEmptyDir` in Chromium's `credentials.cc`) is made by
`clone(CLONE_VM | CLONE_FS | CLONE_VFORK | CLONE_SETTLS | SIGCHLD)`: that exact shape is in the list too (maintainer, 2026-12-01).

*The table of the shapes* (one row per shape; each row gets one test of the filter: the shape passes with the permission and is refused without it):

| Shape | Who makes it in Chromium | Proof (H2, Brave 1.100.59, 10 pages, build dd43c93, VM A, 2026-11-27) |
|---|---|---|
| `clone` without namespace flags (fork, `CLONE_VM\|CLONE_VFORK` spawn) | browser, zygote, helpers | 30 fork-like clones (`README.md:33`); 6 `CLONE_VM\|CLONE_VFORK\|SIGCHLD` (`results/h1h2-20261127/out/h2-brave/strace.log`) |
| `clone(CLONE_VM\|CLONE_FS\|CLONE_VFORK\|CLONE_SETTLS\|SIGCHLD)` | the process that engages the sandbox (`DropFileSystemAccess`), for the short-lived child that does the `chroot` | `strace.log:130`, then its child `chroot("/proc/self/fdinfo/") = 0` at `:131` |
| `clone(CLONE_NEWUSER\|SIGCHLD)` | `CanCreateProcessInNewUserNS` (the test before the sandbox) | 1 (`results/h1h2-20261127/README.md:35-40`) |
| `clone(CLONE_NEWUSER\|CLONE_NEWPID\|CLONE_NEWNET\|SIGCHLD)` | the browser, to start the zygote | 1 (same) |
| `clone(CLONE_NEWPID\|SIGCHLD)` | the zygote, one PID namespace per child | 14 (same) |
| `unshare(CLONE_NEWUSER)` | `MoveToNewUserNS` in the engaging of the sandbox | 2 (same) |
| `chroot` | the child above | 1 (`strace.log:131`) |
| write of `/proc/<pid>/oom_score_adj` with truncation (`creat`) | the browser, for its children | S2: refused without Landlock `Truncate`, renderers at 300 with it (`results/vm-27-11/README.md:18-19`) |

**D3. Verification from the real state of the processes.** `inspect` on two levels: "Web page protection: on" / "partial"; in the
details "the app uses its own inner sandbox (Chromium), verified" (English texts here; the Italian ones go to `po/it.po` with the code, and all the
texts are approved by the maintainer before they are merged). The check reads `/proc/<pid>/status` (seccomp filters, NSpid) of the app's
processes, not what Chromium says.

**D4. If the sandbox does not come on, the app does not start.** A window: "The web page protection of {name} did not turn on. A Panpak update is
needed", buttons "Cancel" (default) and "Start without protection"; the choice is for that start only; `inspect` then says
"Web page protection: off, chosen by the user". Apps that switched off the sandbox themselves (`sandbox: false` of their authors, as
Zulip) start "parziali" with no question.

**D5. Declared costs.**
- The network of the app's own network namespace can be administered (H4: dummy, veth, pfifo on `lo` succeed in the new namespace, `results/h3h7-20261127/README.md:20-22`; the surface is the
  whole of `net/sched` and the interface types of the distribution). S1 (2026-12-01) confirmed that the socket supervisor is needed: a seccomp filter cannot
  tell the namespace of the view from Chromium's own, and Chromium needs IPv4, IPv6 and netlink sockets in the view; it also showed that refusing them in
  Chromium's own namespaces breaks nothing (0 such sockets). This cost stays declared until the supervisor exists (`results/s1-1-12/README.md`).
- `/proc/<child>/mem` is writable by its parent (Yama `ptrace_scope = 1`; a sibling's is refused; H5, `results/h3h7-20261127/README.md`).
- Chromium's GPU sandbox: to verify on real hardware (`Sandboxed: false` in the VM with virgl, also native).

**D6. Maintenance.**
- A weekly test in CI with Chrome stable and beta, and Electron stable, beta and the oldest supported.
- `doctor` recognises Chromium's fatal messages (for example the SUID helper message).
- One table of the shapes, with one test per shape.
- Checked before writing this (2026-12-01, research report; Sources): in about five years no commit changed which `clone`/`unshare` flags or `chroot`
  the namespace sandbox uses (`namespace_sandbox.cc` 6 commits, `namespace_utils.cc` 3, `credentials.cc` 13 since 2021-12, none on the flags;
  the last change near them is 2021-09, the MSan guard of the chroot clone; counted by a research agent on 2026-12-01, its report is not kept in a file). Rating: rare. To read first if it changes: the 2026 commits on
  `sandbox/policy/linux/sandbox_linux.cc` (OnDeviceModelExecution sandbox).
- GitHub runners: `ubuntu-24.04` (and, by inference, `ubuntu-latest`, now 26.04) restrict unprivileged user namespaces through AppArmor
  (`kernel.apparmor_restrict_unprivileged_userns`); a job step `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` lifts it (the CI of
  Panpak already does it, `.github/workflows/ci.yml`); a container job cannot. No hosted Fedora runner exists (RHEL only on paid larger runners).
  So the weekly test runs on an Ubuntu runner with the sysctl step, and a Fedora run on the VM (or a self-hosted runner) when a release is near.

**D7. The numbers** (all on virtual machines: Fedora Silverblue 45, kernel 7.3.4, 4 vCPU, about 5.9 GiB; test builds of branch e-h-filter, never
published: dd43c93 without Truncate, 9080f9d with Truncate and read-only `/proc/sys`; each number with the build it was measured on):

| What | Number | Build | File |
|---|---|---|---|
| H1: Brave starts with its sandbox in the view | 10 of 10; `chrome://sandbox`: Namespace, PID and network namespaces, Seccomp-BPF, TSYNC, "adequately sandboxed"; renderers 2 seccomp filters | dd43c93 | `results/h1h2-20261127/README.md:18` |
| H1: Brave on main without the permission | 0 of 1 (fatal SUID helper message) | main ee58ce5 (`results/h3h7-20261127/README.md:4`) | same, `:19,22` |
| H1: Zulip | 10 of 10; its renderer has 1 filter and `--no-sandbox` (Zulip 5.14.3 sets `sandbox: false`) | dd43c93 | same, `:20,23` |
| H2: system calls (Brave, 10 pages) | clone NEWUSER\|NEWPID\|NEWNET 1, NEWPID 14, NEWUSER 1, unshare NEWUSER 2, chroot 1; setns and mount 0 (Zulip, 1 page: one clone with 7 namespaces refused with EPERM, its glycin) | dd43c93, 2026-11-27 | same, `:28-44` |
| H7, three series: first window (median) | native 0.480 s (0.450-0.507), Flatpak 0.786 s (0.700-1.208), Panpak 0.481 s (0.454-0.560): Panpak +0.2% against native, -38.8% against Flatpak; 3 series of 20 rounds | 9080f9d (inferred), 2026-11-27 | `results/vm-27-11-b/three-series.txt:13-15,34` |
| H7: new tab (median of the three medians per series, each over all tabs) | native 85.1 ms, Flatpak 92.9 ms, Panpak 82.2 ms (ranges 48.1-149.2, 64.9-150.6, 48.5-130.0 ms) | 9080f9d (inferred: same machine and harness as S2) | `results/vm-27-11-b/README.md:21`, `three-series.txt:25-27` |
| H7: memory PSS, 10 tabs (series 2 and 3) | Panpak 526.3 MB, native 546.9 MB: -3.8%; Flatpak 548.65 MB: -4.1% (medians of series 2 and 3; the range of Panpak over all three series, series 1 included, is 523.9-538.8);  the difference is file-backed pages, cause not tested | 9080f9d (inferred) | `results/vm-27-11-b/README.md:9`, `three-series.txt:28-32` (that README says -4.0%, from series 2 alone) |
| S5: Panpak's part of the cost of the sandbox | +7.0 / +7.5 / +8.0 ms per series (median 7.5 ms), +1.58-1.81% of the first window of Panpak without Chromium's sandbox (0.438-0.443 s), +1.46-1.67% of the one with it (about 0.48 s); criterion "<= 1%" not met in any series and dropped by the maintainer (2026-11-27) | 9080f9d (inferred) | `results/vm-27-11-b/three-series.txt:2-9`; the decision: `designs/adr-draft-12a-chromium-sandbox-in-the-view.md:106-107` |
| G: GPU (virgl) | native, Flatpak and Panpak all accelerated; 10 of 10 starts, sandbox adequate; WebGL frames in 4 s, cold/warm medians: native 230/246, Flatpak 244/246, Panpak 246/245 (10 starts per variant and mode; wide ranges, for example cold 168-247 for Flatpak, single low starts under load: the load before a start was 0.49-4.20, above the rule of 0.5 of the measures); 0 refused calls on `/dev/dri` (one trace of 25 s) | dd43c93 | `results/vm-a-gpu-28-11/README.md:20-47` |
| G: `chrome://gpu` | `Sandboxed: false` in native, Flatpak and Panpak (to check on real hardware) | dd43c93 | same, `:90` |
| OOM with Truncate (S2) | before: 23 `creat` refused, all processes at 0; after: renderers 300 (15 of 15), GPU and utility 200 | dd43c93 / 9080f9d | `results/vm-27-11/README.md:18-19` |
| OOM with the GPU on | 3 of 3 starts: renderers 300, GPU and utility 200, main and zygotes 0; 0 refused writes | 9080f9d | `results/vm-a-gpu-28-11/README.md:97-100` |
| Flatpak, same check | renderers and helper zygote 200, main and GPU 0 (VM B, n = 1: not the same VM as the Panpak rows) | Brave of Flathub (version not written in the file) | `results/h3h7-20261127/README.md:33` |
| S1: sockets in Chromium's own network namespaces | 0 IPv4, 0 IPv6, 0 netlink; 65 `socketpair(AF_UNIX)`; 0 calls without a namespace (in the view: 58 IPv4, 50 IPv6, 5 netlink); VM A from its base of 2026-11-29, n = 1 | 9080f9d | `results/s1-1-12/README.md` |

Warnings: measures on VMs (2026-11-27: H1, H2, H7, S5, S2; 2026-11-28: G, OOM with the GPU; 2026-12-01: S1), n = 1 series per row unless written; the build of H7 and S5 is not written in their files and is inferred (same machine and harness as S2, variant "test2"); MB of PSS as the files give it; the two VMs are not identical; earlier comparisons across VMs
(`results/h3h7-20261127/README.md:57`, -39.5% etc.) are marked not publishable and are not used here.

## Ubuntu (2026-12-01)

On Ubuntu 26.04 AppArmor restricts the unprivileged user namespaces (`kernel.apparmor_restrict_unprivileged_userns = 1`), so Chromium cannot make its
own inside the view as it does on Fedora.

- **The variant "P" is abandoned.** The rule for Ubuntu is **"equal to Flatpak, measured"**: the pages of an app with Chromium get what Flatpak gives
  them on the same machine, read from the real state of the processes, and not less.
- **What Flatpak gives, measured on 2026-12-01, one start** (the Ubuntu test VM, Ubuntu 26.04.1, kernel 7.0.0-44-generic, bubblewrap 0.11.1, the Chromium of Flathub
  158.0.8127.88): its renderers have a PID namespace of their own (one more level of `NSpid`) but **not** a network namespace of their own (the
  network namespace of the host); 2 seccomp filters in each renderer. Its second bwrap is started by `flatpak-portal`, enters as the owner of the
  PID namespace it joins, and its processes end in the app's inner user namespace as the normal user. `chrome://sandbox` says "Network namespaces:
  Yes" because the patch of Flathub sets that bit when `/.flatpak-info` says `sandbox=true`, without a check of the kernel (patch lines 1245-1253;
  the Spawn call asks for no `NoNetwork`, lines 971-973). (`results/ubuntu-1-12/README.md`, test 1 and the afternoon parts A and C.)
- **So parity needs P-bis in the form with `--userns2`**, with the result Flatpak has (how Flatpak itself switches user namespace was not seen:
  its arguments are passed in a descriptor): a second bwrap nested in the view, that enters through the user namespace
  that owns the view's PID namespace and switches to the app's inner user namespace (`--userns <owner> --userns2 <app's> --pidns <view's>`). Measured
  with bare bwrap (without Panpak's Landlock and seccomp, on purpose: the barriers under them; the view of the Panpak builds ee8efe4 and 6c0ac32, 2026-12-01 14:35-15:53), 10 runs each: label `bwrap//&unpriv_bwrap`,
  `CapEff` 0, `NoNewPrivs` 1, only `lo`, 0 AppArmor refusals, uid and gid 1000 inside (`uid_map` and `gid_map` `1000 0 1`), one level of `NSpid`
  more than the view, and the processes of the view not visible (its own PID namespace). In a form that joins the view's PID namespace instead
  (a process of the view visible), `setns` to the view's mount namespace and to the outer user namespace are refused (EPERM) and `PTRACE_ATTACH` on a
  process of the view is refused (EPERM), but reading its `/proc/<pid>/environ` succeeds (the same user in the same user namespace).
  (`results/ubuntu-1-12/README.md`, afternoon 2 and 3.)
- **B+R stays as the fallback of the same code** (the same room, without the second bwrap), for a system where the second bwrap fails before the
  `exec`.
- **The variant that stays in the outer user namespace of the view is discarded**, by the rule of the owner of a user namespace: a process in the
  parent user namespace whose effective uid is the owner of the child has every capability in the child, even with `CapEff` 0 (`security/commoncap.c`,
  `cap_capable_helper`, lines 92-96 of Linux v7.0). That variant put the second bwrap in the outer user namespace as uid 0 (the user on the host); in
  the run of 2026-12-01 its `PTRACE_ATTACH` on a process of the view was refused, and the kernel log has 10 AppArmor refusals of `sys_ptrace` for those runs
  (`apparmor="DENIED" ... capname="sys_ptrace"`, profile `unpriv_bwrap`): the barrier that held was AppArmor; that the user namespaces alone would not
  hold follows from the rule above and was not run (`results/ubuntu-1-12/vm-pm2/sec-log.txt`).
- **Still open: how the browser ends its renderers** (Landlock, the scope of signals: a process in a signal-scoped domain can signal only processes
  of its own domain or of domains nested in it, and the renderers' domain is not nested in the browser's). The way of a common fence (one Landlock domain D0 shared by the view, under the browser's and the renderers' own
  domains) is discarded on Ubuntu 26.04: with D0 present, a rename of a file between two folders that the browser's domain allows fails with
  "Invalid cross-device link", and without D0 it succeeds (test R0, kernel 7.0.0-44-generic, Landlock ABI 8, one run each:
  `results/ubuntu-1-12/README.md`, R0; raw `results/ubuntu-1-12/vm-pm3/r0-out.txt`). The choice is for a later record.

## Consequences

- On Ubuntu the way is the one of the section "Ubuntu" below.
- The filter of the stub gets a second table of shapes, chosen by the permission; the threat model gets the declared costs of D5 and the permission's text.
- The socket supervisor (seccomp-notify, IPv4/IPv6/netlink only in the network namespace of the view) is the next step to remove the cost of H4;
  S7, S8 and S10 test it.
- Every new Chromium shape is a change of the table with its test, and the weekly CI test is what sees it first.

## Alternatives that were not chosen
See D1 (room by subtraction with a lie, N+, double bubblewrap, `--no-sandbox`) and, for Ubuntu, the variant "P" and the variant that stays in
the outer user namespace (section "Ubuntu").

## Sources
- Decisions: the maintainer, 2026-11-30 (D1-D7) and 2026-12-01 (Ubuntu).
- Measures: the files of the table of D7 and of the section "Ubuntu", in the maintainer's results folder (not in the repository).
- Chromium source (GitHub mirror, main, read 2026-12-01): `sandbox/linux/services/namespace_sandbox.cc` (`ns_types(CLONE_NEWUSER | CLONE_NEWPID |
  CLONE_NEWNET)`, `ForkInNewPidNamespace`), `sandbox/linux/services/credentials.cc` (`CanCreateProcessInNewUserNS`: `clone(CLONE_NEWUSER | SIGCHLD)` and
  `unshare(CLONE_NEWUSER)`; `ChrootToSafeEmptyDir`: `chroot("/proc/self/fdinfo/")` in a child of `clone(CLONE_FS | SIGCHLD [| CLONE_VM | CLONE_VFORK |
  CLONE_SETTLS])`), `sandbox/policy/linux/sandbox_linux.cc` (`EngageNamespaceSandboxInternal`), `base/process/memory_linux.cc` (`AdjustOOMScore`),
  `content/browser/zygote_host/zygote_host_impl_linux.cc`. Electron: `shell/app/electron_main_delegate.cc` (`ELECTRON_DISABLE_SANDBOX` turns into
  `--no-sandbox`); Zulip `app/main/index.ts:84` (`sandbox: false`).
- GitHub runners: actions/runner-images issues 10443 and 12096, PR 11489 (not merged), issue 14748 (`ubuntu-latest` to 26.04).
- Chromium's guidance for Ubuntu: `docs/security/apparmor-userns-restrictions.md`.
- Linux v7.0 (`torvalds/linux` at the tag): `security/commoncap.c:81-82,92-96`, `security/yama/yama_lsm.c:364-367`, `kernel/ptrace.c:268-272,324,342-343`.
- Flathub `org.chromium.Chromium` at `5d82b1812ee30817afc636d65dfcf07e10e19bc1`: `patches/chromium/flatpak-Add-initial-sandbox-support.patch`.
