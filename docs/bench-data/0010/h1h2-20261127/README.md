# H1 and H2: the sandbox of Chromium inside the view (VM A, 2026-11-27 morning; local file, not in the repository)

Machine: VM A `silverblue-panpak`, Fedora 45 Silverblue, kernel 7.3.4-300.fc45, GNOME Wayland, SELinux enforcing, Yama ptrace_scope 1. n = 1 series per row. Run by me alone (the owner away), with the permissions of the message of 2026-11-27: only VM A, only `sudo -n /usr/local/sbin/panpak-avc`.

## Binaries (hashes checked on the VM, `binaries-on-vm.txt`)
- Test build (branch `e-h-filter`, commit dd43c93, never published): `panpak` eddb4bb3079b39c658d126eee0b4bba379a3bc2b7d30001d100ba5704faf21b3, `panpak-stub` 03ae407c5869f84eb96b57f181e037fc8313ae86970082587404b3bc895ca876.
- Main (the "before" row): `panpak` 15fcb35d70b2c68162a9948712d0c177b3e1135fc05b847a290361225ede223b, `panpak-stub` 37d649ec6e0b6e9825f6bff1c3df0cae8d1961eb6078459687aa43593ae1aa88.
- strace 6.19 (the one of the host, copied to `~/panpak-bench/h1h2/strace/`; the VM has none).
- `PANPAK_TEST_BROWSER_SANDBOX=1` is set only in the environment of the process tree that the script starts (`session_env('test')` in `h1h2.py`); never in the general environment. The main rows run without it.

## How (exact commands: `h1h2.py`, `setup.log`, per-run `out/*/command.txt` for H2)
Two isolated HOMEs, `home-test` and `home-main`, each with its own `panpak install` of the packages (so each has the stub of its own build as runtime; hashes in `binaries-on-vm.txt`). Packages: Brave 1.100.59 (the tree of E0, packed with the stub of the variant); Zulip 5.14.3 converted from the AppImage with `--entry zulip` (the program itself: the AppRun, which adds `--no-sandbox`, is not used). Launch: `<home>/.local/share/panpak/bin/panpak-stub run <home>/.local/share/panpak/apps/<id>/current --remote-debugging-port=9223 --no-first-run`, no `--no-sandbox` (the command line of the Zulip main process was checked: `out/h1-zulip-test/run01-cmdline-main.txt`). Environment of the desktop session as in E0. Stop: SIGTERM to the main PID, 10 s; no SIGKILL was needed (`notes` of every series empty).
Order: `idle` (90 s without apps), `h1 brave main`, `h1 brave test` (10 starts), `h1 zulip main`, `h1 zulip test`, `h2 brave`, `h2 zulip`, `panpak-avc`.

