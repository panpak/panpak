# Panpak QUICKSTART: from a folder to a signed `.panpak` in 5 commands

Prerequisites: `panpak` + `panpak-stub` built (`./build.sh`; both are in
`target/x86_64-unknown-linux-musl/release/`, which is best put on the `PATH`).
`panpak build` and `install` use the `panpak-stub` that is beside `panpak`; `--stub` names another one. `pack` and `convert`
always need `--stub` (below).

## 1. Prepare the tree

```sh
mkdir -p hello/bin
printf '#!/bin/sh\necho hello from Panpak\n' > hello/bin/hello
chmod +x hello/bin/hello
```

Any Linux tree works (binaries, `.so` in `lib/`, symlinks);
`panpak pack` refuses setuid/setgid.

## 2. Generate the keys

```sh
panpak key new -o hello.key        # without -o: ~/.config/panpak/secret.key, the key that `pack`, `build` and `convert` use
# secret key written to: hello.key
# key:    ed25519:<64 hex>
# fingerprint (TOFU, first 16 hex): <...>
# recovery commitment written to: hello.key.recovery (blake3:<...>)
# RECOVERY PHRASE: 24 words, shown once
```

A key is never made by itself: `pack`, `build` and `convert` without one stop and name this command. `key new` makes two keys. The **signing key** is in the file
(mode 0600). The **recovery key** is shown once as 24 words: write them on paper and keep them away from the computer; the file `hello.key.recovery` holds only its
commitment (a hash), which every package you make carries from the first one. If the signing key is ever stolen or lost, the 24 words (`pack --recover`) take
your apps back; nobody can do that without them. `--recover` asks for the words at the terminal, one at a time, without showing them; never put them on a command line, which stays in the history of the shell (Panpak refuses it), and
`--recover-with <file>` is for a script that has them in a file. The 24 words are the English list of BIP-39, so any tool that reads BIP-39 can check them. To change the signing key on purpose, make the new package with `--rotate-from-file <old key> --recovery <the same
commitment>` once for each app: the succession is kept beside the new key (`<key>.chain`) and every later package of that app carries it by itself, so a user who stayed on the old key still reaches the new one. If `<key>.chain`
is lost, give your last published package with `--previous`, and the `--recovery` of your 24 words. `keygen -o` is the same command as `key new`, for scripts.

**A key in a token or in another program.** `pack --sign-command "<command>" --public-key <key> --recovery <commitment>` gives the bytes to the command on standard input and reads the 64 bytes of an ed25519 signature; the whole message is signed, not a hash of it. There is no file beside such a key, so
always give your last published package with `--previous`: the changes of key come from it. They are taken only from a package of the key that signs now, or of the old key when you change it, and only when they end at the `--recovery` that you give. To change the key, add who signs the change: `--rotate-from-file <old key>`, or `--rotate-from-command "<command>" --rotate-from-key <old key>` when the old one is in a token too, and keep the
same `--recovery`. `pack` says which key signs next, for a token that asks for a touch. If the token is lost, `--recover` with the 24 words takes the app back.

The secret key is written only to the file, created with mode 0600; it
never overwrites an existing file and never prints the secret. Signing
commands read it with `--secret-file <file>` or the `PANPAK_SECRET_FILE`
environment variable (a path, never the key itself). The file must be a
regular file (no symlink) with no group/other permissions; otherwise run
`chmod 600 <file>`. There is no option to pass the key on the command line.

## 3. Write `hello/panpak.toml`

```toml
[app]
id = "org.example.hello"   # reverse-DNS, REQUIRED
name = "Hello"
version = "0.1.0"
entry = "bin/hello"        # relative, no ..

[update]
key = "ed25519:<64 hex>"   # the public key from before
```

## 4. Pack (sign + join to the stub)

```sh
panpak pack hello --stub ./target/x86_64-unknown-linux-musl/release/panpak-stub \
  --secret-file hello.key -o hello.panpak
# pack: 1 references, 1 unique chunks, 2 entries, root=<...>
```

