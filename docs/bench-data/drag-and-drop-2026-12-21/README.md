# Drag and drop: files dropped on an app (2026-12-21)

Code: commit f4e2d04b (branch portal/drag-and-drop), release musl build, clean tree: panpak bbf2d8c2..., panpak-stub 4bbc73b2...;
the stub that ran was checked in /proc (runtimes/2/panpak-stub 4bbc73b2...).

Machine: a VM, Fedora 45 Silverblue (kernel 7.3.4, xdg-desktop-portal 1.22.1, flatpak 1.18.4, bubblewrap 0.13.1), reverted to its clean
snapshot before and after; host Ryzen 7 7735HS, Ubuntu 26.04, load 1.87 with the VM on, load in the VM 0.17. n = 1 per case.

Method: two probe apps (no permissions) and a Flatpak app (GNOME Decibels) take the files of a drag with `gdbus` and
`FileTransfer.RetrieveFiles`, as a toolkit does. A script plays the sender as GTK 4 does (`StartTransfer` with `writable` and `autostop`,
`AddFiles` in groups of 16 descriptors) and keeps its connection. No real file manager and no mouse were used. The script is not kept in the
repository. Raw output: `vm-run.log` (the home folder renamed).

What it shows (sections of `vm-run.log`):
- 1: `NameHasOwner` true, `GetNameOwner` `:panpak.documents`, `StartServiceByName` 2, from inside the app.
- 2: a file outside the view: a document path, read, written and saved into; the document is "read, write" for the app, the file on the host has
  the text; the same key again: `Invalid transfer` for the other app and for the Flatpak app.
- 2b: a file the user cannot write: read; write refused; the document is "read".
- 3, 3b: a drag taken first by the Flatpak app: the probe gets `Invalid transfer` and cannot read the Flatpak app's document; in the other
  order the Flatpak app gets `Invalid transfer` (a read by the Flatpak app of the probe's document was not tried: both got the same id).
- 4: an invented key: an error, no document made; a key `a/b`: refused by the router.
- 5: `StartTransfer`, `AddFiles`, `StopTransfer`: refused by the router.
- 6: a folder: listed, a file made in it.
- 7: two files, the call sent to `:panpak.documents`: both paths.
- 8: 25 calls with invented keys from one copy: 20 errors of the portal, 5 refused by the limit of 20 a minute.
- 9 (the second one, after "== done"): 500 files in one drag: 500 document paths, the first f001 and the last f500 in place, the last read
  by the app; 0.198 s for the call, the start of a copy of the app included.
- The first 9: the Flatpak Brave also gets a document path for a drag (its file permissions are printed for the record).
- NOT VALID: 10 (a key after the sender is gone): the script did not end the sender, so it was still running. The end of a transfer with
  its sender is not measured here.

The same cases, without the Flatpak app, are in `tests/privbus.py` scenario G, which the CI runs.

Two more files, from the private-bus lab of the maintainer's computer (Ubuntu 26.04, xdg-desktop-portal 1.21.1), not the VM:
`link-lab.txt`, a link to a hidden file that the app could have planted, given to the app before the rule of the destination (an
uncommitted tree); and `destination-rule.txt`, the cases of that rule before (bbe3473f) and after (9164ebe9) it, with the notifications
that the runtime sent. Its texts are those of the first version of the rule, before the approved ones; its after run checked the
path, before the rule moved to the opened object (f0e8a850), and it predates the full rule of the table of 2026-12-21.
`privbus-G.txt` is a run of `tests/privbus.py` D and G on the same computer at 5d0c6d29 (clean tree), with the full rule: the rows of
the table that the lab can make without a share, a drive or a real sender (docs/FILE-CHOOSER.md §11 says which), the shape of the key of its portal (1.21.1), and `ServiceUnknown` for
the methods of the document portal that name or add documents. A file on a removable drive was skipped: there was no drive
that the user can write under `/run/media` or `/media`.
`socket-through-portal.txt`, same computer, lab of 58b05128: a program of the host makes a folder with a socket and a server on it, gives the
folder to an app id with `Documents.AddFull` and tries to connect through both paths of the document (`doc/by-app/<app>/<id>`, `doc/<id>`) and
through the real path. The connection is refused through both paths of the document; the server accepts the one on the real path. n = 1. The
script is not kept in the repository.
