# libxcb: from which version DISPLAY as a path reaches the X server with the Landlock scope of abstract sockets on (2026-12-19)

Question (maintainer, 19/12): the scope of abstract sockets for apps with X11 depends on the system's libxcb. From which version does
libxcb reach the path socket when the scope is on, which change brought it, and which sign tells it without running code of the app?

Build: none. The probe calls the system's libxcb directly; no program of Panpak ran. The sign that the parity PR reads is written in
`panpak-core/src/xcbpath.rs`.

## Method

`scripts/xcbprobe.py` (sum in `scripts-SHA256SUMS`; the file that ran had no license line and named the local results folder in its first comment, sha256 72fda216769c790c), run with `python3 -I` in the environment of the desktop session (`DISPLAY` and
`XAUTHORITY` of `systemctl --user show-environment` on GNOME, of plasmashell on KDE). It calls `xcb_connect` of the system's
`libxcb.so.1` (ctypes, no program of an app) for four forms of `DISPLAY`, in a child process without and with a Landlock layer that has
only the scope of abstract Unix sockets (`LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET`), and prints `xcb_connection_has_error`. It also prints
the package, the file of the library, and how many times the bytes `unix:` are in that file (alone: a NUL byte before and after).
Outputs in `out/`.

VMs, each reverted to its snapshot before and after, then off: `ubuntu-panpak-2604` (`base-pulita-sudo`), `ubuntu-panpak-2404`
(`base-pulita-profilo-sudo`), `fedora-kde` (`base-kde-sudo`); one VM at a time. One disk each, internal snapshots (domain XML: one
`<source file>`, no `<backingStore>`; `snapshot-dumpxml`: `vda` internal). Also the host (Ubuntu 26.04), read-only. No Debian VM exists:
Debian 12 (1.15) and Debian 13 (1.17.0) not measured.

Sources: the release archives of libxcb 1.15, 1.16, 1.17.0 from xorg.freedesktop.org (sha256 prefixes cc38744f817cf681,
4348566aa0fbf196, 599ebf9996710fea).

## Results [M]

| System | libxcb | kernel, Landlock | `unix:` in the file | `:0` without / with scope | `unix:0` | `/tmp/.X11-unix/X0` | `unix:/tmp/.X11-unix/X0` |
|---|---|---|---|---|---|---|---|
| Ubuntu 24.04.5 (VM) | 1.15-1ubuntu2 | 7.0.0-44, ABI 8 | 0 | connected / socket error | connected / socket error | not parsed / not parsed | not parsed / not parsed |
| Ubuntu 26.04.1 (VM) | 1.17.0-2ubuntu1 | 7.0.0-44, ABI 8 | 1 (alone) | connected / socket error | not parsed / not parsed | **connected / connected** | **connected / connected** |
| Ubuntu 26.04 (host) | 1.17.0-2ubuntu1 | 7.0.0-48, ABI 8 | 1 (alone) | connected / socket error | not parsed / not parsed | **connected / connected** | **connected / connected** |
| Fedora 45 KDE (VM) | 1.17.0-8.fc45 | 7.2.15-300, ABI 10 | 1 (alone) | connected / socket error | not parsed / not parsed | **connected / connected** | **connected / connected** |

"socket error" is `XCB_CONN_ERROR`, "not parsed" `XCB_CONN_CLOSED_PARSE_ERR`. With 1.15 no form reaches the path socket while the scope is
on (as on 2026-12-16); with 1.17.0 both path forms do. `unix:0` is not parsed from 1.16 on (libxcb issue #73).

## The change [C]

- libxcb 1.16 (`src/xcb_util.c:155-160`): `if (name[0] == '/') return _xcb_parse_display_path_to_socket(...)` and
  `if (strncmp(name, "unix:", 5) == 0) return _xcb_parse_display_path_to_socket(name + 5, ...)`; `_xcb_open_unix` then connects to the
  given path only (`xcb_util.c:247-256`, "Full path to socket provided, ignore everything else"). Commits 095255531b and ccdef1a8a5
  (2023-03-25), first release 1.16. Same code in 1.17.0 (`xcb_util.c:173`, `:261`).
- 1.15 has no such branch: every form goes through `_xcb_open_unix` with a display number, which tries the abstract socket first and
  stops on an error other than `ENOENT`/`ECONNREFUSED` (Landlock gives `EPERM`).
- The literal `"unix:"` is in the sources of 1.16 and 1.17.0 only in that `strncmp`; 1.15 has none (only `"unix"`, without the colon).
  No exported symbol and no soname changes between 1.15 and 1.16.

## An exported symbol instead of the string? [C], [M]

Asked by the maintainer (19/12): a symbol that 1.16 added would not depend on the compiler. There is none:
- the NEWS of 1.16 ends its list of changes at 1.14; `xcb_total_read` and `xcb_total_written` came with 1.14, so 1.15 has them too;
- the public headers of 1.15 and 1.16 declare the same functions;
- `nm -D --defined-only` of the 1.15 binary of Ubuntu 24.04 (`libxcb1_1.15-1ubuntu2_amd64.deb`, sha256 prefix e1c6611d11ad7398) and of
  the 1.17.0 binary of Ubuntu 26.04: the same 676 symbols, no difference.

## The sign (approved by the maintainer, 19/12)

The string `unix:` alone (a NUL byte before and after) in the file of the system's `libxcb.so.1`, read as data, at most 16 MiB. Present:
the scope of abstract sockets stays on for an app with `x11 = true` and `DISPLAY` is the path of the socket; absent, the file unreadable or
no libxcb of the system: the scope is off for that app, as before. Weak point: a compiler can inline a `strncmp` of five bytes and drop the
string; then the sign is missing and the scope stays off (the side of before). The opposite (the string in a libxcb that does not read the
path) is in no source read; it would leave the app without its window, never widen the sandbox. All three 1.17.0 builds measured keep it.
