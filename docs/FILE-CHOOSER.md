<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# The desktop's file dialog for sandboxed apps (step 11): design

Status: built (step 11b; section 10 lists where the code differs from this text and what is not tested yet). The table of permissions (section 9) was built in step 11a.
Base: `main` after the merge of the step 13p, the CI levels, cleanup-2 and step 11a. Source read: xdg-desktop-portal 1.20.3, 1.21.0 and 1.22.1 (`src/file-chooser.c`, `src/xdp-documents.c`,
`document-portal/document-portal.c`, `document-portal/document-portal-fuse.c`, `data/org.freedesktop.portal.Documents.xml`). Marks:
**[source]** read in the code, **[tested]** run in an earlier step (PORTALS-STUDY.md section 2, PRIVATE-BUS.md section 9), **[to test]** not yet run,
**[estimate]** a number not measured.

## 1. What is wrong today and what the design does

With the 13p the app has a bus of its own and no `Properties` on the portal (PRIVATE-BUS.md section 12), so GTK shows its own dialog, which opens and
saves only in the folders the app was granted. If the portal's dialog were reachable, the app would receive a path of the host that the view does not
contain (KL-7). The cause is in the portal: for a caller it treats as a host app, `FileChooser` returns the chosen `file://` URIs unchanged and registers
nothing in the document portal **[source: `file-chooser.c:131-135`, `if (xdp_app_info_is_host (...)) ruri = g_strdup (uris[i]); else ruri = xdp_register_document (...)`]**.
Panpak apps are host apps for the portal (the identity `panpak.<id>` comes from `Registry.Register`), so that registration, which Flatpak gets for free,
has to be done by Panpak.

Design in one line: the router of the app answers `FileChooser` calls itself, like it already answers `OpenURI`; the host-side work (the dialog, and the
sharing of the chosen files) is done by the actor in the outer stub, which re-checks; the app receives document-portal paths, which the view already
mounts (`doc/by-app/panpak.<id>` on `$XDG_RUNTIME_DIR/doc`, step 5 **[tested]**).

## 2. Flow of messages

```
app                    router (confined)              actor (outer stub, host)             portal / document portal
 | Properties.Get(FileChooser,version)
 |----------------------> answers 4 (or less) itself
 | FileChooser.OpenFile(parent, title, opts)
 |----------------------> checks shape, one dialog per copy,
 |                        method return: handle /request/<unique>/<token>
 |<---------------------- (same handle rules as OpenURI)
 |                        frame KIND_FILE_CHOOSER ------> re-checks, filters options
 |                                                        FileChooser.OpenFile(parent, title, opts') ---> dialog (user chooses)
 |                                                        <------ Response(0, uris=[file:///host/path ...])
 |                                                        for each uri: open on the host (section 4), Documents.AddFull / AddNamedFull
 |                                                        (app id panpak.<id>, permissions read[,write]) ---> doc ids
 |                        <------ frame result: [/run/user/<uid>/doc/<id>/<name> ...]
 | Request.Response(0, uris=[file:///run/user/<uid>/doc/<id>/<name>], choices, current_filter)
 |<---------------------- signal built by the router (sender: the portal's unique name, as for OpenURI)
```

Differences from forwarding the call to the portal through the proxy:

- the Response is unicast to whoever asked **[source: the portal emits it to the sender of the request]**; if the proxy forwarded the call, only the
  router would see it, and the router (which reads untrusted bytes) would then have to tell the actor which files to share. That makes the router the
  one who names the files, which is the wrong place (section 5). Here the actor itself is the requester, so it sees the user's choice first-hand.
- the options the app sends are not passed on as they are: the actor builds them (section 3).

`SaveFiles` (interface version 4: a folder, and names appended to it) follows the same path as `SaveFile`, with a directory document (section 6.3).

## 3. Answers to the questions

### 3.1 Document portal calls, permissions, app id, versions

| Case | Call (as a host caller) | Interface version | Permissions for `panpak.<id>` |
|---|---|---|---|
| existing file, read | `AddFull(fds=[fd], flags, "panpak.<id>", perms)` | 2 | `read` |
| existing file, writable | same, fd opened `O_RDWR` | 2 | `read`, `write` |
| new file, or overwrite (SaveFile) | `AddNamedFull(parent_fd, basename, flags, app, perms)` | 3 | `read`, `write` |
| folder (SelectDirectory, `directory=true`) | `AddFull` with flag 8 (export-directory), fd of the folder | 4 | `read`, `write` unless the app asked read-only |
| older document portal | `Add` / `AddNamed` and then `GrantPermissions` (what `xdp_register_document` does when `version < 2` or `< 3`) | 1 | as above |

Flags: `reuse_existing` (1) so that the same file gets the same document id each time, `persistent` (2) so that the grant survives a restart of the
portal and the session, `as-needed-by-app` (4) is NOT passed to the portal: the same idea is done by the actor itself, with Landlock as the judge (4.4): what is under a folder the app can write is
given as the real address and no document is made **[source: `xdp-documents.c:129-134`, `document-portal.c:1021-1030`]**. All three portal trees read
announce interface version 5 (`document-portal.c:1649` in 1.22.1, `:1522` in 1.21.0, `:1514` in 1.20.3). Minimum versions per call: `AddFull` 2,
`AddNamedFull` 3, directories 4 (`Documents.xml`, "This method was added in version N"). The actor reads the `version` property first and falls back as
in the last row.

Differences from the portal's own sharing code, on purpose: the portal also gives `grant-permissions` (and `delete`, when asked). Panpak does NOT:
`grant-permissions` lets the holder share the document with another app, and the app has no way to call the document portal (the proxy refuses it),
but the permission would still sit in the user's permission store under a name the user cannot judge. `delete` only matters for documents the app created
itself, which Panpak does not create (the user's file stays the user's).

App id: `panpak.<id>`, the same as the identity registered by the router, so that the dialog, the document store and the `by-app` folder agree. The id
is valid for the document portal (`xdp_is_valid_app_id`) because it is a valid D-Bus name **[source: `document-portal.c:815`]**.

The caller of the document portal is the actor, a plain host process: its app id is empty, so no permission is recorded for it, and for host callers
the permission checks of the portal pass **[source: `document-store.c:77`, `if (xdp_app_info_is_host (app_info)) return DOCUMENT_PERMISSION_FLAGS_ALL`]**.
`Add*`, `GrantPermissions` and `List` are allowed only to host callers, which is why the app cannot do this for itself **[source: `document-portal.c:1109`, `1374`, `1500`]**.

### 3.2 Trust

What the app controls: that a dialog is shown, its title and accept label, filters, and "writable" (it can only lower it). What it does not control: which
file is chosen. The user does, in a window of the desktop. The chain:

1. The router checks the call: interface and member are `FileChooser.OpenFile`, `SaveFile` or `SaveFiles`; argument types are exact; at most one dialog
   per copy at a time (a second call is answered with `Response` 1 at once, "cancelled", as every dialog that gives no file); sizes are bounded.
