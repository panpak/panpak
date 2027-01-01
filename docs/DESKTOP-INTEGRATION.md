# Desktop integration (step 7b): design

Status: designed, then implemented on branch `desktop` (from main 0deab15). The sections below are the design; the last section,
"As built", lists what changed on the way, what was measured and what is left.

Goal: an app installed with Panpak behaves in the menu like a native app. The right icon, actions that
show up at once, no reference to a path that can disappear, clear messages. The `.desktop` file stays thin
and stable, so that no one ever has to rewrite the entries of all users by hand.

## 0. What the code does today

Read from the code of 0deab15; nothing here was run for this document.

- `.desktop` generation is already a closed template (`desktop_file` in `panpak/src/main.rs`). The package
  contributes only the name, the window class and the URL schemes, each validated and escaped. The `.desktop`
  file of the original app is never copied. So the keys that must not come from a package (`Exec`, `TryExec`,
  `DBusActivatable`, `X-GNOME-Autostart-*`, a free `MimeType`) are already absent by construction. Section 3
  keeps this and makes it a tested rule.
- The entry is written at `install`; `update` rewrites it only if one exists or the app declares schemes.
- `Exec` points at the launcher in `~/.local/bin/<id>`. The launcher is a shell script that runs
  `<store>/runtimes/<abi>/panpak-stub run <store>/apps/<id>/current`. Both paths are in the store.
- The "Uninstall" action runs `installed_panpak()`, which is `current_exe()` of the `panpak` that ran
  `install`. This is defect 41: a `panpak` in a test folder or a build directory ends up in the entry.
- Files are written with a temporary file, fsync and rename (`write_replacing`); a runtime stub is installed
  the same way (`install_file_atomically`), which is why a running app does not give "Text file busy".
- There is no icon: no manifest field, no extraction, no `Icon=` line (defect 11).
- `remove` already prints what it removed, what it kept and the data it left; no app gives `PANPAK-E2004`.
  `list` already has a header, aligned columns and an empty-store message. Section 5 lists what is still
  missing.
- The scope shortcut (`unit_gives_id` in `panpak-stub/src/dbus_layer.rs`) accepts `.scope` and `.slice`
  with an optional one-word launcher. It does not accept `.service`.

## 1. Icon (defect 11)

### Source

The package. A new optional key in `[desktop]`:

```toml
[desktop]
icons = ["usr/share/icons/hicolor/256x256/apps/audacity.png", "usr/share/icons/hicolor/48x48/apps/audacity.png"]
```

- Paths are relative to the tree of the package, like `entry`; same path rules as `entry` (no `..`, no
  absolute path, no link in the way).
- At most 6 files. The size comes from the PNG header, never from the path or the file name.
- `panpak convert` fills it from the AppImage: `.DirIcon`, then the `.png`, `.svg` and `.svgz` files of the matching name at the root, in
  `usr/share/icons/hicolor/*/apps/` and in `usr/share/pixmaps`: the one after `Icon=` without the end `.png`, `.svg`
  or `.xpm` that some entries have, and the whole one when that has no file. `--icon <file>` gives a PNG or an SVG by hand;
  when that cannot be used, the icon of the app is.
  `panpak pack` takes the key from `panpak.toml`.
- AppStream (`usr/share/metainfo/*.metainfo.xml`) is left out of this step; it can name an icon later
  through the same key.

### Where it goes

Nowhere: the icon is **not copied**. The entry says `Icon=<store>/apps/<id>/icon.png`, **the same path for every version of the app**: a link that the runtime
keeps pointing (relative, so the store can be moved) at a PNG file of the installed tree (`<store>/trees/<root>/...`; the package puts the files that
`[desktop] icons` names in `.panpak/icons/<side>.png`). The rule for the file is one and deterministic (`panpak_core::desktop::icon_in_tree`): **of the PNG files
named, the one with the largest side; of two with the same side, the first in the list.** A file counts only if it is a regular file reached without a link
(no component of the path below the tree is a link: the path stays inside the store), of at most 256 KiB, and its header says a square PNG of 16 to 1024 pixels
(the whole file was checked when the version was installed or updated). **An SVG of a package is never chosen**: the host would parse an untrusted
document outside the sandbox; `install` and `update` refuse a package that lists one, and `pack` draws it into a PNG first (see "SVG: decision" below).
**An app without a usable icon** gets `Icon=<store>/apps/<id>/icon.svg`, its initial on a coloured square, and the link is taken away.
*Why a link and not the path of the tree:* the path of a tree changes with every version, so every `update` changed the entry (and asked the person to log in
again, because the shell keeps the old entry of an app already started in the session), and the dock icon of that app broke when the old tree was collected.
With the stable path the entry of an update does not change at all (no NOTE about the menu for the icon), and what the link names is always in the store: the
link is moved by one rename (`panpak_core::desktop::point_icon`) by `install`, `update`, `rollback`, `repair`, the lazy rewrite at the start of an app, and
`reconcile`, after `current` names the version and before anything of the old one can be collected; it goes with the folder of the app at `remove`. The folder
`apps/<id>` is in the store, which an app cannot write (its own files are in `userdata/<id>`), so the app never chooses what the link names. A file or a folder
at the name `icon.png` is not ours: it is not replaced, and the command says so. If an update changes the icon itself, a desktop that has already loaded the
file may show the old picture until the next login (not seen; the path is the same).
What is given up against a themed name in the user's `hicolor`: the toolkit no longer chooses a size (one PNG is scaled; GNOME Shell never scales a file up
beyond its own pixels, so the largest one is used), a theme or the user cannot override the icon of the app by name, and there are no symbolic or dark variants
(Panpak ships none today). Where it works, by the sources (GNOME Shell and GLib: a path becomes a `GFileIcon`; KDE: `KIconLoader` takes an absolute path as it
is; notifications of GNOME and KDE accept a path): the menu, the dock, the overview, alt-tab, the window of the app (matched by `StartupWMClass`, not by `Icon=`),
and notifications. Not verified: the task manager of Plasma, the dialogs of the portals, other desktops.

**Earlier versions of panpak copied the icons** to `~/.local/share/icons/hicolor/<W>x<H>/apps/panpak.<id>.png` (`Icon=panpak.<id>`). Those copies are taken away
at the first `update`, `repair` or `remove` of the app, and only the ones that panpak made: a regular file with that name in a `<S>x<S>/apps` folder whose bytes
are an icon of a version that the store still names (`current`, `previous`, `pending`; the BLAKE3 hash of the file is compared). A file with that name and other
bytes, a link, the icon of another app and anything else in the folder stay (the command says which one stays); no folder is removed. An entry written by an
earlier panpak (`DESKTOP_VERSION` 1) is rewritten at the next start of the app or command, with the path of the tree.

### Safety

The file is untrusted input that is decoded by host libraries outside the sandbox (gdk-pixbuf in GNOME Shell
and in file dialogs, Qt in KDE). Rules, applied by `install` and `update` before anything is written, and by
`pack` and `convert` so that a bad icon never gets into a package:

- Format: PNG only. The 8-byte signature must be exact.
- Chunks are walked with their CRC. Allowed: `IHDR` (first, once), `PLTE`, `tRNS`, `IDAT`, `IEND` (last, once,
  nothing after it). Any other chunk makes the file be refused by `install`. (The first version also allowed `gAMA`, `sRGB`
  and `pHYs`; see 8.7: the cleaning step drops them now.)