The official extension is `.panpak`: without `-o`, `pack` and `convert` write
`<app-id>.panpak`. `.pan` is an accepted alias (`-o hello.pan` writes exactly
that name). Every command that reads a package accepts `.panpak`, `.pan` or
any other name, because a file is identified by its magic and signature, never
by its extension.

To rotate the update key, sign with the new key and add
`--rotate-from-file <old-key-file>` (same permission rules as
`--secret-file`) and `--recovery <the commitment of before>`.

A package that is made again replaces the one before only when it is complete, so there has to be room for the old one and the new one together.

`panpak pack` chunks (FastCDC 16K/64K/256K), compresses (zstd level 19 on all the cores; `--level 1` to `22` says another one),
dedups by BLAKE3 hash, signs `manifest || root_hash` and appends
index + manifest + 80-byte footer to the stub.

**Patches for updates.** With `--previous old.panpak`, `pack` also makes, for each large file that changed from the previous release, a *patch* (the difference to the same file of that release), and writes the
patches to `<package>.patches` (`app-1.2.panpak.patches`). Publish that file beside the package, at the package's address plus `.patches`: an update then downloads the
patch of a file whose chunks all changed (a program that was built again) instead of its chunks. Nothing else is needed: a server without the file just costs the client the
chunks, and a patch is used only for the update from the immediately previous release. The hash of each patch is in the signed index, so a server cannot change it.

## 5. Verify and run

```sh
./hello.panpak
# panpak: org.example.hello 0.1.0 — key fingerprint: <...>
# hello from Panpak
```

The first line is the passed verification: signature, root-hash and
every chunk are checked *before* running anything. The app runs in a
Landlock sandbox (read-only tree; private data
folders under `~/.local/share/panpak/userdata/org.example.hello`, see `panpak data path`). An app with the same id by another author has data of its own: `panpak data <app-id>` lists them all.

`panpak install-runtime <stub> --allow-unsigned` (a build of your own) and `panpak install-runtime <release.tar.gz> --release-key ...` (a signed
release) stay for the other cases: a runtime verified as a release is not replaced by the one beside `panpak` when both have the same ABI (one installed by hand from a build of your own is, unless it was built after that `panpak`: the program that runs brings its own, or says why not). A release older than the installed one is refused, unless you add `--allow-downgrade`.

## Then: install and update

```sh
# A package installed over an app that is open waits: it starts the next time you open the app.
panpak install hello.panpak               # puts the runtime that comes with panpak in your home if it is missing or older (one line);
                                          # TOFU: confirm with y/yes to pin the key
# panpak install --expect-key ed25519:<the key the author published> hello.panpak   # no question; another key is refused and nothing is pinned
# panpak install --trust-first-key hello.panpak     # no question; you trust the key of this file (a script: add --yes for the other questions)
# panpak install https://example.org/hello.panpak  # from an address, only the files that are not already on this computer are downloaded
~/.local/bin/org.example.hello       # launcher on the installed runtime
```

### See what is installed, and remove an app

```sh
panpak list                          # id, name, version, disk space of the app and of its data, status
panpak list --json                   # for scripts and front ends (docs/JSON.md); permissions: panpak inspect --json <app-id>, sizes: panpak sizes --json <app-id>
panpak hide org.example.hello        # take the app out of the menu; it keeps all its functions (`panpak show` puts it back)
panpak remove org.example.hello      # launcher, entry, packages and trees go; your settings and data stay
panpak remove --purge-data org.example.hello   # also deletes settings, data and cache, after asking (or --yes); files that look like yours stay
```

The data that stays after a removal belongs to the author who signed the app: installed again, the app finds them. A package signed with another key does not get them unless you say so, at the
question of `panpak install` or with `--use-existing-data`. If the author warned about a serious problem in some versions, the warning stays too, also with `--purge-data`: those versions are not
installed again. `panpak allow-unsafe-versions <app-id>` removes the warning, after saying what that means.

