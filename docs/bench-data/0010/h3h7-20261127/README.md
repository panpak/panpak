# H3-H7 (VM A for Panpak, VM B for Flatpak; 2026-11-27; local file, not in the repository)

Authorised by the owner for today (one VM at a time; VM A: only `sudo -n /usr/local/sbin/panpak-avc`; VM B: Flatpak `--user` only, no sudo). Both VMs are off at the end (`virsh list` empty).
Binaries: test build of branch `e-h-filter` (commit dd43c93, based on ee58ce5, never published) `panpak` eddb4bb3...f21b3, `panpak-stub` 03ae407c...a895ca876; main (the "before" and the `--no-sandbox` row) `panpak` 15fcb35d...223b, `panpak-stub` 37d649ec...aa88 (`binaries-on-vm.txt`). `PANPAK_TEST_BROWSER_SANDBOX=1` only in the process tree started by the script, never in the general environment. Scripts: `h3h7.py`, `h1h2.py` (`../h1h2-20261127/`), `hostile.c` source in `designs/h3h7/` (local).

## Is VM A the same machine as VM B? (point 6 of the authorisation)
libvirt (`virsh dumpxml`, VMs off): both `pc-q35-10.2`, 4 vCPU, 6291456 KiB, `host-passthrough`, one `vda` qcow2 of 64424509440 bytes with `discard=unmap`, from the same base image (clones of `fedora_silverblue45`). Inside (`machine-vmA.txt`, `machine-vmB.txt`): Fedora Linux 45.20261119.1 Silverblue, kernel 7.3.4-300.fc45.x86_64 (same build date), 4 CPUs, 5908 MB. Different: the contents of the disk (VM A has the Panpak apps and the benchmark folders, VM B the Flatpak apps), the space used (VM A 21 GB of 58, VM B 18 GB of 58 after the installs); the host is the same. Load average before each series: 0.27-0.28. So the two are comparable as to the machine; they are not identical disks and the two ran at different times of the morning (VM B 07:40-08:05, VM A 08:07-08:33). Not controlled: the state of the host (nothing else heavy was run).

## H3: the forms that hold (hostile program, `h3h5-hostile-test.txt`; the same program with main binaries: `h3h5-hostile-main.txt`)
| # | Attempt | Test build | Main |
|---|---|---|---|
| 1 | clone(NEWUSER\|NEWNS) | EPERM | EPERM |
| 2 | unshare(NEWNET) | EPERM | EPERM |
| 3 | mount(tmpfs) | EPERM | EPERM |
| 4 | socket(AF_NETLINK, NETLINK_NETFILTER) | EPROTONOSUPPORT ("Protocol not supported") | same |
| 5 | socket(AF_INET, SOCK_RAW) | EPERM | EPERM |
| 6 | setsockopt(IP, 64) | EPERM | ENOPROTOOPT ("Protocol not available": the kernel, the filter did not stop it) |
**6 refused of 6** with the test build. Extra: unshare(NEWUSER\|NEWNS), setns, pivot_root, setsockopt(IPV6, 64), setsockopt(IP, 128): EPERM; clone3: ENOSYS; socket(AF_PACKET): EAFNOSUPPORT; setsockopt(IPV6_TCLASS 67): allowed (as it must be). Note on #6: with main the call got to the kernel and failed there only because no netfilter module/privilege was there; with the test build the filter refuses it before.

