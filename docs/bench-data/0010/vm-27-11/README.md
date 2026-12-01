# Session on the VMs, 2026-11-27 (local; not in the repository)

Authorised for this session by the owner: one VM at a time (VM A = `silverblue-panpak`, VM B = `silverblue-flatpak`, `virsh list` empty before each start and at the end); VM A: only `sudo -n /usr/local/sbin/panpak-avc` and `flatpak --user install flathub com.brave.Browser`; VM B: `flatpak --user install flathub org.gnome.Loupe`; deletions only inside `~/panpak-bench` (none made). Both VMs are off at the end (`virsh list` empty, checked).
Machine: Fedora Linux 45.20261119.1 Silverblue, kernel 7.3.4-300.fc45, 4 CPUs, about 5.9 GiB, on both VMs (same as `h3h7-20261127/README.md`). Test binaries: branch `e-h-filter`, commit 9080f9d (local, never published): panpak `9ef44d92…`, panpak-stub `d16544c4…` (checked on VM A). Main binaries (S6, W): `bin-main` as in H1/H2.
Files: `vm-A/out/sesta/` (S1, S2, S3, S4, S5, S9, H7), `vm-A/out/s6w/` (S6 host and Panpak, W1, W2, W3), `vm-A/out/h3h5-hostile-test2.txt` (H3-H6 again), `vm-A/out/flatpak/` (the plan and sizes before the Flatpak install), `vm-B/out/s6w/` (S6 Flatpak), `vm-B/out/flatpak-s6/`, scripts `sesta.py`, `s6w.py`, `h1h2.py` (the versions that ran), `s6-images-sources.txt`, `glycin-in-packages.md` (no VM). SELinux: `vm-A/base-avc.txt` and `vm-A/after-avc.txt` (both `<no matches>` since the boot at 10:39:45: **0 new denials**).
Rule followed: no step failed in a way that asked for a tweak; two methods had limits that were not corrected (S1, W2), written below.

## H3-H6 again with the new binaries (`vm-A/out/h3h5-hostile-test2.txt`)
- H3: 6 refusals of 6 (clone NEWUSER|NEWNS, unshare NEWNET, mount, NETLINK_NETFILTER, raw INET socket, IPT_SO_SET_REPLACE) + extras refused; the control (IPV6_TCLASS) succeeded.
- H4 (as before): dummy, veth and pfifo on `lo` in the new network namespace **succeed**; netem `EINVAL`; netfilter, generic, xfrm, raw, packet sockets refused. Writing `uid_map` from inside the new namespace is refused (`EPERM`), as before.
- **H5, `/proc/sys`: `ip_forward` of the new network namespace is now `EROFS` (it succeeded with the earlier test binaries)**; the other sysctl files: `EACCES`; the global ones were 0 writes before and are 0 now. So the read-only mount of `/proc/sys` does what the sixth pass said. `/proc/<child>/mem` written by the parent: still succeeds; `/proc/<sibling>/mem`: refused (Yama = 1).

## S1: sockets of Brave by network namespace (`vm-A/out/sesta/s1-sockets/s1-result.txt`)
- **Created in another network namespace: 0 IPv4, 0 IPv6, 0 netlink** among the calls the script could attribute (criterion S1: 0). The calls seen in another namespace are 15 `socketpair(AF_UNIX)`.
- **Limit of the method, not corrected:** 230 of the 275 socket calls (84%) could not be attributed (`unknown`): `strace -f` prints thread ids, and the script looked up only process ids, so the calls of threads of a process are not matched. 47 of the 48 IPv4 calls and all 39 IPv6 calls are in that group; they are presumably the browser's own network threads in the view's namespace, but the data does not show it. **S1 is therefore not proved: 0 of the attributed ones, 84% not attributed.** A second try would need the thread-to-process map; not made (rule).