- Size: file at most 256 KiB. Width and height each from 16 to 1024 (so at most 1 Mpx and 4 MiB decoded),
  square, 8-bit depth, colour types 0, 2, 3, 4, 6, not interlaced. The interlaced mode is refused because it
  is a second decoder path that no icon needs.
- The `IDAT` data is inflated with a bounded inflater (`flate2` is already a dependency of the CLI, the stub
  does not use this code) and must give exactly `height * (1 + row bytes)` bytes, no more and no less. A
  decompression bomb stops at that bound. We do not decode pixels; we only prove that a standard decoder
  will find the stream it expects.
- The file stays as it is in the tree, after the check. Nothing is re-encoded: a re-encoder would be a second
  parser to trust. Nothing is copied: the entry names the file of the tree by path, and the tree is read-only (write bits stripped, Landlock, a
  read-only mount in the view), so the host decodes the bytes that were checked.
- Fuzz target `fuzz_icon` on the validator (same corpus style as `fuzz_wayland`), plus unit tests for each rule
  above and a test that every valid PNG from a small corpus (several encoders) is accepted.

### SVG: decision

Chosen on 2026-12-27: no SVG in a package, and **an SVG becomes a PNG of 512 pixels when the package is made** (PANPAK-FORMAT.md §3.1.3 has the order). `panpak/src/app_icon.rs` runs the image library of the
system (GdkPixbuf with librsvg, by Python) in a closed process: no network, only the files of the system, limits of memory and time (THREAT-MODEL.md). The PNG that comes out passes the check of every icon.

- The author's icon shows, and the same on GNOME and on KDE, whose drawing library does masks and clips in part. Of 291 SVG icons (80 of GNOME apps, 206 of KDE apps, 5 of AppImages), 290 were drawn and the one left is a template with nothing in it (2026-12-27).
- No library is added to Panpak. Where Python or a part of the library is missing, the package is made with the next icon and the text names the package of the system to install.
- What it costs: the bytes of the PNG depend on the library, so the same AppImage can give different packages on two systems. On one system the package is the same each time.
- One error of the files is corrected before they are drawn: a mask in the units of the drawing that says no size is cut by the standard to the area around the icon, and shapes that were moved from far away are
  lost. It gets a hundred times the size of the icon.

Not chosen: the SVG in the package after a check with a closed list (the desktop would draw it outside the sandbox, and KDE draws part of them wrong), and a drawing library inside Panpak.

### No icon

The initial of the name on a coloured square (`panpak_core::initial`), written as `<store>/apps/<id>/icon.svg` by `install`, `update`, `rollback` and `repair`; it is never in a package. The colour comes from the id, so it is always
the same. A letter with an accent uses its plain one; a name of another alphabet uses the first letter or digit of the last part of the id. For an app installed by an earlier panpak the menu shows it after the next `update` or `repair`.

### Tests and cost

Tests: the validator rules (accept and refuse); install writes, update replaces and removes old sizes,
remove deletes only ours; a link in the destination is refused; `convert` of the AppImage fixture finds its
icon; `tests/icon_pictures.py` draws pictures that say the colour of some points, and one hostile file for each limit. Cost at start: the link is looked at, and for an app without
an icon its small SVG is compared; the picture is not read. Cost at install: the validation of a file of at most 256 KiB, below 5 ms.

## 2. A stable `panpak` and a stable stub (defect 41)

### Choice

Three fixed paths in the per-user store, written by `install-runtime`:

```
<store>/bin/panpak            the CLI (copy), used by the menu action and the background jobs; a newer panpak replaces it at its first command that changes the installation
<store>/bin/panpak.version    the version and the date of the code of that copy
<store>/bin/panpak-stub       a symbolic link to runtimes/<abi>/panpak-stub, the best ABI installed
<store>/runtimes/<abi>/       as today, one folder per ABI
```

- `install-runtime` from a release tarball already has both binaries; it installs them with
  `install_file_atomically`. From a bare stub (`install-runtime <stub> --allow-unsigned`) there is no `panpak`
  to copy, so it installs the stub only and `<store>/bin/panpak` stays as it was. `install`, `apply` and the rewrite of a launcher then
  copy the running `panpak` into `<store>/bin/panpak` when that file is missing; they, and any other command of a newer `panpak` that changes
  something (through `<store>/bin/panpak.version`, below), replace it when it says
  an older version than the running one (`--version`; one rename, under a lock of the folder, so that two
  installs at once cannot end with the older one). At the same version the date of the build decides: `panpak --build-epoch`
  prints it (`SOURCE_DATE_EPOCH` when it is set at build time, else the date of the last commit that touched the code, so a commit
  of documents or of the reference hashes does not change the binary; nothing when the build knew neither). Only a strictly newer
  (version, date) replaces; a stored build that has no date counts as date 0; a running build with no date never replaces one of
  the same version. It is never replaced by an older version or by an older or the same build (a dev build run from a test folder
  must not overwrite a newer installed CLI), and never when it is a link or does not say its version: the user is told. A build from a
  tree with uncommitted changes has the date of the last commit, so it is not told apart from the committed one. `install-runtime` replaces it too, from a release,
  and writes the version in `<store>/runtimes/release`; a release older than the installed version is refused without `--allow-downgrade` (RELEASE.md).
- `<store>/bin/panpak.version` says the version and the date of that copy (`<version> <date>`, or `?` for a copy that does not say
  its version); it is written when it changes. The sandbox helper that comes with a `panpak` goes beside the copy with it, and the same build puts back one that the copy lost (PANPAK-FORMAT.md §9.10). The commands that change the installation read it
  (`install`, `update`, `apply`, `rollback`, `repair`, `remove`, `hide`, `show`, `open`, `install-runtime`, `desktop-integration`, `keep-previous`, `allow-internet`, `allow-unsafe-versions`, `allow-own-programs`, `protected-action`, `background`, `doctor --fix`, `gc` without `--dry-run`, `data clear`, `data unlock` and `config set`), and `doctor` reads it to say when the copy is newer: a `panpak` that is newer replaces the copy
  as above and then installs its own runtime, unless the installed one is of a release or of a later build; an older one touches nothing and `panpak doctor` says so. Every other command does not:
  those that only read, those of an author (`pack`, `convert`, `build`, `resign`, `release`, `init`, `key`, `keygen`) and a command
  that is not known. A build run from a test folder against your installation does not replace the copy or install its runtime
  (`build` without `--stub` embeds the `panpak-stub` next to the running `panpak` and installs nothing; run from the copy in the store (or with a
  `panpak-stub` that leads into the store), it takes the installed runtime only when it comes from the same build, else it asks for `--stub`). When
  such a command writes a launcher again (a store moved to another path), it makes the copy only when it is missing. The background jobs run
  the copy, so a new build from the sources is used by them from its first command that changes the installation; `build.sh` asks for it at its end
  (`PANPAK_REFRESH_STORE=1 panpak config`), except with `--no-install`, which builds and leaves the installation as it is. Without the file (a store of an
  older panpak) the copy is asked once. `install-runtime` removes the file when it replaces the copy.
- The launcher and the entry use only these paths: `Exec=... <store>/bin/panpak-stub run <store>/apps/<id>/current`
  in the launcher and `<store>/bin/panpak remove --ask <id>` in the action. Nothing refers to the folder
  where the user happened to run `panpak`.
- The link is switched with `symlink_atomic` (rename of a new link over the old one) after the new
  `runtimes/<abi>/panpak-stub` is in place, so it never points at a missing file.

### An update of the runtime while an app is open

