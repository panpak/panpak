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

An update that adds it counts it as a new permission, as for any other row. `panpak convert` declares it among the default permissions of a
conversion (PANPAK-FORMAT.md §7.9), and it warns when a `--permissions` file leaves it out for an AppImage that uses libcups.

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
| `GET /printers/<name>.ppd` or `/classes/<name>.ppd` | the options of a printer, as the print window of Qt reads them |

The list comes from the tests of 2026-12-11, made with a prototype of the filter in Python that the app reached through `CUPS_SERVER`.
The print window of Qt 6 (QOwnNotes, converted, on Ubuntu 24.04 and 26.04) used CUPS-Get-Default, CUPS-Get-Printers,
Get-Printer-Attributes, Create-Job, Send-Document and the `GET` of the PPD, and printed. LibreOffice 26.8 used the same set, but it was run
outside Panpak (on Ubuntu 26.04, with `CUPS_SERVER` on the prototype), because the converted package does not start yet. Nothing they sent
was refused. Print-Job, Validate-Job and CUPS-Get-Classes were not used by them; they are the other operations of IPP and CUPS for printing
and for listing printers. The filter of this code (with the attribute rules) was then tried on Ubuntu 24.04 (libcups 2.4.7) with the command-line tools of CUPS in
the view and no setting: `lp` printed, through Get-Printer-Attributes, Create-Job and Send-Document, and the `GET` of a PPD returned it.

Nothing of a request reaches cupsd before the operation and the attributes are read: the router reads the request line, the headers, the
first 8 bytes of the IPP body and its attributes (at most 1 MiB) first. Only the groups of operation, job and document attributes may be
there. A subscription group is refused: with one in Print-Job or Create-Job, cupsd would send notices of the job to an address the app
chose (`rss://` makes cupsd connect to any host, as the user `lp`), which would give an app without the network a way out. Tried on
Ubuntu 24.04 with a listener on a local port: on the socket of cupsd itself, which is what Flatpak's `--socket=cups` gives, Create-Job with
such a group was accepted and cupsd's notifier connected to the listener; through the router it was refused and nothing connected. The end-of-attributes tag counts only outside a collection:
libcups, which cupsd uses to read requests, takes an end tag inside a collection as the end of that collection and goes on reading groups. The router writes
the headers that go to cupsd itself (`Host`, `Content-Type`, the length or `chunked`). So `Authorization`, cookies and every other header of
the app stay in the router.

cupsd sees the router's connection with no authentication, as for any program of the computer that prints without a password, and takes the
owner of a job from the first attribute `requesting-user-name` of the request, in whatever group (`get_username` and `add_job` in CUPS 2.4.7
`scheduler/ipp.c`; libcups compares attribute names ignoring letter case, and reads a name only up to a NUL byte). So the router takes out every
`requesting-user-name` and `job-originating-user-name` that the app wrote, in any letter case and with all their values, refuses a request with a
NUL byte in an attribute name, and puts the user's own name at the end of the operation attributes. An app cannot give its jobs the name of another user, or add a document to a job of another user that
is still open; any program of the computer, or an app of Flatpak with `--socket=cups`, can. The name comes from the stub, outside the sandbox:
the entry of the user in `/etc/passwd`, else `USER` or `LOGNAME`. With no name (an account that `/etc/passwd` does not list and no `USER` or `LOGNAME`),
the router puts none, and cupsd gives the jobs to "anonymous". The name is replaced, not checked: a name that libcups in the view gets wrong
(an account the view does not know, `CUPS_USER`) does not stop the app from printing. Tried on Ubuntu 24.04 with its cupsd: before the
change, jobs that the app made in the names of others (also in capitals, with a NUL byte, only in the job group) belonged to those names;
after it, to the user, and the name with a NUL got 400. Adding a document to an open job of another user was read in the source, not tried.

A refused request gets an answer, then the connection closes (libcups 2.4.7 reports a connection closed without an answer as a success):

| Refused | Answer |
|---|---|
| an IPP operation that is not in the list (Get-Jobs, Cancel-Job, CUPS-Add-Modify-Printer, CUPS-Create-Local-Printer, ...) | IPP `client-error-forbidden` |
| an attribute group other than operation, job and document attributes (a subscription group, ...) | IPP `client-error-forbidden` |
| a method or a path that is not in the list (`/admin/`, `/jobs/`, `GET /admin/conf/cupsd.conf`) | HTTP 403 |
| a request that is not well formed (below) | HTTP 400 |
| attributes longer than 1 MiB | HTTP 413 |
| a request that has started and from which nothing comes for 30 seconds, or whose request line, headers and attributes have not all come 30 seconds after its first byte | HTTP 408 |
| no cupsd behind the socket (stopped, not installed, or not taking connections) | HTTP 503, at once |
| a connection beyond the 32 that an app may have open | HTTP 503 |