## H1: starts
| App | Binaries | Starts OK | chrome://sandbox (starts 1 and 10) | Seccomp_filters / NSpid of the page processes (start 1) | Files outside the app home |
|---|---|---|---|---|---|
| Brave | test + variable | **10 of 10** | Layer 1 Sandbox: **Namespace**; PID namespaces **Yes**; Network namespaces **Yes**; Seccomp-BPF **Yes**; TSYNC Yes; Yama broker Yes, non-broker No; "You are adequately sandboxed." (identical at start 10) | renderers filters=2 (Panpak + Brave), NSpid 3 levels (`100 14 1`); zygotes filters=1 with NSpid in a namespace (`12`, `13 1`, `15 3`) | none by the app (see below) |
| Brave | main, no variable | **0 of 1** | no window | - | none by the app |
| Zulip | test + variable | **10 of 10** | **not read**: the debugging port answers but `/json/new` returns nothing that parses (`JSONDecodeError`), as in E0 | renderer: **filters=1, NSpid `151` (one level)**; zygotes filters=1 with NSpid in a namespace (`6`, `8 3`) | none by the app |
| Zulip | main, no variable | **0 of 1** | no window | - | none by the app |
- First error line of both main rows: `FATAL:sandbox/linux/suid/client/setuid_sandbox_host.cc:172 The SUID sandbox helper binary was found, but is not configured correctly. Rather than run without sandboxing I'm aborting now.` (`out/h1-*-main/run01.stderr`).
- Zulip, what the numbers say and do not say: the zygote processes are in their own PID namespace (the namespace sandbox starts), but the renderer has only Panpak's filter and no PID namespace of its own. Cause, read afterwards (no build, no new run): in the strace of H2 the `execve` of the renderer is `/proc/self/exe --type=renderer ... --no-sandbox --no-zygote ...` (`out/h2-zulip/strace.log`, pid 9759): the page process gets `--no-sandbox` for itself while the main process has none. The public source of Zulip 5.14.3 (`app/main/index.ts:84`, tag v5.14.3) has `sandbox: false` in the `webPreferences` of the window. Result: **partial, expected in every format** (it is the choice of the app, the same in Flatpak or AppImage); the namespace sandbox works for the zygotes and is not applied to the pages by the app. Not a failure of the filter.
- Files outside the home: the `find` of files newer than a marker in `$HOME`, `/tmp`, `/var/tmp`, `/dev/shm` (not `~/panpak-bench/h1h2`, not `~/panpak-bench/e0`) lists only: `~/.cache/tracker3/files/meta.db*` and `~/.local/share/gvfs-metadata/*` (the desktop; tracker3 also shows in the 90 s idle control, `out/outside-files-idle.txt`), `~/.cache/panpak-bench/windows.jsonl` (the window monitor of the earlier benchmarks, not the app), and `/dev/shm/panpak-1000/<app id>` (Panpak's own runtime folder, made by the stub also in the main rows). Nothing with the name of an app or a profile. Limit: it does not see a write on an already existing file with an older name only if the time stamp is not updated; it is a listing by time, not a file-system trace.

## H2: strace -f (clone, clone3, unshare, chroot, setns, mount, capset, seccomp, execve) from the start to 10 pages
The app side is what follows the first `execve` of the program of the app (the view is made before: bwrap's own clone and mounts are not counted). Files: `out/h2-*/strace.log`, `forms-seen.tsv`.
- Brave: 10 pages of 10 different sites open (`json-list.txt`: 10 of ours, 11 page targets), 12 renderers at the end, `chrome://sandbox` "adequately sandboxed" also under strace. 590 lines, 475 calls.
- Zulip: **only 1 page, 0 of our sites** (the debugging port does not open pages, as above); 1 renderer. So "10 pages" was NOT reached for Zulip; the Zulip calls cover its start and its one page only. 415 lines, 335 calls.

| Call | Form | Result | Brave | Zulip | Judgement |
|---|---|---|---|---|---|
| clone | none (fork) | ok | 30 | 12 | allowed form |
| clone | thread | ok | 227 | 184 | allowed form |
| clone | NEWUSER | ok | 1 | 1 | allowed form |
| clone | NEWUSER+NEWPID+NEWNET | ok | 1 | 1 | allowed form |
| clone | NEWPID | ok | 14 | 1 | allowed form |
| clone | NEWNS+NEWCGROUP+NEWUTS+NEWIPC+NEWUSER+NEWPID+NEWNET | **EPERM (the filter)** | 0 | 1 | outside the forms, refused |
| unshare | NEWUSER | ok | 2 | 2 | allowed form |
| chroot | - | ok | 1 | 1 | allowed form |
| clone3 | - | ENOSYS (as today) | 21 | 9 | refused as designed, the program falls back to clone |
| capset | - | **ok** | 18 | 5 | not filtered today and not in the list of the forms: it succeeded |
| setns, mount | - | none seen | 0 | 0 | - |
Answer to "0 calls outside the allowed forms": **not zero**, two kinds: (1) `clone3` (30 times, ENOSYS from the filter, by design) and one `clone` with 7 namespace bits in Zulip (EPERM from the filter; the `execve` right after it is `/usr/libexec/glycin-loaders/2+/glycin-svg`, a library of the host that tries its own sandbox; it was refused as it is today); (2) `capset`, 23 calls that SUCCEEDED, which the filter never covered. Nothing else succeeded outside the forms. I did not look at which process made the `capset` calls or with which arguments (not traced beyond the name).

## SELinux
`base-avc.txt` (before): `<no matches>`, rc=1. `after-avc.txt` (after everything): `<no matches>`, rc=1. New denials: **0**. Note on the base (checked afterwards from what I saw, VM not turned on again): my first `uptime` on the VM, at 07:03:17, said "up 2 min", so the boot was about 07:01; the 2 `tuned_t` denials of 07:00:52 are about 25 s before that, i.e. before the boot time that `-ts boot` takes (clock still settling at boot is a guess). My window (from 07:12 to 07:20) is after the boot mark, so "0 new denials" holds for the run; the 2 old ones are not in either file. Not proved: it needs the VM on and `ausearch -m avc -ts today`, which `panpak-avc` does not do. Note: `panpak-avc` is `ausearch -m avc -ts boot`; the 2 `tuned_t` denials of 07:00:52 that the owner mentioned are not in the output, probably because they are before the boot time that `-ts boot` takes (the VM was up 2 min at 07:03).

## What this does not show
- n = 1 series per row, one VM, one kernel, one Brave and one Zulip version.
- The seccomp filter of the test build was not shown to be needed or sufficient for anything else than these two apps; Firefox was not run.
- Zulip renderers (see above) and the 10 pages of Zulip are open points.
- The decision on 12a is the owner's.

## Left on VM A (nothing deleted)
`~/panpak-bench/h1h2/` (about 1 GB: `pkg/`, `home-test`, `home-main`, `out/`, `strace/`, `bin-*`), the earlier list of E0, and for the owner to remove after 12a: `/etc/sudoers.d/panpak-avc` and `/usr/local/sbin/panpak-avc` on VM A.
