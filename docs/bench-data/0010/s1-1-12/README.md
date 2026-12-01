# S1: does Chromium create network sockets in its own network namespaces? (VM A, 2026-12-01)

Question (designs/piani-26-11/adr-12a-sesta.md §11, row S1): with Chromium's namespace sandbox on in the Panpak view, does any process create an IPv4,
IPv6 or netlink socket in a network namespace other than the one of the view? Passes if 0. It decides whether the socket supervisor of §1 of that
plan (seccomp-notify: `socket()` of IPv4, IPv6, netlink refused outside the namespace of the view) can be built without breaking Chromium.

## Setup
- VM A `silverblue-panpak` reverted to `base-pulita-29-11` (chain checked: one qcow2 disk, no backingStore, snapshot internal); Fedora Silverblue 45,
  GNOME session on Wayland. Host idle (no build) while the VM was on.
- **Build: the test build 9080f9d of 27/11** (branch e-h-filter, never published): panpak `9ef44d92...`, stub `d16544c4...` (`~/panpak-bench/h1h2/bin-test2`,
  checked against the reference of the VM rules). Brave 1.100.59 installed in `home-test2`, started with `PANPAK_TEST_BROWSER_SANDBOX=1` only in its tree.
- Script: `s1b.py` of 27/11 (`results/vm-27-11-b/s1b.py`, prepared then, never run), next to `sesta.py`. It traces `socket, socketpair, clone, clone3, fork,
  vfork, unshare, setns` with `strace -f -ttt`, polls every thread (`/proc/<pid>/task/<tid>`) for its network namespace with the time of each change, and
  attributes each socket call by (thread, time); a thread never seen is looked up through the clone chain; a call that stays without a namespace is
  counted "unknown" and then the criterion is not called met.
- **One fix to the script before the second run** (`s1b.py` here, diff in this folder's copy): the thread poller lacked the field `tab` that `sesta.py`
  saves at the end (`procs-seen.json`); the first run (`run.txt`) ended with `AttributeError` after Brave had run, so its trace was not analysed.
  The added property only builds that table from the poller's history; nothing of the tracing or the analysis changed. Second run: `run2.txt`, n = 1.

## Result (`vm/s1b-sockets/s1b-result.txt`, raw trace `vm/s1b-sockets/strace.log`, threads `tid-table.json`)

| family | namespace | result | calls |
|---|---|---|---|
| AF_INET | view | ok | 58 |
| AF_INET6 | view | ok | 50 |
| AF_NETLINK | view | ok 3, error 2 | 5 |
| AF_UNIX | view | ok | 232 |
| AF_UNIX | other | ok | 65 |

- **IPv4, IPv6 and netlink sockets created in another network namespace: 0.**
- **Calls with no namespace after the clone chain: 0** (on 27/11 it was 230 of 275: that run did not prove anything).
- One network namespace created: `clone` with `CLONE_NEWNET` by the main process (pid 3398), as H2 saw. All 65 calls in it are `socketpair(AF_UNIX, ...)`.
- Pages: 31 listed by the browser at the end, 20 of them of the local test sites, no open error (`notes.json`). `chrome://sandbox` at the end: Layer 1
  Namespace, PID and network namespaces Yes, Seccomp-BPF Yes, TSYNC Yes, "You are adequately sandboxed." (`end-chrome-sandbox.txt`).
- `oom_score_adj` at the end (same build, with Truncate): main and zygotes 0, GPU and utility 200, renderers 300 (`notes.json`), as S2.

## What it means for the decision "socket supervisor via seccomp-notify, or the filter is enough?"

- **The filter alone is not enough** for the surface of H4 (dummy, veth, pfifo made through rtnetlink in the network namespace the app creates). A seccomp
  filter does not know the namespace of the caller (adr-12a-sesta.md §1, [fact]), and Chromium needs IPv4, IPv6 and netlink sockets in the namespace of
  the view (58 + 50 + 5 here). A filter could only refuse netlink everywhere, which takes away what Chromium does in the view (3 successful netlink
  sockets: network change monitoring, not checked which) and still leaves the network `ioctl`s on an IPv4 socket of the new namespace.
- **The supervisor can be built without breaking Chromium:** in this use Chromium creates none of those sockets in its own namespaces, so a rule
  "IPv4, IPv6, netlink only in the network namespace of the view" refuses nothing that Brave did here.
- Without the supervisor the declared cost of D5 stays: the network of the app's own network namespace can be administered (H4), until the supervisor.

## Limits
- n = 1 run, one Brave version, about 10 pages of the local test sites (20 listed), one VM. Not measured: Electron apps that keep their sandbox, video
  calls, extensions, WebRTC, printing, a long session.
- The supervisor itself is still an idea: S7 (a real browser with the supervisor on), S8 (H4 after it) and S10 (a container that already has a
  listener) are not done.
- Test build, never published.

## Left on the VM (gone at the next revert)
`~/panpak-bench/h1h2/out/sesta/s1b-sockets`, the copied `s1b.py` and `sesta.py`.