- Each file is replaced by a rename of a complete, synced file. A running process keeps its open inode (the
  old file); the next start sees the new one. The "Text file busy" error only comes from writing into a
  mapped executable, which this never does (it is already tested for the stub).
- The `panpak` copy is replaced the same way. The menu action starts a new process each time.
- A start that overlaps the switch reads the link once, so it runs one stub or the other, never a mix.
- The old `runtimes/<abi>` folder is never deleted by `install-runtime`. Launchers written before this
  step point there and keep working; the store GC (step 8) must treat a launcher's runtime path as a
  reference. This is a constraint for step 8, noted there.

### Which ABI does an app run on

Today each launcher is written with the best ABI at the moment of `install` or `update`. With the link it
follows the best ABI installed. The stub already refuses an app whose `min_runtime` is above its ABI
(`check_runtime`), and a newer ABI runs older apps by the ABI promise. If this proves wrong for some app,
the pin is a one-line change in the launcher. Open question 1.

### Alternatives discarded

- Make the stub do `remove --ask`: the stub is the part that runs next to untrusted apps; it should not grow
  a removal path with dialogs.
- Put `panpak` in `~/.local/bin`: the user's `PATH` entry, may be shadowed or removed, and `panpak` is not
  an app launcher.
- Keep `current_exe()` but check that it is inside the store: a `panpak` that lives elsewhere would give an
  entry with no action, and defect 41 would be hidden, not fixed.

### Tests and cost

`install` from a test folder leaves no path outside the store in the launcher or the entry (a test that
greps both for the folder of the test binary). `install-runtime` twice while a fake app holds the old stub
open: no error, the old process keeps running, the next start uses the new stub. Cost at start: none (a
link in the same directory tree; one more `readlink` inside the kernel path walk, below 5 microseconds).

## 3. The thin, versioned `.desktop`

### Content

```
[Desktop Entry]
X-Panpak-Desktop-Version=3
X-Panpak-App-Id=<id>
Type=Application
Name=<from the package>
Exec="<home>/.local/bin/<id>" --panpak-from-desktop %U
Icon=<store>/apps/<id>/icon.png     (or icon.svg, the initial)
Terminal=false
Categories=Utility;
StartupWMClass=<from the package, if declared>
MimeType=x-scheme-handler/<scheme>;<type>/<subtype>;...   (the declared URL schemes, then desktop.mime_types)
Actions=Uninstall;

[Desktop Action Uninstall]
Name=Uninstall
Name[de]=...  (as today)
Exec="<store>/bin/panpak" remove --ask <id>
```

- The two `X-Panpak-*` lines come right after the group header, so the stub reads the version from the first
  128 bytes.
- `Exec` is the launcher in `~/.local/bin` (it handles "open this one file"). The flag
  `--panpak-from-desktop` before `%U` marks what the desktop adds; the launcher takes it off and gives it to the runtime in the environment
  (PANPAK-FORMAT.md §3.1.14). The launcher itself gets a
  header `# X-Panpak-Launcher-Version: <n>` with the same rule as the entry, so the two stay thin and
  replaceable.
- The window class stays optional. Without it the desktop may not group windows under the entry; `convert`
  already warns about that.

### Which fields come from the package, which Panpak imposes

| Field | Source | Rule |
|---|---|---|
| `Name` | package | validated (no control characters, length), escaped as a Desktop Entry string |
| `StartupWMClass` | package | `valid_wm_class` |
| `MimeType` | package, schemes and file types | `check_scheme_name`, `check_mime_type`; `x-scheme-handler/<scheme>;` and `<type>/<subtype>;` items and nothing else |
| `Icon` | Panpak | `<store>/apps/<id>/icon.png` if the package has an icon, else `icon.svg` beside it, the initial |
| `Exec`, action `Exec` | Panpak | fixed paths of section 2, quoted by `desktop_exec_arg` |
| `Type`, `Terminal`, `Categories`, `Actions` | Panpak | fixed |
| everything else | nobody | not written |

Never written, whatever the package says: `TryExec`, `Path`, `DBusActivatable`, `X-GNOME-Autostart-*`,
`X-GNOME-Settings-Panel`, `Hidden`, `NoDisplay`, `OnlyShowIn`/`NotShowIn`, `Keywords`, any extra `Actions`, a
`MimeType` that is not a declared scheme or file type, any key a future spec adds. The generator is a template with
holes, not a filter on a copied file, so a new key cannot get in by a mistake in a deny list.

Tests: a test that parses the output and checks that its set of keys is a subset of the table above; a
hostile package fixture (names with newlines and `Exec=` in them, a scheme with `;`, a `wm_class` with
`=`) gives either a refusal or a file that passes the same subset check; the existing escaping tests stay.

### Lazy update

The format will change (new keys, a different `Exec`). Instead of a migration that rewrites every entry at
`install-runtime`, the stub does it at the next start of the app:

1. The constant `DESKTOP_VERSION` is compiled into the code that generates the entry. That code moves from
   `panpak/src/main.rs` into `panpak-core` (`desktop.rs`), so the CLI and the stub share it.
2. At start, after the app is known and before the view is built, the outer stub reads the first 128 bytes
   of `$XDG_DATA_HOME/applications/panpak.<id>.desktop` and looks at `X-Panpak-Desktop-Version` and
   `X-Panpak-App-Id`.
3. Equal: nothing to do (this is the case almost always). Older: rewrite as in section 4. Newer than the
   code: leave it alone (an old stub must not undo a newer entry). Missing file: leave it (the user may have
   removed it; `install` makes it). The marker missing or the id different: not ours, leave it.
4. A failure to write is logged under `PANPAK_DEBUG` and never stops the start.

The stub has what it needs: the verified manifest (name, class, schemes), the store layout (the stable
paths of section 2) and the icon state (one `stat`, only in the rewrite case). Several starts at once are
safe: each writes its own temporary file and the rename is atomic; the content is the same.

Cost: the normal case is one `openat`, one `pread` of 128 bytes and one `close`, about 10 to 20
microseconds. Measure: a stage `desktop check` in `PANPAK_DEBUG`, and a new column in
`tests/startup_budget.py` with the entry current against no entry. Target: below 0.1 ms; the budget test
fails above 0.3 ms. The rewrite (rare, once per version bump) costs the fsync, a few ms, and is shown in the
same stage.

### A store that was copied to another path

The launcher (a shell script) and the entry hold the absolute path of the store, so a home that is copied or moved still names the old place. The
CLI repairs this, not the stub (the old launcher is what would start the stub): every command that opens the store (`list`, `doctor`, `update`, `apply`,
`rollback`, `repair`, `remove`, `install`, `gc`, `config`, `open`, `data`, `permissions`, `inspect`; not `background` and not `apply --at-start`) reads the
launcher of each installed app, a small file, and compares it with the text it would write now. When they differ and panpak wrote the launcher, it writes the launcher and then the
entry again (the entry is rewritten even when its version is current) and says so on standard error. A launcher or an entry that panpak did not write is
not touched. `tests/store_move.py` copies a home and checks that the launcher starts the app after one command.

Alternatives discarded:

- Rewrite all entries at `install-runtime`: it would touch files of apps that are not being started, can
  fail half way, and needs the manifest of each app.
- Keep the version next to the app in the store (`apps/<id>/desktop-version`): one more file to keep in
  step; the entry itself is what the desktop reads, so it is the thing to check.
- Compare file content: needs the whole generation at every start.

## 4. Atomic write and the menu (defect 40)