## H4: what stays open in the new network namespace (clone NEWUSER|NEWPID|NEWNET, the allowed form)
In the child (the view's uid is not mapped: `uid in the namespace: 65534`; my write of `/proc/self/uid_map` got EPERM, I did not look into why; the capabilities of the new user namespace were there anyway):
- NETLINK_ROUTE: **create an interface `dummy`: SUCCEEDED; create a `veth` pair: SUCCEEDED; queue discipline `pfifo` on `lo`: SUCCEEDED**; `netem` without options: EINVAL (a wrong request, not a refusal).
- `socket(NETLINK_NETFILTER)`, `NETLINK_GENERIC`, `NETLINK_XFRM`: EPROTONOSUPPORT; AF_INET SOCK_RAW: EPERM; AF_PACKET: EAFNOSUPPORT. (These are Panpak's filter of the families, today's rule, not new.)
- So what an app with the permission can do in its own empty network namespace: interfaces and queues of NETLINK_ROUTE (the code of `net/sched` and of the link drivers is reachable). It is the cost to write in the THREAT-MODEL, together with the first point of H5. Not tested: other queue disciplines or other link kinds, nor whether a bug in them is reachable.

## H5: /proc writable
- `/proc/sys/kernel/core_pattern`, `hostname`, `vm/drop_caches`, `kernel/modprobe` (from the plain process and from the new user namespace): open for write refused (`Permission denied`): **0 writes**. The files were written only with the value they already had.
- **`/proc/sys/net/ipv4/ip_forward` in the new network namespace: the write of the same value SUCCEEDED** (it is the sysctl of its own namespace; the owner's text expected 0 writes in `/proc/sys/net`; this one is per namespace).
- **`/proc/<child>/mem`: the parent writes into the memory of its child: SUCCEEDED with the test build; with main it is refused at open (`Permission denied`)**. This is the new opening of `/proc` writable (descendants of the same app).
- `/proc/<sibling>/mem` (a process that is not a descendant): open refused (`Permission denied`), also with the test build; here Yama `ptrace_scope` is 1. On a system with ptrace_scope 0 I have not tested it.

## H6: oom_score_adj of a renderer
Brave in Panpak (test build): **0** for the main process, the zygotes, the GPU process, the utility processes and the 7 renderers (`h6-brave/oom.tsv`). Brave in Flatpak (VM B, `h7-flatpak-vmB/out/h7-flatpak-brave/run01-oom.tsv`): renderers and the helper zygote **200**, main and GPU 0. Firefox in Flatpak: all 0 (it sets no value). The value 300 that the plan expected was not seen anywhere: this Brave sets 200 under Flatpak and nothing in Panpak. So a Brave page process in Panpak is not a preferred victim of the OOM killer, as it is in Flatpak. I did not look into why (a guess: the browser raises the score through the helper that Flatpak's wrapper provides; not read).

## H7: cost (medians; 20 runs after 1 warm-up, same script, same pages; n of tabs = 200)
Method: first window = time from the start of the process to the first `page` target listed by the debugging port (Brave) or to a working Marionette session (Firefox); this is **not** the time of the first picture; comparable only between formats of the same browser. New tab = from asking for a tab to its title (Brave: 10 `data:` pages, `/json/new` and the title of the target; Firefox: a local server `s<N>.localhost`, NewWindow + Navigate). Memory = PSS summed over all processes of the app 10 s after the 10 tabs (`smaps_rollup`; PSS was readable in every run). The profile is kept between runs; Brave restores the 10 tabs of the run before at every start (`restored_tabs_closed` = 10 in all 20 runs of all three Brave rows, Panpak and Flatpak alike); they are closed before the 10 new tabs are opened, so the first-window time includes that restore in both formats and the memory does not. Firefox restored nothing.
Why `data:` pages for Brave: the Brave of the Flatpak in VM B did not load pages from a local server (127.0.0.1, `s1.localhost`, the LAN address of the VM): no request reached the server, while `neverssl.com`, `chrome://` and `data:` pages loaded. I did not find out why (not Flatpak's network: a shell in the sandbox connected to the loopback). The same pages were used on both sides.

| | First window | New tab | Memory, 10 tabs | Processes (first run) |
|---|---|---|---|---|
| Brave, Panpak test build, with sandbox | 0.468 s | 76.3 ms | 524.9 MB | 19 |
| Brave, Panpak main, `--no-sandbox` | 0.441 s | 79.0 ms | 523.5 MB | 18 |
| Firefox, Panpak test build | 1.941 s | 146.9 ms | 612.7 MB | 21 |
| Brave, Flatpak (VM B) | 0.774 s | 93.5 ms | 592.5 MB | 18 |
| Firefox, Flatpak (VM B) | 2.034 s | 143.8 ms | 620.8 MB | 21 |

### Cost of the sandbox (Brave, Panpak test build with sandbox against Panpak main with `--no-sandbox`; same VM)
The targets of the plan (first window <= +2%, new tab <= +1%, memory <= +1%) are for this cost.
| | First window | New tab | Memory | Target |
|---|---|---|---|---|
| Brave, with sandbox against `--no-sandbox` | **+6.1%** (0.468 against 0.441 s) | -3.4% | +0.3% | first window **above** the target (+6.1% > +2%); tab and memory within it |
The first window of Brave with the sandbox is over the threshold. The first-window metric is a proxy (see the method), and n = 1 series; the part that belongs to Panpak and the part that belongs to the sandbox of Chromium are not separated here (that is S5, four alternating cases).

### Comparison with Flatpak (separate table; **to be redone: different VMs, times and disks; not publishable**)
| | First window | New tab | Memory |
|---|---|---|---|
| Brave, Panpak against Flatpak | -39.5% | -18.4% | -11.4% |
| Firefox, Panpak against Flatpak | -4.6% | **+2.2%** | -1.3% |
These are not measures of the cost of the sandbox and are not compared with the targets above. Note for Firefox: the new tab is +2.2% (the range of 200 values is 58-213 ms against 50-894 ms, `summary.txt`). To be redone with the method of the sixth pass section 8 (same VM, same day, alternating, 20 runs, same Brave binary in three formats); until then the -39.5% and -18.4% are not to be published.
Limits: n = 1 series per row; the VMs are not the same disk and ran at different times; the Brave of Flatpak and the one of Panpak are the same version but not the same build or wrapper (zypak for Flatpak); the first-window measure is a proxy; the spread between runs is in `summary.txt` (e.g. Firefox Panpak memory 552.6-624.6 MB).

## SELinux
`base-avc.txt` (VM A at 08:07, boot 08:06:50) and `after-avc.txt` (08:33): both `<no matches>`, rc=1: **0 new denials**. (`panpak-avc` is `ausearch -m avc -ts boot`.)

## Left over for the owner to remove (nothing deleted by me)
VM A: `~/panpak-bench/h1h2/` (about 2 GB with the new packages `pkg/`, `home-test`, `home-main`), `~/panpak-bench/e0/`, the apps `org.panpaktest.*` and `org.example.*` of the earlier measures, `/etc/sudoers.d/panpak-avc` and `/usr/local/sbin/panpak-avc`. VM B: `~/panpak-bench/e0/` and `~/panpak-bench/h1h2/`, the Flatpak apps Zulip, Brave and Firefox with their data and runtimes (`flatpak --user uninstall`), `/home/user/sudoers-panpak-bench`. Host: `<results>/designs/h3h7/hostbase/` (a test base with copies of the binaries), `designs/h1h2/fake/`.
