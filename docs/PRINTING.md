<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Printing

An app with the permission `printing` can print on the printers set up on this computer. The rule is in `PANPAK-FORMAT.md` §3.1.5, and the
limits are in `THREAT-MODEL.md` (KL-44, KL-45). This page says how it works, what the app cannot do, and how it compares with Flatpak.

## What the app gets

```toml
[permissions]
printing = true
```

`install` shows it as a normal permission and asks nothing for it:

```text
[ ] Normal     Print on the printers set up on this computer
```

An update that adds it counts it as a new permission, as for any other row. `panpak convert` declares it by itself when a file of the AppImage
is libcups or an ELF file of it needs libcups (`DT_NEEDED`), and it warns when a `--permissions` file leaves it out.

The app sees a socket at `/run/cups/cups.sock`, where libcups looks first, so no setting is needed. Behind that socket is the router of the
app's private bus (`docs/PRIVATE-BUS.md`), not cupsd:

```text
app --(/run/cups/cups.sock in the view)--> router: print filter --(a connection made by the stub of the copy)--> cupsd of the system
```

The router reads every request as untrusted data and passes on only these:

| Request | What it is for |
|---|---|
| `POST /`, `/printers/<name>` or `/classes/<name>` with Print-Job, Validate-Job, Create-Job or Send-Document | printing |
| the same with Get-Printer-Attributes, CUPS-Get-Default, CUPS-Get-Printers or CUPS-Get-Classes | the list of printers and their options |
| `GET /printers/<name>.ppd` or `/classes/<name>.ppd` | the options of a printer, as the print windows of Qt and LibreOffice read them |

This is the set that the print windows of Qt 6 (QOwnNotes) and LibreOffice 26.8 used on Ubuntu 24.04 and 26.04. Nothing more was needed,
and nothing they sent was refused (tests of 2026-12-11).

Nothing of a request reaches cupsd before the operation is known: the router reads the request line, the headers and the first 8 bytes of
the IPP body first. It writes the headers that go to cupsd itself (`Host`, `Content-Type`, the length or `chunked`). So `Authorization`,
cookies and every other header of the app stay in the router. cupsd sees the router's connection, and the jobs belong to the user, as when
the user prints from a program outside Panpak.

A refused request gets an answer, then the connection closes (libcups 2.4.7 reports a connection closed without an answer as a success):

| Refused | Answer |
|---|---|
| an IPP operation that is not in the list (Get-Jobs, Cancel-Job, CUPS-Add-Modify-Printer, CUPS-Create-Local-Printer, ...) | IPP `client-error-forbidden` |
| a method or a path that is not in the list (`/admin/`, `/jobs/`, `GET /admin/conf/cupsd.conf`) | HTTP 403 |
| a request that is not well formed (below) | HTTP 400 |
| a request that has started and from which nothing comes for 30 seconds | HTTP 408 |
| no cupsd behind the socket (stopped, not installed) | HTTP 503, at once |

"Not well formed": a lone CR or LF, a line longer than 1024 bytes, more than 32 headers, `Host`, `Content-Length`, `Transfer-Encoding`,
`Expect`, `Content-Type` or `Content-Encoding` given twice, both `Content-Length` and `Transfer-Encoding`, a transfer coding other than
`chunked`, chunk extensions, a chunk larger than 16 MiB, trailers, a `Content-Encoding` other than `identity`, a `Content-Type` other than
`application/ipp`, an `Expect` other than `100-continue`, a body shorter than 8 bytes. The reader is fuzzed (`fuzz_print`).

The cupsd behind the router is the socket named by `CUPS_SERVER` when that is a path, else `/run/cups/cups.sock`. A manifest that lists the
socket of cupsd in `sockets_allow` gets that socket and no filter: the row "Talk to the local service" says so at install.

## What the app cannot do

- **See the print queue**, its own jobs included: Get-Jobs and Get-Job-Attributes are refused. A print window that shows the jobs shows none.
- **Cancel a job**, its own included: Cancel-Job is refused. The user cancels it in the printer settings of the system.
- **Add, change or remove a printer, or change the options that the system keeps for it**: every CUPS administration operation is refused.
- **Print on a printer that libcups finds on the network but that is not set up on this computer.** libcups makes such a printer a queue of
  cupsd when it is used (CUPS-Create-Local-Printer), which is an administration operation, and the app in its view does not see the
  printers on the network anyway. `panpak doctor` names these printers: "Printers found on the network but not set up on this computer: ...
  To set one up, add it in your system's printer settings." On Ubuntu, cups-browsed sets them up by itself; on Fedora it is not active.
- **Print without the private bus.** The print socket is part of the router of the private bus: on a system where the app gets no private
  bus (no `xdg-dbus-proxy`, no session bus, or a manifest that lists the session bus socket), the app has no print socket. `panpak doctor`
  says whether the private bus works.

The Print portal of the desktop is another way, with its own rules (`PANPAK-FORMAT.md` §9.5). This permission is for the apps that talk to
CUPS directly, such as Qt apps and LibreOffice.

## Compared with Flatpak

Flatpak gives the socket of cupsd itself (`--socket=cups`). On the four test systems of 2026-12-11 (Ubuntu 26.04, Ubuntu 24.04, Fedora 45
Silverblue and Fedora 45 KDE) the default user is in the administration group of CUPS (`lpadmin` on Ubuntu, `wheel` on Fedora), and cupsd
accepts the administration requests of that user on its socket **without a password**: the `lpadmin` command works there.
On Ubuntu 24.04 and Fedora, a client on the socket could also cancel the job of another user. A Flatpak app with `--socket=cups` can do the
same on these systems. A Panpak app with `printing` cannot: the filter passes only the requests of the table above, whatever groups the user
is in.

What Panpak does not do that Flatpak does: an app with `printing` cannot show the jobs or cancel them, and cannot use a printer that is only
found on the network (above).

## Apps with the whole network

An app with `network = true` and no ports shares the network of the computer, and cupsd also listens on `localhost:631`. Such an app can
print without the permission, through TCP, and the filter is not in the way. Over TCP cupsd believes the user name that the client claims:
by claiming the name of another user, the app can see and cancel that user's jobs. This is KL-45, a known limit of the beta; an app with
ports only (`network_allow_tcp`) does not reach port 631 unless it lists it.