Writing is already a temporary file in the same directory (hidden name, `O_EXCL|O_NOFOLLOW`), fsync of the
file and rename. To add: fsync of the directory after the rename, so the new entry also survives a crash.

Whether the menu notices is a question about GNOME Shell and cannot be answered from the code. What is known
from the sources, to be confirmed:

- GNOME Shell watches the `applications` folders through GIO (`GAppInfoMonitor`) and rebuilds its app list on
  a change. A rename into the folder is a `moved_to` event, which it handles.
- `update-desktop-database` only rebuilds `mimeinfo.cache` (URL schemes and MIME types). It does not matter
  for actions and icons.
- Hypothesis for defect 40: the Shell keeps its object for an app that is a favourite or that is running, and
  does not reload it when the file changes.

Experiments for the Bluefin VM (to ask for it when the code is ready; each one on a fresh install of a fake
app, with the file changed while the Shell runs):

1. Write by rename, as today. Does a new action or icon show in the overview, in the dash and in the
   right-click menu? Variants: the app is a favourite; the app is running; neither.
2. Same, plus a `utime` on the `applications` folder (a change event that does not depend on the rename).
3. Same, plus `update-desktop-database`.
4. Icon only: new `hicolor` file with and without `gtk-update-icon-cache`.
5. Same checks on the host with GNOME, in a second session of the real user, only if the VM result is
   unclear. Nothing is installed in the real home by us.

How to look: `Gio.DesktopAppInfo` from a script in the session for what the files say, and the Shell's own
view through a screenshot of the dash and the menu in the VM (no unsafe mode, no extension).

Decision rule: if (1) is enough, nothing is added. If only (2) or (3) helps, `install` and `update` do it. If
nothing helps for a favourite or running app, `install` and `update` print one line: "The menu may show the
new entry after the next login." That is honest and costs nothing; hacking the Shell is not an option.

## 4b. Hide, show and the entry the portals need

The portals know an app by its entry `panpak.<id>.desktop`: the identity `panpak.<id>` is given only when the entry can be loaded. For a second owner of an id both are `panpak_<16 digits>.<id>` (PANPAK-FORMAT.md 6.11), here and in the
rest of this page. `NoDisplay=true` keeps it. **No entry,
`Hidden=true` (what "Delete" of a menu editor writes, the same as "the app was deleted from the desktop") and a missing launcher take it away**; the router then closes
the portals that need an identity (PANPAK-FORMAT.md, the identity).

- `panpak hide <id>` / `panpak show <id>`: the way to take an app out of the menu. The choice is in the state of Panpak, the file `menu-hidden` of the app folder (not
  only in the entry), and the entry is written with `NoDisplay=true` (created if it is missing). Every write of the entry (install, update, the lazy rewrite, `doctor
  --fix`) reads that file, so an update does not bring the app back. `panpak list` says `(hidden from the menu)`, `list --json` and `inspect --json` have
  `menu_hidden`, `inspect` and `doctor` say it in a line.
- `panpak doctor` checks the entry and the launcher of every installed app: a missing entry and an entry with `Hidden=true` are a `KO` line with the
  two ways (`panpak doctor --fix`, `panpak hide <id>`), a missing launcher a `KO` line with `panpak doctor --fix`; the lines are in plain words and translated (for example
  "{name} was hidden by a menu editor, so its notifications are off. ..."), and `inspect` says the same line. What they mean is this section. `doctor` repairs nothing by itself. `panpak doctor --fix` writes the entry (visible, or `NoDisplay=true` for an app
  that was hidden with `panpak hide`) and the launcher again; an entry that Panpak did not write is not replaced (an error).
- The first start that finds the entry missing, or hidden by a menu editor (`Hidden=true`), asks the person once (`panpak identity-lost <id>`, started detached by the stub): "{name} is no longer in the menu. Do you want to keep it hidden? Answer and {name} will work fully again." with the buttons "Not now" (the default of the window), "Yes, keep it hidden" (`panpak hide`) and "No, put it back in the menu" (`panpak doctor --fix` for this app). **Only a pressed button writes**: a closed window, an ignored or expired notification, a window tool that fails or cannot open a display write nothing; the app starts with the portals that need an identity closed, the mark `identity-told` of the app folder keeps the question from coming again until the entry is right again (a `hide`, a `--fix` or a hand-made repair), and `panpak doctor` and `panpak inspect` say what is wrong with the two ways. A missing launcher alone is not asked (`doctor` says it, `--fix` writes it). The window is one of `zenity` or `kdialog` (docs/DIALOGS.md), only with a display that can be reached (a local `DISPLAY` or `WAYLAND_DISPLAY` naming a socket that is there, or a `DISPLAY` of another host); otherwise a notification with two buttons; with no graphical session and no session bus nothing is asked.
- An entry that is a link is not read (it is not judged `Hidden`); a link to a file that says `Hidden=true` still takes the identity from the app, and `doctor` does not see it.
- Not done: the same check for entries that other programs write in other folders for the same app (the portal also reads those).

## 5. `list` and `remove` messages (defect 39)

Already in place (from the code): `list` has a header, aligned columns and a line for an empty store; `remove`
prints what was removed, what was kept and the data it left; an unknown id gives `PANPAK-E2004` and an error
exit. To be confirmed by running them in the first test (not done for this document).

To change:

`remove` of an installed app:

```
removed <id> <version>: freed <size>
  launcher <path>
  desktop entry <path>
  icon <path> (one line, or "icons: n files")
  app files <path> (<size>)
kept: settings and data in <path> (<size>); delete them with `panpak data clear <id>`
the runtime and the shared blobs stay.
```

- `<version>` is the version of `current`; `<size>` is the sum of what was deleted, computed from the same
  facts that `list` prints (package and tree). The shared blobs are not counted and the text says so. Data
  and cache are shown as kept or deleted, never mixed into the freed size unless `--purge-data` deleted them.
- A removal with a problem still ends with `PANPAK-E2003` and a non-zero exit, as now.

`remove` of an app that is not installed (also the second run):

```
panpak: <id> is not installed: nothing to remove (it was removed already, or never installed). `panpak list` shows the installed apps.
```

with code `PANPAK-E2004`, exit 1, nothing on stdout, and no "removed" line. If only leftovers remain
(data of a removed app), the message says "no app, but data is left in <path>" and what removes it.

`list`:

- Empty: `no apps installed. Install one with `panpak install <file.panpak>`.`
- The explanation line of the columns goes to the end, after a blank line, so that the table is not
  mixed with prose; `--json` is unchanged.
- A status line for an app whose files are damaged names the next step.

Alternative discarded: an option to make a missing app exit 0 (`--if-installed`). A script can test
`panpak list --json`; the explicit error is the message the issue asks for.

Tests: the output of each case against a fixed isolated HOME (full text, not a substring); exit code of the
second `remove`; sizes computed equal the bytes on disk before and after.

Cost at start: none.

## 6. The scope the desktop made: all launchers

### Rule

Systemd's convention for desktop launchers (the one the XDG "Systemd and desktop environments" notes
describe):

```
app[-<launcher>]-<app id>[-<random>].scope
app[-<launcher>]-<app id>[@<random>].service
```

Components are separated by `-`; a `-` inside a component is written `\x2d` (systemd escape). `<app id>` for
us is `panpak.<id>`, or `panpak_<16 digits>.<id>` for a second owner of the id.