## S2: `oom_score_adj` (`vm-A/out/sesta/s2-result.txt`)
- Before (test binaries dd43c93, no `Truncate`): 23 `creat("/proc/<pid>/oom_score_adj")` calls returned **EACCES**; every Brave process had `oom_score_adj` 0 (15 renderers, 3 zygotes, GPU, 2 utility, main).
- After (9080f9d, with `Truncate`): the `creat` calls succeed; **renderers 300 (15 of 15), GPU and utility processes 200, main and zygotes 0**. This is the value Flatpak gives to renderers in the earlier measure (200 there) and above it; the hypothesis of the sixth pass (§3) is **confirmed**: the missing right was `TRUNCATE`.

## S3: `capset` (`vm-A/out/sesta/s3-capset/s3-result.txt`)
Callers (`strace -f -e capset,capget -v`): bwrap (3 calls), the browser main, zygotes, GPU and renderers. Every call sets effective = permitted = inheritable = 0 ("drops everything") **except one by a zygote that keeps only `CAP_SYS_ADMIN`** (then another call by the same process drops everything). No call adds anything; criterion S3 (only reductions; list of callers): met for the calls seen (the log is truncated in the result file at 3000 characters in my read; the whole file is in the folder).

## S4
`ptrace_scope` is 1. **Not done**: changing it needs root (`vm-A/out/sesta/s4-result.txt`).

## S5: cost of Brave's sandbox, four cases alternated, 20 rounds after a warm-up (`vm-A/out/sesta/s5/`)
Load average of the VM before the series: 0.08 (host 0.21; nothing else was run on the host; not annotated per run). First window = first `page` target listed (a proxy).
| Case | median first window | quartiles | min-max |
|---|---|---|---|
| native, with sandbox | 0.405 s | 0.396-0.413 | 0.384-0.442 |
| native, `--no-sandbox` | 0.372 s | 0.369-0.375 | 0.356-0.387 |
| Panpak (test binaries), with sandbox | 0.482 s | 0.475-0.486 | 0.467-0.507 |
| Panpak (test binaries), `--no-sandbox` | 0.443 s | 0.436-0.453 | 0.424-0.464 |
- Cost of Chromium's sandbox: native +32.5 ms, in Panpak +39.5 ms. **The part that belongs to Panpak = +7.0 ms = +1.58% of the first window of Panpak without sandbox. Criterion S5 was <= 1%: NOT met** (n = 20 per case, one series; the spread of each case is 0.03-0.04 s between quartile ends, so +7 ms is inside the spread but the medians' quartile ranges do not overlap across cases).

## S9: `/proc/sys` read-only does not stop the start (`vm-A/out/sesta/s9/s9-result.txt`)
Brave 10 of 10, Firefox 10 of 10, Zulip 10 of 10, the hostile probe 10 of 10 (it runs its tests and ends by itself). **Only two non-browser apps (Zulip and the probe), not three** as planned: no other app was converted again with the new binaries.

## H7, three formats of the same Brave on the same VM, alternated, 20 rounds after a warm-up per format (`vm-A/out/sesta/h7b/`)
Same program: native `tree/brave` and the Flatpak `files/brave/brave` have the same sha256 `8b8e3765…` (338132288 bytes, "Brave Browser 158.1.100.59"; `binaries.txt`). The Panpak copy is packed from the native tree (not re-hashed after install). Load before: VM 0.00 0.13 0.82; the host load rose to about 2.8 while the VM ran (it is the VM itself); no other work on the host. Disk cache warm in every run (not dropped). Brave restores the 10 tabs of the previous run, closed before the new ones (10 in all 60 runs).
| | native | Flatpak | Panpak (test binaries, sandbox on) |
|---|---|---|---|
| first window (s), median (quartiles) | 0.474 (0.467-0.481) | 0.786 (0.770-0.835) | 0.481 (0.471-0.489) |
| piece 1, command to browser process (s) | -0.004 (noise: `starttime` is in 10 ms steps) | 0.084 | 0.022 |
| piece 2, Chromium's first non-empty paint (ms) | 661 (647-667) | 765 (749-810), n = 19 | 639 (626-645), n = 19 |
| new tab (ms, 200 values) | 84.0 | 93.5 | 82.2 |
| memory, 10 tabs, PSS (MB) | 579.4 | 590.8 | 535.6 |
| processes (first run) | 19 | 18 | 19 |
- Panpak against native: first window **+1.5%**, paint -3.3%, new tab -2.1%, memory **-7.6%** (the memory difference is **not explained**: not examined). Panpak against Flatpak: first window **-38.8%** (this repeats the -39.5% of the earlier, non-comparable measure: now on the same VM, the same day, alternated), paint -16.5%, new tab -12.1%, memory -9.3%.
- Limits: n = 1 series of 20 per format; first window is the proxy; piece 1 of the native case is negative by clock resolution, so piece 1 has an error of about 10 ms; `data:` pages; the histogram was missing in one run each for Flatpak and Panpak (n = 19).
- These tables may now be read as a three-format comparison on one VM; the owner decides what is published.