2. The router sends the actor a frame (`KIND_FILE_CHOOSER`, reserved in `frames.rs` today and answered "not done by this version"). The actor does not trust
   the frame: it parses it again, keeps only the option keys it knows (`accept_label`, `modal`, `multiple`, `directory`, `filters`, `current_filter`,
   `choices`, `current_name`), and drops the rest. `handle_token` is the actor's own. `current_file` is kept only when it is a document path. `current_folder` is
   kept when it is a document path, or a folder that the user gave the app (its user folders and its home paths) or a folder below one that the app
   cannot write, named as the app sees it: by its path, or
   in the view by its place below `/panpak/home`. The actor gives the portal the path of the host, resolved on the host, which must stay inside the given
   folder (`HostCtx::start_folder`). In a folder that the app can write the dialog starts at the given folder itself, never below it: the app could put a
   link there between the check and the dialog. The same holds for a resolved path that ends strictly below any folder that the app can write (such as
   its own data inside a folder given read-only): the dialog starts at the given folder, and not at all when the given folder is itself below one. A
   path with `.`, `..` or empty names, a file, a missing folder and any other folder are dropped, and the dialog starts where the desktop likes. So the
   dialog cannot be pointed at a folder that the user did not give the app. The folder is resolved on the thread of the dialog, not on the thread that
   reads the requests of the router: a mount that does not answer holds that dialog, and no other dialog of the copy starts until it ends; it never
   holds the opening of addresses.
   *Limits, by kind of value:* a path 4096 bytes with its NUL; the name of a file to save (`files`) 255 bytes, and at most 1024 of them; a text 512 bytes; a
   list (the filters, the types of one filter, the answers of one choice) 1024 entries, the choices 64; the whole call 32 KiB. Measured on 2026-12-26 on the bus of a GNOME desktop with the Flatpaks of Flathub (Krita with the dialog of the desktop turned on, as on KDE): Krita 95
   types in one filter, Okular 74, Gwenview 61 filters, the largest call 4.4 KB; LibreOffice, counted in its registry, 218 filters, 184 types in one, a call of
   18 KB. An option over its limit, or of another type, is left out (`current_filter` goes with `filters`), the dialog opens without it, and a line in the log says which and why
   (`panpak: file dialog: filters left out: a list of more than 1024`). A call that is too large, a name in `files` that is not a file name, and more than 1024 names
   are refused, with a line in the log and a notification; the app is told that the dialog was cancelled. For a call that is too large the router sends the actor a
   word in its place, so that the log and the limit on the dialogs of a minute are the same as for any other (a call that cannot be read at all, as one of more than 1 MiB or with one
   text of more than 64 KiB, is answered with an error, as before). A long answer goes in several frames (PANPAK-FORMAT.md §9.7), so up to 4096 files can be chosen at once; with more, or when one of them is gone, none is given, and a notification says why. A document stays with the app until the app is removed, as before; when the portal fails half way, the files shared until then stay shared, though the app is told "cancelled". What else is in an answer, when it does not fit a frame of its own, goes without the filter
   that was in use, and when that is not enough the app is told "cancelled": never a success without a choice that the person made. A line says which.
3. The actor is the requester of the portal, so the answer comes to it directly and no other process can inject a list of files. The actor checks that
   the answer is from the portal's current owner (the unique name from `GetNameOwner`, as the router does).
4. Each chosen path is opened by the actor (section 4) and shared; the actor builds the list of document paths itself.
5. The router only turns the actor's result into a signal. A compromised router can ask for a dialog (rate limited, the user sees it), refuse to deliver,
   or lie to its own app; it cannot name a file for the actor to share, because the actor takes the files from its own request.

The user sees a dialog shown by the desktop, not by the app, and its title is the one the app gave. That is the same limit as in Flatpak: an app can
label a dialog badly. The dialog is modal to the app window when the app gives its window (below).

Parent window: the app gives `x11:<xid>` or `wayland:<handle>` (from `xdg_exported`). The actor passes it through after checking the form (a short string with
one of the two prefixes); the desktop ignores a handle it does not know **[source: window-identifiers in the portal docs]**. No window handle means a dialog
without parent, which is allowed.

### 3.3 SaveFile

- New file: the dialog returns `file:///host/dir/new.txt`, which does not exist. The actor opens the folder (`O_PATH | O_DIRECTORY`) and calls
  `AddNamedFull(folder_fd, "new.txt", ...)`. The app sees `.../doc/<id>/new.txt`; the real file is created on the first write by the document portal's
  FUSE (`xdp_fuse_create`, `document-portal-fuse.c:2010`, needs `write`) **[source]**. If the app never writes, no file appears on the disk.
- Existing file chosen (overwrite): same call; `reuse_existing` returns the id of the document if there is one. The user confirmed the overwrite in the
  dialog (the backend asks). The app sees the current content and replaces it.