What matters is what the portal reads, because a wrong guess brings back the bug of step 7 (the portal
sees the terminal's identity). So the parser has two parts, and the shortcut needs both to agree:

1. The convention parse, by components, with the unescape: gives (launcher, id, random, kind). It accepts
   `.scope` (random after `-`) and `.service` (random after `@`), launcher present or not.
2. The portal's rule as of the version we know (the regular expression in `PORTALS-STUDY.md`). The shortcut
   is taken only when the portal reads the same id. For a `.service` name, or any shape the installed portal
   does not read, we do not take the shortcut and make our scope. First implementation task: read the portal
   source of the versions in Bluefin and on the CI runner to see whether `.service` is read at all. If it
   is not, the `.service` form is parsed, tested and documented, but never takes the shortcut.

The ambiguity of a launcher word is not a problem for us: every id here starts with `panpak.`, which has a
dot, so it can never be taken for a launcher word (letters and digits only).

If the name matches none of this, we fall back to our own scope without an error (as now). The cgroup name
is read from the leaf; a test also covers a leaf below the unit (a sub-cgroup) and decides whether to walk up.

### Tests

Name table, each with the expected answer for `panpak.org.example.app` and for an id with a dash
(`panpak.org.my-app`, escaped `panpak.org.my\x2dapp`):

- GNOME: `app-gnome-panpak.org.example.app-4242.scope` (yes).
- KDE: `app-org.kde.konsole@1a2b.service` (another app, no); an app with our id in the KDE form
  `app-panpak.org.example.app@1a2b.service` (parsed; shortcut only if the portal reads it).
- No launcher: `app-panpak.org.example.app-7.scope` (yes).
- Another app, another id, a prefix of ours (`panpak.org.example.application`), a suffix, a different
  launcher word, missing `app-`, `.slice`, an empty random, a random with a dash, an unescaped dash in the id,
  an id that includes `\x2d` where ours has a plain dash (and the reverse), and non-ASCII (all no).
- The existing tests stay; the table is shared with `tests/dbus_filter.py`, which runs the real systemd for
  the GNOME shape and for a hand-made name of the KDE shape (`systemd-run --user --unit=...`).
- Not tested here: a real KDE session (none is available). The KDE shapes come from the convention, not from
  a run; the document says so.

Cost: string work on one name at start, below 5 microseconds.

### When the desktop moves the stub after the start (D7, 2026-12-01)

GNOME asks systemd for `app-gnome-<id>-<pid>.scope` with `PIDs=[<pid>]` 30-50 ms after a start from its menu, once, without looking at
where the process is, and systemd moves the stub out of the scope it made: in 3 of 5 starts from the menu of GNOME 51 the app ended in two
units. The runtime never waits for the desktop (PANPAK-FORMAT.md §9.5). Instead:
- it asks for its scope with `Delegate=yes` (`StartTransientUnit` with `PIDs` moves processes into a new unit without it, which is what the
  desktop does; the user's systemd moves processes into an existing unit, `AttachProcessesToUnit`, only when that unit is delegated; a manager
  that refuses the delegation gets the scope without it);
- for the first second after its start a thread of the stub reads its cgroup every 5 ms. When it finds the stub in another scope: if the
  scope it made is empty (or its cgroup cannot be read), the whole app is taken to be in one unit and nothing is done; if the new scope is one
  that the portal reads as `panpak.<id>` and the scope it made still holds processes of the app, it moves every process of the new scope back
  (`AttachProcessesToUnit`), and the desktop's scope, empty, ends; if the new unit is any other, it does nothing;
- the receiver of the open channel is started after the scope, so it is in the unit of the app too.

When a move seen in the first second leaves the app in two units, the stub writes it in the journal and in the file `scope-split` of the
folder of the app in `$XDG_RUNTIME_DIR` (one line, tab-separated: the scope made, the unit now, the D-Bus name of systemd's answer or
`foreign` or `other`, the reason), only when the move failed; every start removes it first. `panpak doctor` says it in plain words, with
an advice chosen by that error: "close and reopen" only for the errors that a test showed to go away at the next start, otherwise that it is
a limit on this system. A move after the first second is not seen. The app works in every case; only systemd and the user see two units.
`doctor --details` adds one line: the unit the part is in now (its name as systemd gives it) and the reason, translated by the kind of error. A unit that is not
the app's (its name does not carry `panpak.<id>`, or it is not a scope): Panpak does not move parts out of it. An answer of systemd: systemd's own message,
after the name of its error, as systemd wrote it, without its last full stop (it goes between brackets). Anything else: "the reason is not known"; Panpak's own words in the file are not shown.

Measured in one session at the menu of GNOME on a VM (Fedora 45 Silverblue 45.20261119.1, systemd 262, qBittorrent 5.3.0, 2026-12-01; the owner at the menu,
starts alternated): **main (f335997) 5 splits in 10 starts from the menu, the branch of this change (ee8efe4) 0 in 15** (10 from the menu, 5 from a
terminal). In one start the stub was moved at 21.5 ms and was back in its own scope at 39.5 ms. First frame of the window, medians of the first five
starts of each: 0.295 s and 0.286 s. A stop of GNOME's scope of a split app (main) closes the whole app, the processes left in Panpak's scope too, with
no notice. No error of systemd is in the list of the errors of one start yet: the branch never failed in the session, and the failure cannot be caused by
hand, because systemd refuses to take the delegation away from a running scope ("Cannot set property Delegate, or unknown property."). The texts of
`doctor` were read in Italian and English with a note made by hand (the stub moved into a unit that is not the app's), with the build before the
translation of the reason; the translated reason is checked by a unit test, not yet on the VM.

## 7. Order of work and questions

Order: (a) the generator moves to `panpak-core`, with the version, the key-set test and the stable paths;
(b) stable `panpak` and stub; (c) the icon validator, with fuzz; (d) install, update and remove of the icon;
(e) lazy update in the stub, with the budget numbers; (f) messages; (g) the scope parser; (h) the VM run for
section 4, which decides the last line of `install`.

Costs at start, together: one 128-byte read of the entry (target below 0.1 ms) and the name parse (below
5 microseconds). Nothing else runs at start.

Decisions on the three open questions (taken before the implementation):

1. The launcher follows the `bin/panpak-stub` link (best ABI). A runtime update switches the link with one rename.
2. `install` copies `panpak` into the store when there is none and replaces one that is older than the running one (see
   `<store>/bin/panpak.version` above); a newer one, a link or a copy that does not say its version stays.
3. An app with only an SVG got the generic icon; since 2026-12-27 the SVG is drawn when the package is made ("SVG: decision"). For step 13 (build from source) there is a constraint:
   **the build converts an SVG icon to PNG, in the usual `hicolor` sizes, inside the build image, so that only checked PNG files
   reach the user's host.** The rasteriser then runs where the source is already built and trusted to the same degree as
   the build itself, and the host never decodes an SVG that came with a package.

## 8. As built

### 8.1 What differs from the design

- `install` and `update` write the entry first and the launcher second (each by a temporary file and a rename). The portals know an app by its entry
  `panpak.<id>.desktop`, and the launcher is the way to start it, so a start that goes through the launcher always finds the entry (the test point
  `install.entry_written` stops the command between the two writes: `tests/failpoints.py` checks that the entry is there and the launcher is not). The
  lazy rewrite below keeps its order (the launcher first, the entry second): the entry it rewrites already exists.
- The entry and the launcher share one version (`DESKTOP_VERSION`, in `panpak-core/src/desktop.rs`): the check reads the entry; when it
  is older, the launcher is rewritten first and the entry second. The launcher carries the number in `# X-Panpak-Desktop-Version: <n>`.
- The check does not depend on the second line: it reads 128 bytes and looks for a complete `X-Panpak-Desktop-Version=<n>` line in them. A
  version that is not inside the window (or no version at all, as in the entries of the first version) is taken as old and the file is rewritten
  (if it is a regular file that panpak wrote for the app). The generator puts the key second only so that it is always inside.
- The icon check is in a new crate, `panpak-icon` (it needs `flate2`, which the static stub must not carry). Fuzz target `fuzz_icon`.
- `panpak --version` was added: the check that the stored `panpak` is older runs `bin/panpak --version`.
- If the stable stub link is missing (a store from before this step that was not touched by `install`, `update` or `install-runtime`), the lazy
  update writes nothing; the entry then stays as it was. Any of those three commands makes the link.
- The icon of a rewritten entry is taken from the old entry (`Icon=panpak.<id>` stays), so the stub never has to look at the icon folder.
- `remove` of an id with only data left and no `--purge-data` is `PANPAK-E2004` with a message that names the data and the command that
  deletes it; with `--purge-data` it deletes them, but for the files that look like documents (PANPAK-FORMAT.md §9.6).

### 8.2 Scope names: what the portal reads (the first task of the step)

Read in xdg-desktop-portal, branch `main` at commit `987607a8e5be0ee8a54462b068985fa99e522abc`, file `shared/xdp-app-info-host.c`:

- `get_app_from_pid`: asks `sd_pid_get_user_unit(pid, &unit)`; returns "not a desktop app" if that fails or if the unit does not start with
  `app-`; passes the unit to the parser; builds `<app_id>.desktop` and asks `g_desktop_app_info_new`. **If that entry does not exist,
  the app is not known** (so the lazy update must never remove an entry, and a missing entry makes the portal treat the app as a plain host
  process).
- `_xdp_app_info_host_parse_app_id_from_unit_name`: two expressions, the first for `.scope` and `.slice`
  (`^app-(?:[[:alnum:]]+\-)?(.+?)(?:\-[[:alnum:]]*)(?:\.scope|\.slice)$`), the second tried only when the first does not match, for services
  (`^app-(?:[[:alnum:]]+\-)?(.+?)(?:@[[:alnum:]]*|\-autostart)?\.service$`); the id found is unescaped with `cunescape` in relaxed mode.
- So the portal does read `.service` units, with an optional `@<random>` or the old `-autostart`. The version installed on this machine
  (1.21.1) gives the same answer: `tests/dbus_filter.py` starts the app in `app-gnome-panpak.<id>-<n>.scope`, `app-panpak.<id>-<n>.scope` and
  `app-gnome-panpak.<id>@<n>.service` with `systemd-run --user` and the portal logs `app_id=panpak.<id>` each time. **Decision after review: the
  shortcut is for `.scope` units only.** Portals older than 1.21 may not have the second expression; one of those would see an app that runs in a
  service under the identity of the unit's launcher (the error of step 7). So for a service the runtime makes its own scope, as from a terminal
  (`tests/dbus_filter.py` checks that the app is then in `app-panpak.<id>-<8 hex digits>.scope`). The parser still reads services
  (`portal_reads_id`), so that the rule is written out in full and tested; only `unit_gives_id` (may the scope be skipped) is limited to scopes.
- `panpak-core/src/unitname.rs` is the same two rules by hand, plus `user_unit_of_cgroup`, which is what `sd_pid_get_user_unit` does with the
  cgroup path (after `user@<uid>.service`, the first component that is not a slice, so a process in a sub-cgroup belongs to its service).

KDE and others were checked by name only (the tests use `app-org.kde.konsole@1a2b.service` and `app-plasma-...` as other apps); no KDE session
was available.

### 8.3 Measured

Machine and build: the one used for the earlier steps, release musl binaries, `tests/startup_budget.py --runs 200`, no D-Bus.

| What | Median | p90 |
|---|---:|---:|
| Check of the entry when there is nothing to do (`package checked` to `menu entry checked`) | 0.04 ms | 0.05 ms |
| Entry and launcher older: both rewritten (two files, `fsync` each) | 7.8 ms | 8.6 ms |
| Fixed cost of a start, the same kind of run (budget 30 ms) | 23.9 ms | |

The figures are in [`bench-data/menu-entry-check.csv`](bench-data/menu-entry-check.csv) (2026-11-06; the commit of the build was not recorded).

The check costs a fraction of the run-to-run noise of the fixed cost (the step-7 figure was 24.5 ms). The rewrite happens once per
version change of the template and per app, the first time the app starts after a runtime update. `tests/startup_budget.py` fails
above 0.3 ms for the first case, twice in a row.

### 8.4 Not done here

- Update of an installed app by `panpak update` (HTTP) uses the same icon functions as `install`; it is covered by the code path and
  by the shared tests, not by an end-to-end update test with icons.
- An older panpak installs a package with `desktop.icons` and ignores the key: the app has the generic icon (see 8.6).

### 8.5 The menu in GNOME Shell (section 4, tested)

Machine: the Fedora-based virtual machine (GNOME Shell 50.6, Wayland). The Shell cannot be asked from outside (`Eval` and the screenshot
service are refused), so a small Shell extension, used for the test only and removed afterwards, wrote to a file what
`Shell.AppSystem.lookup_app()` knew of an entry: found or not, the actions, the icon, running or not. The script is `tests/menu_refresh.py`;
the VM was cleaned (extension, files, favourites, store) at the end.

What was found:

1. **A change of the entry by `rename` is enough. Nothing else is needed**: no `update-desktop-database`, no touch of the folder. The Shell
   emits `installed-changed` 5.15 s after the file changed (three measurements: 5.15, 5.17, 5.15 s), and the new actions and the new `Icon=`
   are there. The same with the app in the favourites. Icon files written before the entry were found by the icon theme at the same time (the
   `Icon=panpak.<id>` name was resolved; no `gtk-update-icon-cache` was run).
2. **Defect 40 is real and has a cause: once an app has been started in the Shell session, the Shell keeps the entry it had.** Tested with a
   user copy of the terminal's entry (`Actions=Alpha` changed to `Bravo`, then `Charlie`, `Delta`) while the terminal ran, after it closed,
   and again after it closed with a different content: the Shell reloaded (`installed-changed` every time) but kept `Alpha` for the app
   that had run. A new login, or a reload at a time when the entry was not there, shows the new one: after the file was removed (the
   Shell found the id missing, 5 s) and then written again, `Charlie` appeared 7 s later.
3. The lazy update at the start of an app therefore changes the file for the next session, not for the one in which the app was started
   from the menu. This is a limit of the Shell, not of the file: the entry on disk is right.

Decisions: no removal-and-recreation of the entry (it would make the app vanish from the menu for 5 s or more and flicker the dock),
no extension, no `update-desktop-database` for actions or icons. `install` and `update` print one line when they replace an entry with a
different one: "the menu entry changed. If the app was already started in this desktop session, the menu may show the old actions or name
until you log in again". The lazy update at start stays silent (it cannot print to anyone). Not tested: KDE Plasma and other shells; the dash
extensions of the VM (dash-to-dock) were active and use the Shell's own app objects.

### 8.6 Changes after the first review

- The shortcut for the desktop's own unit is limited to scopes (section 8.2). The path from the GNOME menu was measured again after the
  change: fixed cost 25.3 ms (median launcher 26.2 ms, direct 0.9 ms) against 25.8 ms before, so it is unchanged; from a terminal 40.3 ms in the same session
  (37.9 ms in the earlier run; the difference is the run-to-run spread of the systemd call, see the CSV).
- A key or section that this panpak does not know in a `panpak.toml` is `PANPAK-E0008` with a message that says what to do. The refusal exists only in
  `pack` and `convert`: an installed package is read by an older panpak with the unknown fields ignored (`check_panpak_toml_schema` is not called by `verify`).
  The earlier statement in 8.4 that an older panpak "cannot install" a package with `desktop.icons` was wrong: it installs it and shows no icon.
- `tests/update_icons.py` tests `panpak update` with a changed icon, a removed size, a new size and no icons at all, and that the icons of another
  app and the old sizes are handled; it runs in the CI.

### 8.7 Icons of real applications (found by the harness) and the cleaning step

The first run of the harness with the desktop binaries showed two defects of the first version:

1. Real PNG icons carry other chunks (Audacity: `tEXt` and `cHRM` in all six sizes), so the strict list refused every one of them and the app got the generic
   icon. Decision: **one deterministic function, `panpak_icon::normalize`, used by `pack` and by `convert`**, keeps `IHDR`, `PLTE`, `tRNS`, `IDAT` and
   `IEND` byte for byte and drops every other chunk (text, colour profile, gamma, colour primaries, resolution, time, background, animation, unknown
   ones); pixels and image data are untouched and `tRNS` stays, so a palette icon keeps its transparency. The input must have right checksums in every chunk and
   end with `IEND`; data after `IEND` is dropped. The result goes through `check`. Normalizing twice gives the same bytes. `pack` leaves the tree
   alone and puts the cleaned file in the package; both tools print the chunks removed, per icon. `install` stays strict: only already clean files.
   Tests: a palette icon with `tRNS` among a dozen other chunks gives the file that has only the kept chunks (byte-identical, `tRNS` unchanged); twice is the same;
   `pack` twice gives the same package; the fuzz target also checks that whatever `normalize` makes passes `check` and is stable.
2. `convert` copied a link or `.DirIcon` into `.panpak/icons/` in the unpacked tree, and the top-level `.panpak` is reserved for the licenses (MuseScore failed to
   convert). Then a path that goes through a folder that is a link (`usr -> .` in the Audacity AppImage) named a file that is not in the package, and a
   second try that wrote into `usr/share/icons/panpak` had the same problem, plus a worse one: writing through a link of an untrusted AppImage can leave the tree.
   Decision: **icons are never written to the tree.** `convert` reads them (a link followed only inside the tree, also in a folder on the way) and hands them to `pack`
   in memory; `pack` cleans them and adds them to the package as generated entries `.panpak/icons/<side>.png`; the signed manifest points there. `.panpak/` is the
   space that only `pack` writes (licenses and icons); a tree that contains it is refused. `desktop.icons` in the `panpak.toml` given to `pack` lists *source*
   files, which `pack` reads only as regular files of the tree. `convert` does not write that key at all: all its icons go in memory, in a fixed order
   (`.DirIcon`, `<icon>.png` at the root, the `hicolor` sizes by name), the first of two with the same side stays and a note names the other.

### 8.8 Audit of what `convert` writes into the unpacked tree

| Write | Before | After |
|---|---|---|
| The folder of the tree | `temp_dir()/panpak-convert-<pid>`: a predictable name in the shared `/tmp`, removed and made again (a race), left behind when an error came before the end | `mkdtemp` (0700) in `panpak/convert/` of the cache folder (on disk, not `/tmp`), removed by a guard on every way out, at a Ctrl+C too, and by the next conversion or `panpak gc` when the process was killed (a lock on the folder says that nobody uses it; on a network folder it is only named) |
| Folders of the AppImage | `create_dir_all(path)`: follows links | `TreeWriter::make_dir`: `mkdirat`/`openat` with `O_NOFOLLOW`, name by name, mode 0755 |
| Files of the AppImage | `create_dir_all(parent)`, `File::create(path)` (follows a link, truncates), `set_permissions(path)` | `create_new_rw_file` (`O_EXCL \| O_NOFOLLOW`, read and write: `convert` rewrites the interpreter through the same descriptor), mode set on the open file |
| Links of the AppImage | `create_dir_all(parent)`, `symlink(path)` | `symlinkat` on the folder descriptor |
| Wrapper scripts `bin/.panpak-run`, `bin/.panpak-exec` | `create_dir_all(bin)`, `fs::write`, `set_permissions` on the path, all through a link `bin` | `replace_file` through folder descriptors; a `bin` that is a link makes `convert` fail |
| `panpak.toml` | `fs::write(tree/panpak.toml)`: an AppImage with a link of that name made `convert` overwrite the file the link points to | `replace_file`: the link itself is removed, then the file is made with `O_EXCL` |
| Icons | (first versions) `.panpak/icons/`, then `usr/share/icons/panpak/`, in the tree | none: handed to `pack` in memory |
| Removal of the tree | `remove_dir_all` at the end of the success path only | the guard, always; it does not follow links |

What `convert` only reads: the existence check of the entry (`is_file`, follows links, no effect), the first 4 bytes of the entry (ELF or not), the
ELF head of the `AppRun` (does it name an interpreter), the names of the files of a web engine and the paths that end with `resources/app.asar` or
`resources/app` (§7.9), for an Electron app its code (at most 512 MiB, as text), the walk for the AppStream file (skips links; at most 64 files `*.xml` of at most 1 MiB in `share/metainfo` or `share/appdata`), the walk of `detects_libcups` (skips links; the first 4 bytes of every regular file, and the whole of each ELF file for its
`DT_NEEDED` names), the `.desktop` file that it just wrote itself, and the icons (read inside the tree only). `pack` reads the tree with `lstat` and opens regular files only.

`install` and `update` also print a non-blocking warning when the manifest of a signed package has keys this panpak does not know
(`unknown_manifest_keys`), since an older panpak would otherwise just show no icon. The critical fields with a minimum version are for step 9.

### 8.9 The cost of the icon folder for Qt apps, and why `hicolor` is out of the view

The harness showed QOwnNotes starting 110 ms later and qBittorrent 60 ms later once the icons were in `~/.local/share/icons/hicolor`. An A/B on the same home
(with and without that folder) reproduced it; the stub was ruled out (the stage times are the same, and the step 7 stub and the new one give the same medians), so the time is
inside the app. `strace -f` on QOwnNotes, for the file system calls only:

| | file calls | `access()` | failed `access()` | window |
|---|---:|---:|---:|---:|
| no user icon folder | 9,270 | 1,252 | 470 | 0.395 s |
| `~/.local/share/icons/hicolor` without cache (as installed) | 49,099 | 41,029 | 40,247 | 0.499 s |
| the same with `index.theme` and `icon-theme.cache` (`gtk-update-icon-cache`) | | | 470 | 0.401 s |
| `~/.icons/hicolor` without cache | | | 40,247 | 0.501 s |
| `~/.local/share/icons/mytheme` (a theme nobody uses), without cache | | | 470 | 0.392 s |

Cause: Qt reads `icon-theme.cache` of the system `hicolor` (3 calls) but finds none in the user's, so it tests each icon name in each size folder one at a time (20,640 tries in
the size folders, and the `@2` and `scalable` ones). Only the themes Qt actually searches matter: `hicolor` is always searched, so it always costs; a theme in use that has
no cache would cost the same natively.

(Since the entries name the icon in the tree and nothing is copied, a user with only apps installed by this panpak has no `hicolor` of Panpak's making in that folder, and the Qt apps of the system do not pay this cost; the rule below stays for the folder that other programs fill.)

Rule: **the user's `hicolor` is not given to the app** (`~/.local/share/icons/hicolor` and `~/.icons/hicolor`); the other theme folders are, one by one, so that a theme the user chose
still reaches the app. Alternatives: generate `icon-theme.cache` at install (needs `gtk-update-icon-cache` and an `index.theme`, and goes stale at every install and remove: discarded);
leave the folder and accept 60 to 110 ms on Qt apps (discarded). What the app loses: icons that other programs put in the user's `hicolor`, which it has no use for. Test: `the_user_hicolor_theme_stays_out_of_the_view_and_the_other_themes_in`,
`tests/app_dirs.py` and `tests/view.py` (a readable theme and an invisible `hicolor`).

### 8.10 Found on the way: a lock file left by an app that stops on a signal (not changed here)

qBittorrent (the file is `config/qBittorrent/lockfile` in the private folder; it is a Qt `QLockFile`: the process id, the application name, the host and an identifier, one per line,
and Qt takes a lock for live when that process id exists and has the same name, which is always true in a view that starts again at process id 1). Tests with the launcher and nothing else, in the
harness home (`kill -9` and a signal sent to the app or to every process of the run):

| How the app ended | the mark "in use" | the lock file | next start with the stub alone |
|---|---|---|---|
| `SIGKILL` to the app only | stays | stays | starts (the stub says "removed a stale lock file") |
| `SIGKILL` to every process of the run | stays | stays | starts (same) |
| `SIGTERM` to the app | **removed** | stays | **does not start** (the app takes the lock for live and exits; "LocalPeer: failed to connect") |

So the stale-lock rule of PANPAK-FORMAT.md §9.4 works for a hard kill. The gap is in the rule "an end by a signal that the runtime passed on, or with status 0, is a normal end": a Qt app that gets `SIGTERM`
(a logout, a `kill`, the user's systemd stopping the scope) dies or exits without removing its lock file, and the runtime has just removed the mark that would have made the next start look for it.
Proposal, not applied (it changes the rule of §9.4): when the last copy ends, the outer runtime, which holds the exclusive lock at that moment, runs the same search for stale locks on the private folders
(depth 3, no links followed) before it removes the mark, so a lock file left by a copy that ended on a signal or with status 0 is gone before anyone can start. The cost is at exit, not at start (a walk of a few
small folders), and the start does not change. The alternative, to keep the mark whenever the app ended on a signal, costs a search at the next start and leaves the stale file in the meantime.

## 9. Another app with the same id (defect 51)

**The problem.** The native Text Editor (a Flatpak, a distribution package) and ours have the same name, the same icon and the same window class
(`org.gnome.TextEditor`). The desktop lists two entries that look alike, and a window of ours can be attached to the entry of the other one
(section 8.5, and the report of step 11b): a click on the dock icon then starts the other app.

**What is done (no change to the window, no proxy, no change to the icon).** Only the name in the entry of the menu changes, and only while there is another app with the same id:

- the name is `<Name> (Panpak)`;
- `install` and `update` print one line: `NOTE: <path> is another app with the same id. To tell the two apart, the menu shows this one as "<Name> (Panpak)"`;
- with no other app the entry is as before (no suffix, no line).

A mark on the icon was tried and taken out: it needs the pixels of an icon that comes from the package to be decoded and a new PNG written (a second decoder to trust, outside the
sandbox), for a small gain: in the dock the window still ends under the icon of the other app. If the measure on a real desktop shows that a visual sign is needed, it is to be made inside
a sandbox, as `convert` does.

**How "another app" is decided.** A file `<id>.desktop`, or `<window class>.desktop` when the package sets `wm_class`, in the user's applications folder, in the Flatpak
exports (user and system), in the folders of `XDG_DATA_DIRS` or in the snap one. The entry that Panpak itself wrote under that name before the `panpak.` prefix is not
another app. Apps found by another way (a different file name with the same `StartupWMClass`) are not seen.

**It follows the situation.** The check is made in three places: `install` and `update` (they write the entry), and at every start of the app, in the same step that
reads the version of the entry (the first 128 bytes): when the entry says something else than the disk does now (the line `X-Panpak-Twin=1` is there or is not), it is rewritten
once, in one rename, like the lazy update of section 3. The other app can be installed after ours, or removed, in any order. GNOME Shell keeps the entry it had for an app that was started in the session (section 8.5), so the new name shows at the next login at the latest.

**Cost of the check at the start** (`cargo test --release -p panpak-core twin_check_cost -- --ignored --nocapture`, 8 folders, 16 `stat` calls, no other app): the first call
in a fresh process 27 to 60 microseconds (three runs), then about 23 microseconds. The start of an app costs about 25 ms before this (section 8.3), so the check is about 0.2 %.

### 9.1 Measured on a real desktop (panpak-vm, Fedora 44, GNOME Shell 50.6, Wayland)

The native Text Editor of the VM is a system Flatpak with the same id. Our Text Editor was started from the shell with a file `NOSTRO.txt` (so its window is ours for sure) and
the Flatpak started next to it. Each line is what was seen by eye; the entry and the processes were read by SSH.

| Case | Result |
|---|---|
| Install with the Flatpak present | `NOTE: ... is another app with the same id ... "Text Editor (Panpak)"`; the entry has `X-Panpak-Twin=1` and `Name=Text Editor (Panpak)` (read from the file) |
| Activities, "Text Editor" | two entries: the native one (in the language of the VM) and "Text Editor (Panpak)"; "Uninstall" is on ours |
| Dock with dash-to-dock, our window alone | one icon, named "Text Editor (Panpak)", with "Uninstall" in its menu |
| Dock with dash-to-dock, both windows | two separate icons with the two names; `NOSTRO.txt` is under ours; a click on ours brings our window to the front, no third window; with the Flatpak closed ours stays |
| Plain GNOME dash (extension off), both windows | two separate icons, one window under each; a click goes to the right window; with the Flatpak closed ours stays |
| Flatpak removed (it first stayed: a first removal had not happened), our app started | the entry is rewritten by the start (`X-Panpak-Twin` gone, `Name=Text Editor`); after a login the menu says "Text Editor" |
| Flatpak installed again, our app started | rewritten again (`X-Panpak-Twin=1`, `Name=Text Editor (Panpak)`) |

So with our own window started from the shell, the desktop did **not** put it under the icon of the other app, with or without dash-to-dock: the window class is the same, but both
entries are known by the Shell and the window of each is matched to the right one. The earlier worry (a window of ours under the native icon, and a click that starts the native app)
did not show up. What was not tried: a click on the *native* icon while only our window is open (the Shell may start the native app, as it would for any app).

**Decision.** The change to the name is enough. A mark on the icon (written and taken out, see above) and a change of the window class (the idea of the `app_id` of
`wp_security_context_v1`, which would need no proxy but depends on each compositor) are not needed; that study is closed. The check at the start of the app was seen to rewrite the
entry in both directions.

**Not done here: the translated name.** The native entry shows the name in the language of the VM (Italian there), ours shows "Text Editor (Panpak)" in English. The decision is to read `Name`,
`GenericName`, `Comment` and `Keywords` with their translations from the original `.desktop` file when the package is made (`collect` and `convert`), put them in the signed manifest with the
same validation as `Name`, and let the entry (still a closed template) take them from the manifest only. " (Panpak)" is not translated. This goes in step 10 (AppStream metadata).