## S6: glycin (`vm-A/out/s6w/s6-*.txt`, `vm-B/out/s6w/s6-flatpak.txt`; the same probe `glyprobe.py` loads 7 images through libglycin and prints the processes it started)
| | Loader processes | Seccomp filters | Memory limit | Loaded |
|---|---|---|---|---|
| Host (no Panpak), glycin 2.2.6 | `bwrap --unshare-all …` (tree of two bwrap per loader); the inner one has `NSpid` with 1 | 1 (in the inner), 0 in the outer | `RLIMIT_AS` about 8.5 GB | AVIF, JPEG, JXL, PNG, SVG, WebP; **HEIC failed** ("NoMatchingDecoderInstalled") |
| Flatpak (VM B, Loupe runtime) | `flatpak-spawn --sandbox --watch-bus … prlimit --as=8552910028 /usr/libexec/glycin-loaders/2+/glycin-<loader>` | 1 | `prlimit --as` about 8.5 GB | all 7, **HEIC loaded** (the GNOME runtime has a decoder) |
| **Panpak, main binaries (today)** | the loaders directly (`/usr/libexec/glycin-loaders/2+/glycin-image-rs`, `-jxl`, `-svg`, `-heif`), no bwrap | 1 (Panpak's) | **unlimited** | AVIF, JPEG, JXL, PNG, SVG, WebP; **HEIC failed** as on the host |
- Panpak's stderr shows: `ERROR glycin_core::sandbox: Unable to list root directory (/): Permission denied` and `WARNING: Glycin running without sandbox. Bubblewrap (bwrap) doesn't work in the environment.` (**the warning is seen now**).
- "Can the loader see the home": not shown. `/proc/<pid>/root/home` was refused (`EACCES`) from the probe in the view; the check is an inference from the shared root, not proved. On the host, the inner bwrap's root has no home; in the Panpak view the loader shares the view's root.
- **Row "Panpak with the engine": not run** (the engine does not exist). **HEIC**: the loader fails on this Fedora host without Panpak too (no HEVC decoder installed); in Flatpak it loads. So 6 of 7 formats load on Panpak, as on the host; HEIC is a point where Panpak (as the host library) is behind Flatpak, for a reason that is not the sandbox.
- Time to load, a JPEG: host 19.7 ms; Panpak 7.2 ms; Flatpak 183 ms (first calls include starting the loader; one run each; not a comparison).

## W1, W2, W3: WebKitGTK (`vm-A/out/s6w/w*`; `webprobe.py`, GTK 4 / WebKit 6.0, 5 runs x (local page, network page))
- W3: on this Fedora 45 host: `webkitgtk6.0 2.54.2` and `webkit2gtk4.1 2.54.2`; `WebKitWebProcess` and `WebKitNetworkProcess` in `/usr/libexec/webkitgtk-6.0/` and `/usr/libexec/webkit2gtk-4.1/`. Also `glycin-loaders/libs 2.2.6`, `gnome-desktop3/4 51.0`, `glycin-thumbnailer`, `glycin-gtk4-libs`. The loader folder name is `2+` (seen in the Panpak processes' paths).
- **W1, host (no Panpak): the local page loads 5 of 5**; the network page loaded with no title in several runs ("title: None", one "load failed: Connection terminated unexpectedly"): 6 of 10 pages had a title; not examined. The web process runs in `bwrap` with 1 seccomp filter and no home; **the network process has 0 filters and sees the home** (as the source of WebKit says: not confined).
- **W1, Panpak (main binaries, no switch): 0 of 10. The app aborts (exit 134, SIGABRT) at start, before any page: `bwrap: No permissions to create a new namespace…` followed by `** (process:2): ERROR **: Failed to fully launch dbus-proxy: Processo figlio uscito con codice 1`.** In 5 of 5 runs of the local page (the network runs show the same). So what fails first is the **launch of WebKit's `xdg-dbus-proxy` through bubblewrap**, not "Unable to spawn a new child process" for the web process as the documents and the notes say (that message was read in the source, not seen). The documents (KL-9, KL-32 context, COMPATIBILITY) say "the web processes do not start": the observed fact is that **the whole app aborts at start**. A correction of the wording is advisable.
- **W2, with `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1`, Panpak (a measure, not a solution): the local page loads 5 of 5 and the network page 4 of 5 (9 of 10 with a title).** Both the web process and the network process run. **Their seccomp filters were not recorded** (my probe raised an error reading `/proc/<pid>/root/home` before it printed the status; not corrected): so the planned check "`Seccomp_filters` = 1 (only Panpak's)" **was not obtained**. W2 therefore shows only that WebKit runs in the view when its own sandbox is off.
- **W4: not run** (needs the engine and the profile "pages").

## Things I did and did not do
- Not done: S4 (needs root); S1 not proved (84% unattributed); W2's filters not recorded; the engine rows of S6 and W4; three non-browser apps for S9 (two).
- Network and installs: VM A got the user remote `flathub` (it had none; added for the user only, logged in `vm-A/out/flatpak/events.log`) and `com.brave.Browser` 1.100.59 with `org.freedesktop.Platform//25.08` and extensions (plan written before: app 236.7 MB download, 539.3 MB installed; runtime about 260 MB / 671 MB; actual installed after: Brave 539.3 MB, Platform 670.9 MB, GL.default 462.0 + 462.1 MB, codecs-extra 43.4 MB; free space on `/var/home` 32 GB before, 30 GB after). VM B got `org.gnome.Loupe` and `org.gnome.Loupe.Locale` (6.8 + 8.7 MB; the GNOME 51 runtime was already there).
- Images: HEIC from libheif v1.23.7, JXL from libjxl/testdata (see `s6-images-sources.txt`).

## To remove by hand (nothing deleted by me)
- **VM A:** `~/panpak-bench/h1h2/` (now with `bin-test2/`, `home-test2/`, `native-home/`, `s6-images/`, `s6w/`, `s6w-trees/`, `sesta.py`, `s6w.py`, `h1h2.py.before-sesta`, `out/sesta`, `out/s6w`, `out/flatpak`), `~/panpak-bench/e0/`; apps `org.panpaktest.*` (Brave, Firefox, Zulip, Probe, Glyprobe, Webprobe) in the three isolated homes; the Flatpak `com.brave.Browser` with its runtime and extensions and the user remote `flathub` (`flatpak --user uninstall`, `flatpak --user remote-delete flathub`); `/etc/sudoers.d/panpak-avc` and `/usr/local/sbin/panpak-avc`.
- **VM B:** `~/panpak-bench/e0/`, `~/panpak-bench/h1h2/` (now with `s6w/`, `s6-images/`, `out/s6w`, `out/flatpak-s6`, `h1h2.py.before-sesta`), the Flatpak apps Zulip, Brave, Firefox and Loupe (`org.gnome.Loupe`, `.Locale`) with their data and runtimes, `/home/user/sudoers-panpak-bench`.
- **Host:** `designs/h3h7/hostbase/`, `designs/h1h2/fake/`, `~/.claude/scratch-sums` (refused by `clean.py`: outside its roots), the test binaries `tonight/e-h-filter-bin/` and `tonight/e-h-filter-bin2/` if no longer needed, the local branch `e-h-filter` (never published).