"Not well formed": a lone CR or LF, a line longer than 1024 bytes, more than 32 headers, `Host`, `Content-Length`, `Transfer-Encoding`,
`Expect`, `Content-Type` or `Content-Encoding` given twice, both `Content-Length` and `Transfer-Encoding`, a transfer coding other than
`chunked`, chunk extensions, a chunk larger than 16 MiB, trailers, a `Content-Encoding` other than `identity`, a `Content-Type` other than
`application/ipp`, an `Expect` other than `100-continue`, a body that ends before the end-of-attributes tag, attributes that do not begin
with the operation group, an extended value tag, and in a collection (read as libcups reads it): a tag or a group, a member with a name, an
`endCollection` with a name or a value or with no collection open, a `begCollection` with a value, more than 8 levels. The reader is fuzzed
(`fuzz_print`).

The cupsd behind the router is the socket named by `CUPS_SERVER` when that is a path, else `/run/cups/cups.sock`. A manifest that lists the
socket of cupsd in `sockets_allow` gets that socket and no filter: the row "Local service" says at install that the app can manage the printers.

## What the app cannot do

- **See the print queue**, its own jobs included: Get-Jobs and Get-Job-Attributes are refused. A print window that shows the jobs shows none.
- **Cancel a job**, its own included: Cancel-Job is refused. The user cancels it in the printer settings of the system.
- **Add, change or remove a printer, or change the options that the system keeps for it**: every CUPS administration operation is refused.
- **Print on a printer that libcups finds on the network but that is not set up on this computer.** libcups makes such a printer a queue of
  cupsd when it is used (CUPS-Create-Local-Printer), which is an administration operation, and the app in its view does not see the
  printers on the network anyway. `panpak doctor` names these printers: "Printers found on the network but not set up on this computer: ...
  To set one up, add it in your system's printer settings." On Fedora, cups-browsed is not active.
- **Change the options of a printer that cups-browsed set up.** On Ubuntu, cups-browsed makes a queue for a printer it finds
  (`implicitclass://<name>/`). Printing on it works through the filter, but its options do not: libcups asks cupsd for
  CUPS-Create-Local-Printer for such a queue, and the filter refuses it (tried with the prototype). Over the socket of cupsd itself, as
  Flatpak gives it, they work. `panpak doctor` does not name these printers, since they are queues.
- **Print without the private bus.** The print socket is part of the router of the private bus: on a system where the app gets no private
  bus (no `xdg-dbus-proxy`, no session bus, or a manifest that lists the session bus socket), the app has no print socket. `panpak doctor`
  says whether the private bus works.

The Print portal of the desktop is another way, with its own rules (`PANPAK-FORMAT.md` §9.5). This permission is for the apps that talk to
CUPS directly, such as Qt apps (and LibreOffice, tried outside Panpak).

## Compared with Flatpak

Flatpak gives the socket of cupsd itself (`--socket=cups`). On the four test systems of 2026-12-11 (Ubuntu 26.04, Ubuntu 24.04, Fedora 45
Silverblue and Fedora 45 KDE) the default user is in the administration group of CUPS (`lpadmin` on Ubuntu, `wheel` on Fedora), and cupsd
accepts the administration requests of that user on its socket **without a password**: the `lpadmin` command works there.
On Ubuntu 24.04 and Fedora, a client on the socket could also cancel the job of another user. A Flatpak app with `--socket=cups` can do the
same on these systems. A Panpak app with `printing` cannot: the filter passes only the requests of the table above, whatever groups the user
is in. On the socket of cupsd a client can also subscribe to the notices of its job with an `rss://` address, and cupsd then connects to that
host (tried on Ubuntu 24.04): a Flatpak app without the network reaches the network that way; a Panpak app gets the subscription refused. On that socket a client can also give its jobs any user name; through the router the name is
always the user's.

What Panpak does not do that Flatpak does: an app with `printing` cannot show the jobs or cancel them, cannot use a printer that is only
found on the network, and cannot change the options of a printer that cups-browsed set up (above).

## Apps with the whole network

An app with `network = true` and no ports shares the network of the computer, and cupsd also listens on `localhost:631`. Such an app can
print without the permission, through TCP, and the filter is not in the way. Over TCP cupsd believes the user name that the client claims:
by claiming the name of another user, the app can see and cancel that user's jobs. This is KL-45, a known limit of the beta; an app with
ports only (`network_allow_tcp`) does not reach port 631 unless it lists it.