- Atomic save (write a temporary file and rename it over the document, as GTK's text editor and Qt do): the FUSE accepts a rename between the document name
  and a temporary name in the document's folder **[source: `xdp_fuse_rename`, `document-portal-fuse.c:2696`, "Source is (maybe) main file, destination is
  tempfile"]**. **[to test]** with Text Editor on both desktops: save, save as, save over an existing file, and the file on the disk after each.
- What stays on the disk: only the file the user named, in the folder the user picked. The folder is not shared (only the name).
- `SaveFiles` (a folder and several names): a directory document for the folder, names appended by the app inside it. The app can then create files in that
  folder, as the dialog said ("save these in this folder"); see 3.4 for what it can do with the rest of the folder.

### 3.4 Folders

`SelectDirectory` in GTK and `directory=true` in `OpenFile` return a folder. The actor shares it with `AddFull` and the export-directory flag (interface
version 4) and the permissions the app asked for (`read` by default for "open", `read` and `write` when the dialog was a "choose where to save"
or the app asked for it). The app gets `.../doc/<id>/<folder name>` and can read, create, rename and delete inside that folder, but not above it; the
FUSE checks `CHECK_CAN_WRITE | CHECK_IS_PHYSICAL_IF_DIR` for each operation **[source: `xdp_fuse_create`, `xdp_fuse_rename`]**.

Persistence: with the `persistent` flag the grant is written to the permission store (`org.freedesktop.impl.portal.PermissionStore`, table `documents`) and
`reuse_existing` returns the same id for the same folder, so the path an app saves in its configuration (qBittorrent keeps the download folder) is valid
at the next start. The view mounts `doc/by-app/panpak.<id>` at each start, and the Landlock rule on that folder covers documents added later
**[tested: PORTALS-STUDY.md section 2(b)]**. **[to test]** qBittorrent with a download folder on a FUSE path: many files, rename of partial files, and the
speed of a large transfer.

Revocation, in order of what a user does:

1. `panpak remove <app>` revokes every document of the app (section 3.5).
2. The user removes the grant in the desktop's settings where it lists "files" permissions of an app; those panels are written for Flatpak ids and may not
   list `panpak.<id>` **[to test]**; the Panpak app (step 10b) will list and revoke them; `panpak grants` is postponed.
3. The user moves or deletes the folder: the document stays in the store and the app gets errors; a later pick of another folder gives a new id.

### 3.5 Life cycle

- `panpak remove <app>`: the outer side calls `Documents.List("panpak.<id>")` (host only **[source: `document-portal.c:1500`]**) and, for each id,
  `RevokePermissions(id, "panpak.<id>", [read, write, grant-permissions, delete])`. This is the first step of the removal, before the files of the app are
  deleted, so a failure stops with a clear message and the removal can be run again. The user's own files are never touched.
- With `--purge-data`: after the revoke, a document that no other app holds is deleted from the store (`Documents.Delete(id)`; host callers have the
  `delete` right **[source: `document-store.c:77`]**). Whether another app holds it is read from the permission store (`Lookup`), so that a file the user also
  shared with another app keeps working for that app.
- Without the document portal (no FUSE, container, or no portal): the dialog is not offered, the router answers the properties as "no FileChooser", GTK and Qt
  use their own dialog, and the recipe's `xdg_dirs` is what the app can reach. `doctor` says so.
- Update: nothing changes. The id of the app is the same, the store is keyed by it, and a new version keeps its grants. A recipe that changes its `id` is a
  different app and has none.
- Two copies of an app: both have the same grants (same id). A document created by one copy is visible to the other.

### 3.6 Qt

Qt's `xdgdesktopportal` platform theme plugin (collected by `pack` since step 13a) calls `OpenFile` and `SaveFile` on the same object path and reads
`uris` from the `Response`, converting each to a local path **[from Qt's source; to test in the code phase]**. If it also reads `Properties` of the portal
(some versions check the interface version), the router answers it as it does for GTK. The expected result is identical: a path under
`$XDG_RUNTIME_DIR/doc/<id>/`. **[to test]**: qBittorrent opens a `.torrent` and picks the download folder on both desktops.

### 3.7 Properties on the portal

Since the 13p the router already answers `Properties.Get` and `GetAll` of `org.freedesktop.portal.OpenURI` itself (version 3; GTK does nothing on a link
without it, found on Bluefin), also for a call that goes to the unique name of the portal's owner, and every other `Properties` call goes to the host and
is refused. Step 11 adds `org.freedesktop.portal.FileChooser` to what the router answers (the version found by the actor, at most 4). GTK asks `org.freedesktop.DBus.Properties.Get(org.freedesktop.portal.FileChooser, version)` before it uses the portal (PRIVATE-BUS.md section 9). The
design asks the router to answer `Get` and `GetAll` for the `FileChooser` interface (the version the actor found, at most 4) and to refuse the other
interfaces, instead of reopening the rule `Properties.Get/GetAll` on the portal's object. Reason: the rule would pass the properties of every portal
interface to the app, and the answer for `FileChooser` has to come from the host side that actually serves the dialog (no document portal, no dialog).
If the code phase finds that a toolkit also needs the versions of other interfaces, the router answers those too, from a list, or the rule is reopened for
those interfaces. This differs from the first sentence of the brief ("reopen Properties.Get and GetAll"); the result for the user is the same.
Since 2026-12-09 the rule is written in `PANPAK-FORMAT.md` §9.5 (*Properties*): the properties of an interface open to the app, chosen by the router;
those of `FileChooser` and `OpenURI` always from the router (the code follows).

### 3.8 Which recipes can drop `xdg_dirs`

| App | Without `xdg_dirs` | Comment |
|---|---|---|
| Text Editor | yes, for documents, desktop and downloads | files are chosen, saved or restored from `recent` through documents; **tested end to end** (`tests/privbus.py`, scenario T: open, change and save over with a temporary file and a rename as GLib does, save as, close and open again from the address the app kept; the second document of the same folder stays out of reach; a control with the folder given shows the test can tell); the recipe has no `xdg_dirs`; opening a file from the command line or from the file manager is covered by 3.9 |
| qBittorrent | the `.torrent` yes; the download folder only after the user picks it once | the default `~/Downloads` is gone from the view, so the first start asks; or keep `xdg_dirs = download` |
| Ghostty | not applicable | a terminal needs the shell's view of the home, not the dialog |

Rule for `pack` (a note, not a failure): when a recipe asks for a user folder (`documents`, `desktop`, `pictures`, `videos`, `music`, `download`) with write
access, and the toolkit is GTK or Qt (read from the files, as `pack` does for the Qt plugins), print: `note: the file dialog of the desktop can give this
app the files the user chooses; consider removing xdg_dirs = [...] unless the app reads the folder on its own (indexer, project folder, file manager)`.
Install text for the user stays simple: "can open the files you choose" when only the dialog is used; "can read and write the folder X" when a folder is granted.

### 3.9 Files given at the start (Open with, double click, command line)

Approved scope of step 11. The same actor, the same sharing, before the app is started.

Which arguments are files. The outer stub looks at each argument after the app id:

- `file:///...` (percent-encoded, no host part other than empty or `localhost`): a file or folder; the URI form is kept in the replacement.
- An argument that does not start with `-` and names an existing file or folder (absolute, or relative to the directory the stub was started in; `~` is
  expanded by the shell, not here): a path; the path form is kept.
- Everything else is left alone: options (`--new-window`), `http:`, `https:`, `mailto:` and other addresses (they are not files; the opener channel
  handles addresses), words that match nothing. An option with a path inside (`--config=/home/x/f`) is left alone too: the stub cannot know it is a path.
  The desktop entry written by `install` passes the file field codes (`%U`) so that a double click or "Open with" arrives as plain arguments; **[to check]**
  the entry that `install` writes today.

What happens, in one batch before the app starts (one call, so the cost does not grow with the number of files):

| Argument | Sharing | The app receives |
|---|---|---|
| existing file | `AddFull` with the fd opened as in section 4; `read`, and `write` when the user can write the file | `/run/user/<uid>/doc/<id>/<name>` (or `file://` of it) |
| several files | `AddFull` with 16 fds at a time, up to 4096 files (the first 4096 are given, and a notification says how many were left out) | one path each, same order |
| folder | `AddFull` with the export-directory flag, `read` and `write` when writable | `/run/user/<uid>/doc/<id>/<folder name>` |
| file that does not exist, folder exists | `AddNamedFull` (as SaveFile): the app creates the file on its first write, as `gnome-text-editor new.txt` does | document path of the new name |
| file that does not exist, folder does not | not shared; the argument is dropped with a message | nothing |
| symbolic link as the final component | followed or refused as in 4.3; a refusal says where the link points | the file the link points to, or nothing |
| file the user cannot read | not shared; message with the system error | nothing |

Failure policy: a failed argument is dropped and reported on standard error and, when a desktop session is running, as a notification (through the
opener's path, not the app's); the app still starts with the other arguments. An app that is started with no valid file is the same as a start with no
file. Nothing is shared for an argument the stub rejected.

Same rules as the dialog: `reuse_existing` and `persistent`, no `grant-permissions` or `delete`, the app id `panpak.<id>`, the checks of section 4. Before the app
runs there is no router and no app to trust: the arguments come from the user who started the program. The risk is only that a wrong argument shares the wrong
file; that is the user's command, as for any program. A program that starts Panpak apps with arguments it got from a web page or a message is the launcher's
problem, not this step's.

Second launch while the first copy runs (single instance across copies, 13p): the second stub shares its files in the same way and starts a second copy
that hands the paths to the first one over the app's bus; both copies have the same id, so the first copy can read the documents.

Cost: none without file arguments. With arguments, one `AddFull` round trip before the exec **[estimate: 1 to 5 ms for the batch]**.

## 4. Opening the file on the host

The actor receives a path from the portal and does not follow what it did not mean to follow:

1. Split into folder and name. Open the folder `O_PATH | O_DIRECTORY | O_CLOEXEC`.
2. Open the name relative to it with `O_NOFOLLOW`, `O_RDONLY` (or `O_RDWR` when `write` is wanted), `O_CLOEXEC`; `fstat` must say "regular file" (or a
   folder for directories). The document portal accepts a regular descriptor and checks that it points to the file it names (`validate_fd`:
   `fstatat(AT_SYMLINK_NOFOLLOW)` in the opened folder, same device and inode) **[source: `document-portal.c:487-545`]**; it also computes `writable` from the
   descriptor, so a file the user cannot write is not shared as writable.
3. If the final component is a symbolic link, the actor does not follow it where it stands (`O_NOFOLLOW`). The dialog shows the name of the link, not the place
   it points to, so a link is a way to make the user choose a file they did not mean: `notes.txt` that the app made point to a file of the user's. The rule:
   - the folder that holds the link is under a place the app can write (its own folders, `rw` home paths and user folders): the app may have made the link, so the
     choice is refused;
   - otherwise the link is the user's (or the system's): the actor resolves it once (`canonicalize`), and shares the file it points to, under its own name, when that is
     a regular file that is not in a place of the system (`/proc`, `/sys`, `/dev`) nor in a hidden place of the home folder (`~/.ssh`, `~/.config`, `~/.local`, ...);
     it opens the resolved path again without following links, so a swap after the check leaves nothing shared;
   - a link to a folder, to nothing, or to one of those places is refused.
   (This applies to what the actor has to share; what is under a folder the app can write is given as the real path, 4.4, and the link rule is not needed there.)
   A refusal says where the link points: `the file you chose is a link to <target>: choose the original file (<why>)`. A Save under the name of an existing link is
   always refused, and so is a link in a parent folder when the folder that holds it is one the app can write (the actor knows the app's write grants).
   The app gets the name of the target, not of the link (`notes.txt` -> `real.txt` is opened as `real.txt`); a Save-as under that name is the document of `real.txt`.
4. **What the app can already reach is not shared.** After the dialog, each path the portal returned is looked at before anything is opened: the canonical folder part (so `/home` and
   `/var/home` are the same on both sides) plus the name; if that is under a folder the app can write (its own folders, `rw` home paths and user folders: the same list as for the
   links), the answer carries the REAL address (`file://` + the canonical path) and nothing is shared: no document, no descriptor of the host opened by the actor, nothing to swap. This
   is the case of `~/Scaricati` for qBittorrent (`xdg_dirs = download`): its "Save at" keeps a real path, not `/run/user/<uid>/doc/<id>/...` (a FUSE path, slow for a torrent). It
   holds for a file, a folder, and a name that does not exist yet; a link there is the app's business, because the kernel judges what it opens (a link to a place outside the folders
   is refused by Landlock when the app follows it). The same rule applies to the files given at the start. Anything else (outside the folders, or only under a read-only one) is a
   document as before, with the rules of 4.3.
5. The descriptor goes to the document portal in the same call; the portal stores the folder's file handle and the name, and checks them again at each
   later access, so a swap after the choice is caught by the portal as well.

## 5. Threat model of this part

| Threat | Result |
|---|---|
| The app asks the portal for a path of its choice | not possible: the app only asks for a dialog; the actor shares what the dialog returned |
| A compromised router names a file to share | the router has no such message: the actor takes the paths from its own request to the portal |
| A compromised router asks for many dialogs | one dialog per copy at a time, 5 per minute per copy, each visible to the user |
| The app labels the dialog to mislead ("Save game", really a folder) | possible, same as Flatpak; limited to what the user chooses |
| A symbolic link made by the app in its own folder | nothing is opened by the host there (4.4): the app gets the path and the kernel judges what it opens; a link made elsewhere is followed only to an ordinary file outside the hidden places of the home (4.3) (file dialog; a drag follows every link, §11) |
| A swap of the file between the choice and the sharing | the descriptor is the file; the portal checks folder handle and name later |
| The app gets more than the user chose | `read`/`write` on the chosen file or folder only; no `grant-permissions`; a folder gives its subtree, as the dialog says |
| Grants outlive the app | `remove` revokes them; `--purge-data` deletes them (3.5) |
| Another local process calls the document portal | out of scope, same as any Flatpak desktop: the portal trusts the user's session |
| The portal's answer is not the portal's | the actor takes the owner's unique name from `GetNameOwner` and checks the sender of the `Response` |
| The app asks for the files of a drag that was not dropped on it | it needs the key; the router passes only `RetrieveFiles` with a key, and whoever retrieves first gets the files (§11); an app with `x11` could read a key that travels over X11, and an app in front could read the key of a file copied in a GTK 4 file manager from the clipboard (THREAT-MODEL.md KL-7, read in the sources, not measured; the same for Flatpak) |
| The app starts a drag through the portal, or adds files to one | refused by the router (`StartTransfer`, `AddFiles`, `StopTransfer`) |

Residual: a dialog the user confirms for a folder gives the app that folder for as long as the grant stays. The note in the install text and
the Panpak app (step 10b) are what the user has to see it.

## 6. Tests planned

In the lab (private bus, fake portal that answers the dialog with chosen paths, real document portal not needed): the shape checks of the router, the
filtering of options in the actor, one dialog per copy, the symlink refusal, the abandoned dialog (`Response` 1), the app that dies during the dialog, a
second copy at the same time. Fuzz: the frame of the file chooser (`fuzz_frames`), the arguments of the three methods in `fuzz_router`.

On the VMs (Bluefin and Fedora KDE, the user powers them on one at a time):

1. Text Editor: open a file with the dialog; save a new file; save as; save over an existing file (the file on the disk after each); close and start
   again and see the recent file work.
2. qBittorrent: open a `.torrent`; pick the download folder; start a download; restart the app and see the folder still there.
3. Files given at the start: `panpak run <app> file`, double click and "Open with" from the file manager (GNOME, KDE) for one file, several files, a
   folder, a file that does not exist yet (Text Editor), a link and a file in a folder the user cannot read; the second launch while the first copy runs.
4. `panpak remove` with the grants present: the list is empty afterwards and the user's files are intact; with `--purge-data`: the store has no entry for
   `panpak.<id>`.
5. Both dialogs are the desktop's own (GNOME and KDE), with the app window as parent.

## 7. Cost

Added to opening a file, besides the time the user spends in the dialog: the router's handling of three messages (about 50 microseconds each, measured in
the 13p), the frame to the actor and back (below 0.1 ms), the open of the file and the `AddFull` call, which is one round trip to the document portal plus the
invalidation of its FUSE cache **[estimate: 1 to 5 ms]**, and the first access through the FUSE instead of the disk **[estimate: tens of microseconds per
call, more for many small files]**. Measured in the code phase on both VMs: `AddFull` latency, open/read of a document against the same file on the disk,
and a large file transfer in a document folder.