To take a Panpak app out of the menu use `panpak hide`, not a menu editor: the desktop knows the app (notifications, and the portals that come later) by its menu entry, and an editor that deletes the entry or writes `Hidden=true` makes the desktop forget it. `panpak doctor` says when that happened and `panpak doctor --fix` puts the entry back; the first start after it asks you once what to do.

The entry of an installed app in the menu also has a right-click action "Uninstall" (it asks in a dialog and never deletes your
data; it uses `zenity` or `kdialog`, and without them a notification of the desktop with two buttons, also when the action is started from the menu: see `docs/DIALOGS.md`). An app installed before this
version gets the action when you install or update it again.

`remove` refuses while the app is running (`PANPAK-E2002`). It prints where the data stays and how much it weighs. The
runtime and the shared blobs stay. If `remove` is interrupted, the next `panpak` command finishes it. An app that was
cleaned by hand, or half installed, is finished without errors. A launcher or an entry that panpak did not write is left alone.

### Updates

An app checks for a new version once a day in the background and applies it when the app is closed; a version that asks for new
permissions waits for you. `panpak update <id>` does it by hand, `panpak update --all` does it for every app (and stops only on
the ones with new permissions), and `panpak config set background.updates false` turns the
check off. The details, and what runs when, are in `docs/UPDATES.md`.

### Trust on first use (TOFU) prompt

At the first install `panpak install` prints the key fingerprint (first 16
hex characters) and asks `Install and trust this key? [y/N]`. Only `y` or
`yes` (case-insensitive) accepts; any other input, including an empty line,
rejects (`PANPAK-E1003`). Verify the fingerprint out of band before answering.
With no terminal on stdin the command refuses to continue
(`PANPAK-E5004`) unless you say whom to trust: `--expect-key <key>` (the key the author published: a package of
another key is refused, `PANPAK-E1004`, and nothing is pinned) or `--trust-first-key` (you trust the key of this file). `--yes` alone is not enough for a first install
(`PANPAK-E1003`), **unless the domain of the author confirms the key**: when the package names a domain, `install` asks
`https://<domain>/.well-known/panpak.toml` first (once, it says what that server learns), and a confirmed key needs only `--yes`; the domain is shown on a line of its own (in the `xn--` form if it has characters outside ASCII) and the key is
behind `--show-key`. A domain that says the key is not the author's stops the install (`PANPAK-E1006`, even with `--yes` and `--trust-first-key`; `--despite-domain-mismatch`
goes on, and you still say whom you trust). `--offline` (one command) and `panpak config set trust.confirm_domain off` do not ask; the key is then "not confirmed". The line "Updates: from <host>, named by the author" says where the new versions will come from. The rule itself
(pin, rotation, atomic update) is specified in `PANPAK-FORMAT.md` §3.2.

## Update, roll back, repair, and the software bill of materials

```sh
panpak update org.example.app      # downloads only the chunks that the installed version and the store do not have, and moves `current` when all is on disk
panpak update --all                # every installed app; a version with new permissions waits for `panpak update <id>`
panpak rollback org.example.app    # back to the previous version (the one before the last update or install)
panpak repair org.example.app      # the files right again, from the update URL or from `--from <package>`
panpak verify org.example.app      # reads every file against the signed index now; changes nothing
panpak gc                          # takes out of the store what no installed version reaches, and what stopped conversions left (`--dry-run` shows it)
panpak sbom pkg.panpak             # the SBOM (CycloneDX 1.6): the way to give a package to a scanner of dependencies
panpak sbom --export pkg.panpak    # the same, completed with the name, id and version, a serial number and the time
```

`panpak sbom` also takes an app id (the installed one) or an https address (only the parts of the package that hold the SBOM are downloaded).
Close the app first: a rollback with a copy of it open is refused. A rollback to a version below the floor that the author set is refused. A rollback does not undo what the newer version did to the data of the app.

## Network locations and drives (`gvfs`)