## 8. Decisions of the owner (taken)

1. The actor, not the router, calls the portal (2 and 3.2). It costs one more host-side module; it keeps the router out of the decision about files.
2. `FileChooser` properties are answered by the router (3.7), not passed from the portal.
3. `grant-permissions` and `delete` are not given (3.1).
4. A final symbolic link is followed only in the cases of 4.3, and refused with the place it points to otherwise (changed after the test on the VM: a plain refusal made a link in `~/Documents` unusable).

Answers (owner): 1 and 2 yes; 3 yes, with the message `the file you chose is a link: choose the original file` (user-facing text in the language of the
desktop is the job of step 10b; the English text is the source); 4 `panpak grants` is postponed (the grants will be shown in the Panpak app, step 10b);
5 file arguments at the start are part of step 11 (3.9). qBittorrent keeps `xdg_dirs = download`; Text Editor has no `xdg_dirs`; `pack` prints a note, not an error.
6 (added later) the table of permissions of section 9 is part of step 11, with `dbus_own` taken out of the install text.

## 9. One table of permissions (part of step 11)

### 9.1 Why

The words that tell the user what an app may do are written in three places today: `describe_permissions` (the text of `install` and `update`), `added_permissions` (what an
update adds) and the documents (PANPAK-FORMAT.md 3.1, the README). They drift, they are English only, they do not say how serious a permission is, and they are technical
("the PipeWire and PulseAudio sockets of your session"). One of the lines is wrong: `dbus_own` ("the app can own X on your session bus") has had no effect since the private
bus. Step 11 adds the permission that matters most to a user ("the files you choose"), so the wording is made once, here.

### 9.2 The table

A new module of the core, `panpak_core::permissions`, holds a table. Each row has a stable `id`, a level, an icon, a sentence in plain words (the message id for gettext),
a longer sentence for "what this means", and the function that says which rows a manifest turns on and with which values (ports, folder, access, path, scheme).
The result for a manifest is a list of items `{ id, level, icon, text, detail }` in the language of the user; nothing else formats a permission.

Levels (names for the user: Normal, Attention, High risk, Very high risk; in code `Normal`, `Attention`, `High`, `NotIsolated`): **Normal** is what a well-behaved app does and costs the user nothing
in privacy; **Attention** gives the app something of the user's (data, a device, the network); **High risk** gives it a power over other programs or over the whole
session; **Very high risk** (added with PANPAK-FORMAT.md §3.1.14) means that the app can leave the isolation: it asks to run with full access to the computer, or it
has the bus of the whole desktop. The level can depend on the values (a folder read-only or read-write, a home path that is a secret).

Proposed rows (the owner decides the levels; the sentences are the English source of the translation):

| id | Level | Icon | Sentence |
|---|---|---|---|
| `files-chosen` | Normal | file | Open and save the files you choose in the file window of your desktop |
| `launch-files` | Normal | file | Open the files you start it with (Open with, double click, command line) |
| `files-dropped` | Normal | file | Get the files you drag onto it (§11) |
| `notifications` | Normal | bell | Show notifications |
| `tray` | Normal | pin | Put an icon in the notification area |
| `media-keys` | Normal | music | Be controlled by the media keys of your desktop |
| `url-scheme` | Normal | link | Open the links that start with `{scheme}:` |
| `network-connect` | Attention | globe | Use the network: connect to the ports {ports} |
| `network-listen` | Attention | globe | Accept connections from the network on the ports {ports} |
| `audio` | Attention | microphone | Play sound and use the microphone |
| `folder-read` | Attention | folder | Read the files in your {folder} folder |
| `folder-write` | Attention | folder | Read, change and delete the files in your {folder} folder |
| `home-path-read` | Attention | home | Read {path} in your home folder |
| `home-path-write` | Attention, High risk for a secret place (`.ssh`, `.gnupg`, shell start files, `.local/bin`, autostart, user services) | home | Read, change and delete {path} in your home folder |
| `socket` | Attention | plug | Talk to the local service {socket} |
| `desktop-bus` | Very high risk | warning | Use the message bus of your whole desktop: it can talk to every service of your session |
| `x11` | High risk | window | See and control other X11 apps, what you type in them, and what you copy (it uses X11) |

`files-chosen` and `files-dropped` are shown for an app that gets the portal's file window (always, once step 11 is in); `launch-files` for an app whose menu entry takes files (a `%U`/`%F`
entry or a MIME type). Nothing is shown for what every app has (its own folders, the private bus, the sandbox itself) or for what has no effect (`dbus_own`). The
manifest keeps accepting `dbus_own` (old packages) and the format document says that it has no effect; it is no longer a permission that `update` asks about.

Icons: each row has the name of a symbolic icon of the freedesktop theme (for the Panpak app of step 10b) and a glyph for the terminal and the README (a Unicode
symbol; plain ASCII when the locale is not UTF-8 or `TERM` is `dumb`). The level has its own mark: `[ ]` Normal, `[!]` Attention, `[!!]` High risk, `[!!!]` Very high risk in ASCII, and a colored dot
in a terminal that has colors (`NO_COLOR` is honored).

### 9.3 Where it is used

- `panpak install` and `update`: the list, the highest level first, one line each (`mark icon sentence`), then the questions as now. For an update only what is new, or what went to a
  higher level, is listed ("This update asks for more"). The lines about `dbus_own` are gone.
- `panpak list`: a column PERMISSIONS with the highest level and the number of items (`Attention, 4`). The document of `--json` has no permissions: they are in the one of `inspect`.
- `panpak inspect <package or app id>` (new): verifies the package (as `doctor` does), says the name, version, key fingerprint and origin, lists the permissions with their `detail`
  sentence, and shows the layers of isolation; `--json` gives the same rows with keys and texts (docs/JSON.md).
- README and QUICKSTART: a section "What an app can ask for" is the table rendered as Markdown by `panpak permissions --markdown`; a test fails when the README differs from the
  table, so the README cannot drift.

### 9.4 Translation with gettext

The message ids are the English sentences. Code marks them with `tr!("...")` and `trn!("...", "...", n)` (plural), which `xgettext --keyword=tr --keyword=trn:1,2` understands, so
translators use the usual tools (`msgmerge`, Poedit, Weblate). The files are `po/panpak.pot` (the template) and `po/it.po` (Italian); English needs no catalog.

No C library and no `.mo` files at run time: the runtime is a static musl program. A `build.rs` of the core reads the `.po` files and generates a table in the binary
(sorted ids, binary search; plural forms `nplurals=2; plural=(n != 1)` supported, any other plural rule falls back to English). The language is the first of `LANGUAGE`
(a list), `LC_ALL`, `LC_MESSAGES`, `LANG`; `it_IT.UTF-8` and `it` select Italian, anything unknown selects English. Placeholders are named (`{ports}`), and a test checks that a translation has
the same placeholders as its source.

Tests: every row of the table has a sentence in `po/panpak.pot` and in `po/it.po` (a missing Italian sentence fails the test); the template matches the sentences found in the source
(no external tool needed); the README section matches the table; `install` prints the same items in English and in Italian (`LANG=it_IT.UTF-8`); the level of each row follows the values.

Scope: the table, the words around it in `install`, `update`, `list` and `inspect`, and the names of the levels. The rest of the command line stays English until someone translates
it; the machinery is general, and a message is translated by marking it.

One point for the owner and for AGENTS.md: `po/it.po` holds Italian text, which the rule "nothing in Italian in the repository" does not allow. It is the one place meant to have it; the
check for Italian words must skip `po/*.po`.

### 9.5 Cost

No cost at run time worth saying: the table is a few kilobytes in the binary (about 3 KB for Italian), and `install` already prints these lines. The build does the parse of
two small files.

## 10. Built: where the code differs from the design, and what is tested

**Where it differs** (the text above is the design; these are the decisions of the code phase):

1. The router answers the call with the handle **at once** and sends the `Response` when the user has chosen. The design said "like OpenURI"; a toolkit gives up on a method
   call after about 25 seconds, and a dialog takes longer.
2. `Request.Close` on the handle of a dialog: the router answers it and drops the result. The dialog of the desktop stays open until the user closes it (the actor does not
   close it).
3. `SaveFiles` shares each name with `AddNamedFull`, as `SaveFile` does; it does not make a directory document for the folder. The app can write the names it was given, not
   others in that folder.