An app that opens `sftp://`, `smb://` or `https://` locations, shared folders or connected drives through the file services of the system (GIMP's "Open Location", file managers) declares `gvfs = true` in `[permissions]`.
The runtime then lets its calls to `org.gtk.vfs.*` reach the session bus of your computer, as Flatpak does with `--talk-name=org.gtk.vfs.*`, opens the folder of the sockets of the GVfs daemon and the FUSE tree of GVfs (`$XDG_RUNTIME_DIR/gvfs`), so that the mounts of your session (`sftp://`, `smb://`) also exist as paths of files, as in Flatpak. **This is a high risk,
the same as access to your whole home folder**: through GVfs the app can read and change any of your files, also outside its sandbox. `install` and `update` show it ("It can reach network locations, shared folders and connected
drives, and through them read and change all your files.") and an update that adds it asks again. If GVfs is not installed (`panpak doctor` says it) the app works without those locations. Two limits: the FUSE tree is opened only if it is mounted when the app starts (a mount made later is seen at the next start of the app; if the paths of a share do not work, close the app and open it again), and a share that is stuck can stop an app that reads it. If `gvfsd-fuse` does not answer (stuck, or stopped and its mount left behind) the app starts without the tree and a line on standard error says so.

## Printing (`printing`)

An app that prints through CUPS (Qt apps; LibreOffice was tried outside Panpak) declares `printing = true` in `[permissions]`; `panpak convert` declares it by itself
(it is among the default permissions of a conversion). The app prints on the printers set up on this computer and reads their options, through a filter: it cannot
see the print queue, cancel jobs or change printers. `install` shows "Print on the printers set up on this computer". A printer found on the
network but not set up cannot be used; `panpak doctor` names such printers. The details and the comparison with Flatpak: `docs/PRINTING.md`.

## Kept versions: going back

An app that fails to start twice in a row after an update opens a window ("<app> doesn't start") that offers to go back to the last version that worked, or to try again; after "Go back" a notification says whether it worked. An app that does not start tells you why in a notification ("<app> didn't start"), at every failed start, with a button "Show details" that opens what the app wrote. A version
is the one that worked after three good starts (each lasting 20 seconds or more). `panpak rollback <app-id>` does the same by hand. It is refused for a version from before the author changed the signing key. Your documents stay as they are; the settings
that the newer version changed may not work in the older one, so copy anything important first. `panpak keep-previous <app-id>` keeps the previous version always (`--off` undoes it);
by default it is kept until the installed one has worked. How the starts went never leaves your computer.

## Open files (double click and `panpak open`)

```sh
panpak open org.example.hello ~/doc.txt                 # the file can be read and written (Ctrl+S saves in place), nothing else
panpak open --read-only org.example.hello ~/doc.txt     # the file can only be read
panpak open --write-rename org.example.hello ~/doc.txt  # + atomic save
```

With the document portal (a desktop session has one), the file is given to the app as a document, with the rights that you have on it (read, and write when you can
write the file), and the portal lets the app save by replacing the file; `--write-rename` is then not used, and the stub says so (`--read-only` gives the document for reading only). Without the portal the sandbox
grants only that file, for reading and writing, and for reading only with `--read-only`. `--read-only` takes away only the grant of that one open. It does not take away a right that the app already has from its manifest: an app with read-write access to the folder of the file (`xdg_dirs` with `access = "rw"`, or a read-write path in `home_paths`) can still overwrite the file, and so can an app with `gvfs` or the home folder. Trial with GIMP 3.2.8 on a Fedora Silverblue test machine, 2026-11-24, one trial each (nothing in the repository records it, and it was not noted whether the document portal was used): the overwrite worked in the Documents folder, which GIMP may write, and was refused in a folder outside its rights. That is a trial of GIMP's normal saves, not a security boundary: for an app with broad rights `--read-only` is not a protection. A program that saves by writing a temporary file next to the file and renaming it needs `--write-rename`. `--write-rename` (opt-in, only without the portal) also allows temp+rename in the folder (e.g. vim with backup,
gedit), without reading/listing neighbors — but neighbors stay overwritable and deletable, and so is everything in the folders below
it. For that reason it is refused for a folder that is your home or
holds it, or that holds or lies in a place where a file is a way to
run a program later (`~/.config`, `~/.local`, `~/.ssh`, the shell
start files, `~/.config/autostart`, ...): use the default (only the file), or move the
file into a folder of its own.

## Desktop integration (file type)

```sh
panpak desktop-integration install   # per-user MIME type for .panpak and .pan
panpak desktop-integration remove    # removes only what `install` added
```

`install` copies the shared-mime-info definition of `application/x-panpak` to
`$XDG_DATA_HOME/mime/packages/` (default `~/.local/share/mime/packages/`) and
runs `update-mime-database` there if it is installed; otherwise it prints a
warning. It never writes outside your user data directory and needs no root.
Packages are recognised by file name only, and the type is not an executable
type, so file managers do not offer to run a package. Installed apps do not
claim this type in their `.desktop` entries.

See `PANPAK-FORMAT.md` (format), `THREAT-MODEL.md` (guarantees and
limits), `distro-matrix.md` (multi-distro tests).

## Convert an AppImage (notes)

```sh
panpak convert Etcher.AppImage --id io.example.app --stub ./target/x86_64-unknown-linux-musl/release/panpak-stub -o app.panpak
# the key is the personal one of ~/.config/panpak/secret.key, made before with `panpak key new` (--secret-file uses another)
# the chunks are compressed at zstd level 3, to be quick; `--level 19` makes the package as small as `pack` does, for a conversion that you publish
# the version is the first that the AppImage says (X-AppImage-Version=, the file name, its AppStream file); none: "Unknown version"; or give it: --version 4.0.1
```

The manifest declares `[origin]` (file, version, SHA-256, never signed
by upstream): `panpak install` reports it explicitly and `panpak
doctor` shows it. See `distro-matrix.md` for the real cases tried. Only `convert` writes `[origin]`: `pack` refuses it.

Where bubblewrap does not work (the isolated view is missing), a converted app is the only kind that starts, and only without isolation, as
its AppImage would (PANPAK-FORMAT.md §7.9). It asks at its first start in a terminal, with No as the default answer; from the menu it does
not start and a notification says what to type:

```sh
panpak allow io.example.app      # let it run without isolation on this system (kept until you take it back)
panpak deny io.example.app       # take that back; the next start asks again
```

Programs that find their loader relative to the working folder (`.//usr/lib64/ld-linux-x86-64.so.2`, as in GIMP 3.2) are rewritten to find it at
`/t/usr/lib64/...`, the tree of the app in the isolated view; `convert` says how many, and the app then starts only where bubblewrap works
(PANPAK-FORMAT.md §7.4). A relative interpreter of another form is left as it is, and `convert` names those programs.

The start is the `AppRun` at the root of the AppImage, as the AppImage starts (PANPAK-FORMAT.md §7.9): `convert` makes `bin/.panpak-run`, which
sets `APPDIR` to the root of the tree and runs it; when `Exec=` of the desktop file names `AppRun` with fixed arguments (`AppRun --no-sandbox
%U`), `bin/.panpak-exec` sets `APPDIR` too and passes them. The other variables of the AppImage launcher (`APPIMAGE`, `ARGV0`, `OWD`) are not
set, and the app starts in the folder of the person. A static `AppRun` starts without the library path of the runtime. `--entry` chooses
another start, and is needed for an AppImage without an `AppRun`. `convert` reads squashfs images and DwarFS images compressed with zstd.

The libraries that the entry needs must be in the AppImage or on the system, or install stops and names them. A program of the AppImage that the entry does not run
(LibreOffice's file picker for KDE, which only its KDE plug-in starts) may need libraries that the system lacks: as with the AppImage, that program does not work and
the rest of the app does. `panpak install`, `panpak doctor` and `panpak inspect` name those programs and the libraries; once the libraries are installed, the programs
work without installing the app again (PANPAK-FORMAT.md §7.2).

When the start is the `AppRun` script, the first start records the environment it prepares (in the isolated view) and the next starts run its program directly, faster (PANPAK-FORMAT.md §7.5); `panpak doctor --details` says why when that is not possible, and `panpak doctor --fix` lets it try again.

Without a permissions file, a conversion gets the personal folders (Documents, Pictures, Music, Videos, Downloads: never the whole home nor a
hidden folder), the internet, sound, notifications, printing and `x11`, with Wayland first for Qt and SDL, so that the app chooses Wayland or
X11 as outside Panpak; a browser, and an app that shows web pages and whose code uses their sandbox, also keeps that sandbox (`inner_sandbox = "chromium"`) (PANPAK-FORMAT.md
§7.9). A file elsewhere is opened with the file dialog. To declare other permissions, give a file with
the `[permissions]` tables and `[launch.env]` (the environment of the launch, such as `QT_QPA_PLATFORMTHEME`; nothing else is read from it, no start arguments): `--permissions perms.toml`. The desktop shows the icon of an app in the task bar by the window class that its windows have, which is not always the one in the desktop file of the AppImage: if the task bar shows a gear, `--wm-class <class>` sets it (the class is the `app_id` or `WM_CLASS` of the window; `[desktop] wm_class` in the recipe of a `panpak build`). The update information of the AppImage (`zsync|...` or `gh-releases-zsync|...`) goes into `[origin]` as `update_info` (PANPAK-FORMAT.md §3.1.15); `--update-info <type|fields>` gives it when the AppImage does not say it; nothing follows it yet. To publish updates of the conversions, `--update-url https://example.org/app.panpak` writes `[update].url`, and
`--previous old.panpak` makes the new conversion follow the old one (the revision goes up and the history continues, as with `pack --previous`).
`--append <path in the tree>=<file>` adds the text of a file at the end of a file of the program that the AppImage has (a setting that the converter chooses for everyone who installs the conversion; for example GIMP's system `gimprc`, where its check for updates is turned off because the updates of the conversion come from Panpak). The file of the tree must be there, a regular file, with no link on the way; the text is at most 4 KiB; when it starts with a comment line (`# ...`), the report of the conversion says it as the reason: `appended 82 bytes to usr/etc/gimp/3.0/gimprc (Update check turned off: Panpak delivers this app's updates.)`. The program reads its own settings after this file, so a person can still say otherwise.

## Reproducible builds

Pinned toolchain in `rust-toolchain.toml` (Rust 1.99.1) and `Cargo.lock`
(`cargo build --locked`). C compiler and linker: Zig, installed from the
`ziglang` wheel on PyPI with the version and hash pinned in
`tools/requirements-zig.txt`
(`pip install --require-hashes -r tools/requirements-zig.txt`; `./build.sh` does it). The musl
targets use it through `scripts/zig-cc` and `scripts/zig-ar`
(`.cargo/config.toml`); CI builds, tests and lints with the same Zig.

Check: `scripts/repro-build.sh` builds twice in different directories
and compares hashes — the `panpak` and `panpak-stub` binaries come out
identical (`--remap-path-prefix` on sources and registry zeroes
absolute paths).

## Trust (read before running other people's .panpak)

Directly running a `.panpak` (`./app.panpak`) runs the stub *contained
in the file*: after verification (signature, stub, index, chunks) you
know the file is intact and self-consistent, but the author is who
they claim to be only if *you* verified the key out of band. For
third-party apps always use `panpak install` (shows the fingerprint,
asks for confirmation, pins the key) and launch from
`~/.local/bin/<id>`: that way only the installed runtime runs and
every start re-verifies package and pin.

### C toolchain and cross-machine comparison

Binaries are identical given the full toolchain, *including* the C
compiler: another Zig version, or another C compiler for the musl target,
produces different but equally valid binaries. `scripts/repro-build.sh`
refuses to run with a Zig other than the pinned one, and `Dockerfile.repro`
reproduces the whole environment.

## Error codes

Every error starts with a stable code such as `PANPAK-E1001`. The full list,
with causes and fixes, is in `docs/ERRORS.md`.