4. The router answers the `version` property of `FileChooser` with 4 when the folder `$XDG_RUNTIME_DIR/doc/by-app` exists at the start of the app (the same test that mounts
   the app's document folder), and leaves the interface to the host otherwise. The actor reads the real version when a dialog is asked and ends a `SaveFiles` on a portal older
   than 4. The document portal must be version 2 for `AddFull`, 3 for `AddNamedFull`, 4 for a folder; there is no fallback to `Add` and `GrantPermissions`: the dialog ends
   with a line on standard error.
5. The document portal refuses a descriptor opened with `O_NOFOLLOW` (`Invalid fd passed`, found with the real portal). The actor opens the name with `O_PATH | O_NOFOLLOW`,
   checks it (a link is refused), and gives the portal a second `O_PATH` descriptor made from the first through `/proc/self/fd`, so no name is looked up twice.
6. The files are shared with `write` when the user can write them, and the app may lower that with the option `writable = false`; a folder the same way.
7. A link in a parent folder is refused only when the folder that holds the link is under a place the app can write (its own folders, `rw` home paths and user folders). The
   outer stub fills the list in before the app starts.
8. A refused link, and a file that cannot be shared, also show a notification of the desktop with the message; the line goes to standard error too.
9. **Files given at the start.** An argument is a file when it names something that exists, is written as a `file:` address, or is a path (has a `/`) that does not exist in a
   folder that does (a new file). A bare word that does not exist (`new.txt`, `org.example.App`, `1.2.3`) is left to the app: it could be anything. So
   `gnome-text-editor ./new.txt` makes a new file and `gnome-text-editor new.txt` does not. More than 4096 files: the rest is dropped with a line and a notification. The menu entry that `install`
   writes has `%U` and the `MimeType` of the original `.desktop` file (`desktop.mime_types`, copied by `convert` and `build`), so a file manager offers the app under "Open with" for those types; the desktop, not the package, chooses the default.
10. The table of permissions has the rows `files-chosen`, `launch-files` and `files-dropped` (since the drags, §11) for every app, shown where this system has the document portal's folder.
11. `panpak doctor` says whether the dialog is served on this system. `panpak pack` prints a note for a GTK or Qt app that asks for a user folder with `rw`. The Text Editor recipe
    of the test harness no longer asks for `documents`.
12. **The parent window.** The parent of a dialog is `""`, `x11:<id>` or `wayland:<handle>`; the handle is whatever the compositor made up, and GNOME's has punctuation and spaces
    (`wayland:WR59{Q`_1R>B nNso%~-Y8FWc1!a)gD~`, taken from a core dump on the VM), so any printable ASCII up to 128 bytes is accepted. A first version took only letters and digits and
    refused the Save of Text Editor on GNOME, which no test had seen because the tests used `wayland:abc`.
13. **What the app is told when no file comes back.** Whatever the reason (the user closed the dialog, a second dialog while one is open, a call that was refused, an answer that is not
    valid, the portal not there), the router sends `Response` 1 with `uris` = an empty list, never 2 and never an empty dictionary. GTK 4.18 (the VM) and 4.22 crash with SIGSEGV
    (`g_vfs_get_file_for_uri` called from GTK) on a Save whose answer has no `uris` key, with any code, and with the key they treat 1 and 2 as "dismissed". The reason is on standard error
    and in a notification of the desktop. The frame between the actor and the router keeps its codes (0, 1, 2): the mapping is the last step, in `choose_done`.
14. **One dialog at a time, with a queue.** A second request of the same connection while one is open WAITS (the app gets its handle at once, the answer later, as with the real portal);
    one request may wait, a third is answered "cancelled". `Request.Close` on a waiting request takes it out of the queue (answered, never shown); when the open dialog ends, or is closed by the app,
    the waiting one starts. The actor's gate (one dialog, five a minute per copy) is open before the answer is written, so the next request is never refused for that reason. Before this,
    the second request was answered "cancelled" at once and Text Editor printed `gtk_box_remove` assertions in a second window (not proved to be the cause).
15. **Removal and the identity of the caller.** The menu action `Uninstall` is started by GNOME in the scope `app-gnome-panpak.<id>-N.scope` and by KDE in the service `app-panpak.<id>@<uuid>.service`; the portals read the identity of a caller from the scope
    name when the menu entry exists, so `panpak remove` was "the app" for the document portal, which refuses an app to revoke its documents (`Not enough permissions`). `remove` now always moves itself into
    `panpak-remove-<id>-<pid>.scope` first (the user's systemd on `$XDG_RUNTIME_DIR/bus`), unless it already runs in a `panpak-remove-` unit; no name used by a desktop is guessed; the other calls to the document portal (`AddFull`, `Delete`, `List`) are not affected. Scenario D starts `remove`
    inside a scope named for the app; without the move it fails with the reason of the portal.
16. **Links.** Section 4.3: a link the user chose, in a folder the app cannot write, is followed to an ordinary file (not in `/proc`, `/sys`, `/dev` or a hidden place of the home folder);
    any other link is refused with the place it points to. The same rule applies to files given at the start. Found on the VM, where a plain refusal made `~/Documenti/collegamento.txt`
    unusable although the user had put it there.

**Tested**

- A real GTK 4 program (`tests/gtk_filechooser.py`, headless Sway, a fake portal): `Gtk.FileDialog.save()` gets the answers the router gives (1 and 2 with `uris` = [], and a file) and ends
  normally; the answer without `uris` is tried as a control and reported (it crashes GTK 4.18 and 4.22). It runs in the job of the private bus of the CI.
- Unit tests: the call parser and its option filter (with the real call of GNOME for a Save in a new document), the addresses, the frames and the answer text (`panpak-core/src/filechooser.rs`), the safe open and the link rules
  (`docshare.rs`), the router (`panpak-core/src/dbus/route.rs`: handle at once, one dialog at a time with one waiting, Close of a waiting request, bad calls and bad answers), the actor (`panpak-stub/src/chooser.rs`: filtering, token,
  busy, five a minute), the arguments of a start (`startfiles.rs`).
- A fake desktop portal on a private bus (`tests/fake_portal_files.py`, `panpak-core/tests/chooserhost.rs`): what is asked of the portal, the permissions of each kind of file,
  the order of several files, a folder, a new file, a closed dialog, a link, an address that is not a file, the files at the start, the revoke and the purge, and a portal that is not there.
- The whole path with the real portal front end and the real document portal (FUSE) in `tests/privbus.py` scenario D: the app reads a file through its document path and does not see
  the host path, saves a new file that appears on the host, renames inside the document folder (atomic save), follows a link to an ordinary file and is told "cancelled" for one to a hidden place; an app that can write a folder gets the real address; files given at the start (and
  none of the old `--panpak-open` rule); `panpak remove` started in a scope named for the app takes the grants back and leaves the files.
- Fuzz: `fuzz_chooser` (call, answer text, addresses, frames, start arguments) and `fuzz_router` with the dialog.

**Not tested yet** (needs the desktops; the owner starts the VMs one at a time): the dialogs of GNOME and KDE as the user sees them, Text Editor and qBittorrent with the real
dialogs, a large transfer in a document folder, "Open with" and a double click from the file managers, the second launch while the first copy runs, and the list of grants in the
settings panels of the desktops.

## 11. Files dropped on the app (drag and drop)

**What a toolkit does.** When a file is dropped on a window, GTK 4, Chromium, the apps of KDE Frameworks and Qt from 6.12 (on Wayland) read the MIME type `application/vnd.portal.filetransfer`
(or `application/vnd.portal.files`) of the drop: a key. With it they call `RetrieveFiles` of `org.freedesktop.portal.FileTransfer` on the
document portal and get the paths. The sender (Files, Dolphin, a browser) made the key with `StartTransfer` and `AddFiles`.
A Qt app without KDE Frameworks and with Qt up to 6.11 does not ask the portal: it reads the addresses of the files, which
lead somewhere only in the folders the app reaches, as in Flatpak. Qt 6.12.0 and 6.12.1 wait only 10 ms for the answer, so a drop on such an app may give nothing (a later fix waits
5 s). All this on Qt and KDE is read in the sources (Qt 6.8.3, 6.11.0 and 6.12.0), not measured. Without an answer
of the portal the app gets nothing: before this, Chromium in Panpak did nothing on a drop (the app had no document portal on the bus).

**What the runtime does.** The router answers for the document portal on the bus where it serves the file dialog, serves only
`RetrieveFiles`, and passes the key to the actor (PANPAK-FORMAT.md §9.5, *Files dropped on the app*). The actor calls `RetrieveFiles` as a
host program, so the portal answers with the real paths, and gives each file to the app the way the dialog does (4.3, 4.4): under a folder the
app can write, the real path; any other file or folder as a document of `panpak.<id>` for the session, read, and write where the user can
write it. The rules of the dialog for links cannot hold: a sender such as GTK 4 opens the dragged file following its links, so the portal
gives the actor the path of the file or folder a link points to, with no link in it. The actor opens that path with no link followed and
decides from the destination (**Destination**, below).

| Case | What the app gets | Measured |
|---|---|---|
| a file of the home outside the view | `/run/user/<uid>/doc/<id>/<name>`, read and write; the app saved into it and the file on the host changed | `tests/privbus.py` G; the VM |
| a transfer the sender opened read only, of a file the user can write | the same, read and write (**Write**, below) | G |
| a file the user cannot write | the same path, read only; a write is refused | G; the VM |
| a folder | its document folder; the app lists it and makes a file in it | G; the VM |
| many files in one drag | all, in order (in parts of at most 64 addresses between the actor and the router) | G (300: the first and the last read); the VM (500: the first and the last in place, the last read; 0.198 s for the call, the start of a copy included, n = 1, host load 1.87 with the VM on) |
| the same key a second time | `Invalid transfer` when the sender uses `autostop` (GTK, Chromium, Qt from 6.12); with KDE Frameworks the key works until the data of the drag or of the clipboard goes away (read, not measured) | G; the VM |
| a key of a drag meant for another app | with a sender that uses `autostop`, whoever retrieves it first gets the files; the other gets `Invalid transfer`; the app of Panpak cannot read the document of the Flatpak app that took the drag first (the other direction was not shown: the two apps got the same document) | the VM |
| an invented key | an error; no document is made | G; the VM |
| `StartTransfer`, `AddFiles`, `StopTransfer` | refused by the router | G; the VM |
| 25 calls with invented keys from one copy in a minute | 20 reach the portal, 5 are refused | the VM |
| a link the app could have planted, to a hidden file or a hidden folder of the home | nothing; a notification says why | G; the lab run of the rule |
| a link to a whole main folder, and the whole main folder itself (Pictures), for an app that does not reach it | nothing; a notification says why | G; the lab run of the rule |
| the whole Pictures for an app with `xdg_dirs` pictures `rw` | its own path of the view, as before | G; the lab run of the rule |
| the home folder | nothing; a notification says why | G |
| a file of the runtime folder of the user (`$XDG_RUNTIME_DIR`) | nothing; a notification says why | G |
| a file in a plain folder named `gvfs` in the runtime folder (not a FUSE mount), and that folder | nothing; a notification says why | G |
| a file of a real share of GVfs (sftp to another machine or a container), and the share as a whole | the file; nothing for the share as a whole | the VM, with the mouse (to do before the merge); the rule in unit tests |
| a file on a removable drive (`/run/media/<user>` or `/media/<user>`) | the file | G, only when a drive the user can write is mounted; skipped in the runs so far (privbus-G.txt) |
| a file inside a main folder | the file | G |
| a hidden file in a project, a file in the trash folder of a drive, a hidden folder in `~/snap` | nothing; a notification says why | G |
| a visible file in `~/snap` | the file | G |
| a file in `~/.var/app`, in the data folder of the user (Panpak's own included) | nothing; a notification says why | G |
| a file in `~/bin` and in `~/Applications` | nothing; a notification says why | G |
| the folder that holds the home, `/` | nothing; a notification says why | G |
| `/var/tmp`, `/etc`, `/mnt` as a whole; a file of `/etc` | nothing for the folders, with a notification; the file | G |
| the runtime folder as a whole, `/run/lock`, `/proc/version`, `/dev/shm` | nothing; a notification says why | G |
| a folder of sockets of the user in `/tmp` | nothing; a notification says why | G (when the home of the lab is under `/tmp`) |
| a main folder that is a link to another folder (`~/Music` → `~/disk/Music`): a file in it, and the folder | the file; nothing for the folder | G |
| a file swapped for a link after the sender offered it | nothing; a notification says why | G |
| a file deleted after the sender offered it; 4097 files | nothing; a notification says why | G |
| a document of the portal (a file the sender reaches only through the portal) of a plain file, and of a hidden file | the plain file, read only; nothing for the hidden one | G (xdg-desktop-portal 1.21.1) |
| the folder of a document in the portal's own tree (`doc/<id>`) | nothing; a notification says why | G |
| a file the user can no longer read (its mode changed after the sender offered it) | nothing; a notification says why | G |
| a folder that holds a main folder (`~/disk` with `~/disk/Music`), a folder of programs on `PATH` (`~/src/tools` with `bin` on `PATH`, and `~/src`), moved program data (`~/sync` with the password store in it); the files next to them | nothing for the folders, with a notification; the files | G (the data folder itself cannot move in the lab, since Panpak keeps its apps there: the password store takes its place, read by the same rule) |
| a `.desktop` file directly on the desktop; another file there | nothing for the launcher, with a notification; the file | G |
| a file in a work folder of File Roller (`~/.fr-XXXXXX`), and a hidden file in it | the file; nothing for the hidden one, with a notification | G (the folder made by the test, not by File Roller) |
| `/tmp`, `/media`, `/run/media` and `/media/<user>`, `/run/media/<user>` as a whole (those that exist); a file of `/var/tmp` | nothing for the folders, with a notification; the file | G |
| a file or folder of an sftp share of this machine, as any user, by the names and addresses that the system itself knows (`localhost`, its host name, an address of an interface, `127.1`, `0.0.0.0`, `[::1]` as GVfs writes it), through GVfs and kio-fuse; `admin:` | nothing; a notification says why | unit tests of `droprule.rs`; the VM, with the mouse where a share can be made (to do before the merge) |
| `List`, `Lookup`, `Info`, `GetMountPoint`, `Add`, `AddNamed`, `AddFull` of the document portal | `ServiceUnknown` from the proxy | G |

**Write.** The portal does not tell a host caller whether the sender opened the transfer for writing: it applies that flag only when it gives
the files to a Flatpak or Snap app itself (`document-portal/file-transfer.c`, xdg-desktop-portal 1.22.1). GTK 4 opens every transfer for
writing, and so does Qt from 6.12, on Wayland (read; Qt up to 6.11 starts none itself). Chromium as a sender does not, nor do the apps of KDE
Frameworks such as Dolphin (`kurlmimedata.cpp`, read, not measured). So the actor gives write where the user can write the file, as the
dialog does: the same as Flatpak for a drag from Files and the other GTK apps, more than Flatpak for a read-only transfer (a download dragged out of Chromium, a file dragged from Dolphin: a Flatpak app would get it
read only). Owner decision of 2026-12-21; known limit in THREAT-MODEL.md KL-7.

**Destination.** The portal stores the path of what the sender opened as the kernel shows it, with no link in it. The actor opens that path
with no link followed at any step, so a link found there was put in place after the sender offered the file, and the drag gives nothing
(Flatpak gives a link to a file of the same folder; the actor does not). It then decides on the object it has opened. For a file or folder
that is not under a folder the app can write (its own folders and the folders of its permissions with `rw`), a drag gives nothing, and a
notification says why, in the places of the table below (the full rule is in PANPAK-FORMAT.md §9.5). A folder the app has read only is
refused whole too, since a drag would give it write. Without a known home folder, name of the user or runtime folder nothing is given. The maintainer approved
the table on 2026-12-21, before the code; "Flatpak" is what a Flatpak app gets from the same drag (read in the portal's sources).

| Place | What the app gets | Flatpak |
|---|---|---|
| a file or folder of a main folder, of another visible folder of the home, of a drive, of `/tmp`, `/etc`, `/usr` | given | given |
| a main folder as a whole (also on another disk); the home folder or a folder that holds it (`/home`, `/var/home`, `/`) | refused | given |
| a hidden name anywhere in the path (`~/.ssh`, `~/src/x/.git`, `~/Documents/.env`, `.Trash-1000` of a drive, `.mozilla` in `~/snap`, hidden names of other users' homes and of shares) | refused | given |
| the work folders of File Roller (`/tmp/.fr-XXXXXX`, `~/.cache/.fr-XXXXXX`, `~/.fr-XXXXXX`): files taken out of an archive | given, apart from hidden names inside | given |
| where programs keep settings and data: the XDG base folders wherever they are, GnuPG, the password store, `~/.var/app` (also its visible parts) | refused | given |
| folders of programs that the system runs: the folders of the home on `PATH`, `~/bin`, `~/.local/bin`, `~/Applications` | refused, the files in them too | given |
| a `.desktop` file directly in the desktop folder (a launcher the desktop runs) | refused | given |
| a folder that holds, below its top, a main folder, a folder of programs or a folder of program data (`/mnt/data` with the music folder on it, `~/src/tools` with `bin` on `PATH`) | refused as a whole; the rest of what it holds is given | given |
| `/tmp`, `/var/tmp`, `/media`, `/media/<user>`, `/mnt`, `/run/media`, `/run/media/<user>`, `/etc`, `/usr`, `/opt`, `/snap`, `/boot`, `/srv`, `/var`, `/nix`, `/nix/store`, `/sysroot`, `/ostree`, also as they are resolved (`/var/mnt` on atomic systems), the root of a share, each as a whole | refused | given |
| a folder of the user in `/tmp` or `/var/tmp` that holds a socket (`ssh-XXXX`, `tmux-<uid>`) | refused | given |
| `/proc`, `/sys`, `/dev`, the runtime folder of the user and `/run/user/<uid>`, the rest of `/run` apart from `/run/media` | refused | given |
| a share of another machine in GVfs (`$XDG_RUNTIME_DIR/gvfs`, `~/.gvfs`) or kio-fuse (`$XDG_RUNTIME_DIR/kio-fuse-*`), when the table of mounts shows a FUSE mount of the user there: its files and folders | given | given |
| a share of this machine as any user (sftp of GVfs; sftp, fish or `file` of kio-fuse; host `localhost`, a name of the machine as the system knows it, a loopback or unspecified address, an address of an interface), or `admin:` | refused, files too: drag them from their own folder | given |
| a document of the portal (`$XDG_RUNTIME_DIR/doc/<id>/...`: a file the sender reaches only through the portal, as a Flatpak app does with a file it was given by the file dialog or by Open With) | judged as its real file, given read only; refused with a portal older than 1.19 | a grant of the real file: the same document for a document of one file, a new document for a file inside a document of a folder (read in the portal's sources, not measured) |
| the folders of the portal's own tree (`doc`, `doc/<id>`, `doc/by-app/...`) | refused | given (deduced) |
| a file or folder swapped for a link after the sender offered it | refused | a link to a file of the same folder is given |

The notification for a main folder says the two ways that work: drag the files or folders that are needed, or give the folder with the
dialog of the app; the notification for a folder that holds a main folder, a folder of programs or of program data names what it holds. The
rows that a lab can make without a share, a drive or a real sender are cases of `tests/privbus.py` G (the table above says which); the rule
itself is tested on paths, shares included, in the unit tests of `panpak-core/src/droprule.rs`. A file moved between the opening and the check gives
nothing too, with a notification; no test covers it (it is a race). A socket in a folder given through the portal is listed by the portal, but
a connection to it is refused (measured from the host, on both paths of the document, socket-through-portal.txt). Known limits
(THREAT-MODEL.md KL-7): a link that the app made in a folder it can write, to a single file or an ordinary subfolder that it does not reach,
gives it that file or folder if the user drags the link onto it; a folder that is given brings what it holds, hidden names inside it too; the
rule goes by path, so the same files reached another way (an SMB or NFS export of the home from this machine, a bind mount, a hard link, a
port of another machine forwarded to this one, a share by a name of this machine that only the DNS knows) are not known as such; a share of `localhost` on a port forwarded to a VM or a container is
refused (copy the file to an ordinary folder, or choose it with the dialog); in a folder given from a GVfs share of another machine the app
may reach, through links, all that the remote account reaches (measured on a VM, the same for a Flatpak app); `~/.var/app` is refused also where a Flatpak app keeps the user's work; with a portal
older than 1.19 a document of the portal is refused.

**Flatpak apps as senders.** The portal records the path of the file that the sender opened, turned into a path of this machine, and
gives it as it is to an app that it does not see as sandboxed, which is how the router takes the files for a Panpak app
(`xdp_app_info_get_path_for_fd` and `file_transfer_execute`, the same in xdg-desktop-portal 1.18.4, 1.21.1 and 1.22.1). A Flatpak app
that reaches the file with its own permissions (`filesystems=host`, `xdg-download`, the home) gives the real path, judged as any other
file (measured with the mouse from Loupe and from the downloads of Brave). A Flatpak app that has the file only through the portal gives a
document of the portal, judged as above, and refused with a portal older than 1.19 (Ubuntu 24.04 has 1.18.4).

**Copied files.** GTK 4 offers a copied file on the clipboard also as a transfer of the portal, so an app that reads the clipboard while it is
in front can take a file copied in a GTK 4 file manager in the same way, without a paste (read in the GTK sources, not measured; Flatpak apps
can do the same). The permission screen says it in the row `files-dropped`.

**Limits.** At most 4096 files per drag, only against abuse; one drag of a copy at a time and 20 a minute, apart from the dialogs; at most 4
calls of one connection waiting in the router. The documents are for the session (no `persistent`), as the portal makes them for a Flatpak app.

**The VM** is Fedora Silverblue 45 with xdg-desktop-portal 1.22.1 and Flatpak 1.18.4, on 2026-12-21, with two probe apps and a Flatpak app and
a script that plays a GTK 4 sender (`docs/bench-data/drag-and-drop-2026-12-21/`). G is the private bus lab with the real document portal of
the machine. With the mouse, on the same VM on 2026-12-22, Files as the sender and Chromium as the receiver
(`docs/bench-data/drag-mouse-vm-2026-12-22/`): files and folders arrive from the home, from a USB drive, from an sftp share of another
machine, from Recent and from the results of a search, and a file copied in Files arrives with a paste; files arrive from Loupe and from
Brave, both Flatpak; the trash gives nothing (Files offers only `trash://` addresses and no transfer, so the runtime sees nothing); an sftp
share of this machine is refused with its notification. Not measured: the end of a transfer when its sender goes away, a drag on X11 (XDND),
Dolphin as the sender, a Flatpak app that has the file only through the portal as the sender.
