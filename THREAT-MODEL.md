# Panpak — threat model

Status: v1 (runtime ABI 1), written for the outside review of the format and the trust layer
(`PANPAK-FORMAT.md` §0.1 says what to read first; §1.1 here is the table of the attackers of the
trust layer). Empirically verified where stated (tests), assumed where explicitly marked.

Every limit known today is listed in one place, §5 "Known limitations", with
its practical consequence and where it is described.

## 1. Attackers considered

- **A1 — malicious package**: `.panpak` built by the attacker, run by
  the victim. Goal: sandbox escape, persistence, data access.
- **A2 — compromised app**: legitimate app with an exploit (e.g. parser).
  Already running inside the sandbox. Goal: writes outside the allowed
  zones, reading other apps' data, privilege escalation.
- **A3 — hostile update**: package or key replacement. Goal: make the
  victim run code unauthorized by the original author.
- **A4 — network and kernel**: out of model (no network filtering; the kernel
  is trusted except for the system calls that the seccomp filter of §2.5 refuses,
  see §3 and §5).

### 1.1 The trust layer: who may sign, and what each attacker can do

A3 (hostile update) is the attacker of the trust layer (`PANPAK-FORMAT.md` §3.0 and §3.2). This table is what a reviewer should try to make false. The keys are the **root**
(signs packages; on the machine of the author or a token) and the **recovery key** (24 words on paper; only its commitment is in a package).

| Attacker | Can | Cannot | Covered by |
|---|---|---|---|
| Whoever serves the package (a mirror, a CDN, a compromised distribution point) | freeze an app at an old version, hide a new one, serve a package that is not for you | make an installed app run code that its author did not sign; change the permissions of a signed version; replay an older version below the floor or a fork of one revision | signature on a labeled message that covers the manifest and the root of the index; the pin; the revision, the floor and the history (§3.1.10) |
| A network attacker at an update | the same as above | the same as above | the same, and HTTPS for the downloads |
| A network attacker, or a hostile page, at the **first** install | supply a package of their own key | make it look confirmed if the author published the domain file and the person (or script) is online and asks it | the domain confirmation (§3.2.1), `--expect-key`; **not** covered when the author has no file, the check is off, or the attacker controls the web server of the domain (KL-17) |
| A thief of the root key | sign what the key signs: a package, or a succession to a key of the thief that keeps the commitment; the pin of every client that updates moves to the thief | change the recovery commitment; stop the author from taking the app back with the 24 words | succession rules: by the root, the commitment cannot change; by the recovery, it wins over the root, and a package made after a recovery carries no step of the root from before it (§3.2 rule 4); a visible notice at every succession |
| A thief of the root key, **before** the author notices | reach the clients that update first, with no expiry to bound the window | | **not covered**: the mitigation is custody (a token, `--sign-command`); a delegation with an expiry is designed for the beta and only its names are reserved |
| A thief of the recovery words | take the app back from the author (the same power as the author's own recovery) | | **not covered**: on paper, offline; lost together with the root they are lost for good |
| The domain of the author contradicts, or is made to | refuse a first install or a succession (a denial of service by whoever controls the domain file) | accept a package that the checks of §3.0 and §3.2 refuse | `--despite-domain-mismatch`, which still asks whom to trust; a contradiction is never silent |
| A look-alike domain | host a package whose `[trust].domain` names itself and confirm its own key | pass as the real domain: the name of the domain is the main text of the prompt, on a line of its own and in Punycode if it is not ASCII, but a person who does not read it is not protected | **not covered** (KL-17) |
| Whoever gives the author a false earlier package (`pack --previous`) | have `pack` start the revision and the history from it, and see a warning on the terminal of the author | put a recovery commitment of theirs into the package of the author; put a step in, or push one out, unless they have the signing key or the author is using the 24 words | the package has to be signed by the key that signs now or by the one before the change; a commitment is never taken from it, and no text says to copy it without comparing. For a recovery the package may be of a thief, so any key may have signed it: `pack` names that key. **Not covered:** a thief of the signing key who gives the author a package of theirs can have good steps left out: some apps then refuse the update, and nobody gets control of them (§3.2, rule 4; `tests/sign_command.py`) |
| A coerced or malicious author | sign anything | | **not covered**: no human review, no transparency log (the signature block reserves a type for a proof; none is implemented) |
| The same user, outside the sandbox | rewrite the store, the pin, the floor | | out of model (KL-18) |

What the design gives up on purpose: no clock (no expiry, no delay before a recovered root is accepted: a clock is something to attack), no threshold of keys (the field is
reserved at 1), no list of serials, no catalog that can block an app (a catalog may only put it in protected mode, later). Those are listed in the design notes as discarded,
with the reason.

The local store (`~/.local/share/panpak`) is considered **trusted**
(same uid, non-hostile fs). Same-uid competitors are out of model.

## 2. What the sandbox guarantees (tested)

- **No execution before verification** (spec §5): Ed25519 signature
  over a labeled message (footer `version` and `flags`, `root_hash`, manifest; spec §3.0), BLAKE3 hash of the stub bound to the
  signature (`[runtime].stub_hash`, verified at every run/install/
  update), index root-hash, per-chunk BLAKE3 hash before writing.
  Tampered file or replaced stub = refusal (tests + e2e).
  Launchers never run the package's stub: only the installed runtime
  (verified at install time) runs, and only verified apps.
- **Read-only tree**: Landlock r-x on the tree + `chmod a-w` on trees
  and blobs. An app cannot modify shared files (fork tests:
  write/truncate/create/rename/unlink/hardlink denied; blobs unchanged).
- **Confined writes** to the two private roots of the app, the `rw` home paths
  of its manifest and `/tmp` (fork tests and `tests/app_dirs.py`, see §2.2).
- **A file that the app wrote is not started directly** (W^X on `execve`): the rights on every folder the app can write lack
  Execute unless the package asks for `exec_written`, or the person allowed it for a converted app (`panpak allow-own-programs`, a file that the app
  cannot write, except for KL-33; protected mode wins) (PANPAK-FORMAT.md §3.1.8). It stops only the direct start of such a
  file. It does not stop an interpreter (`sh`, `python3`) that reads it, the loader of the system with a
  program that uses shared libraries (`/lib64/ld-linux-x86-64.so.2 ./program`, tried on 2026-12-26), nor code loaded with `mmap(PROT_EXEC)`. What runs that way
  has the same limits as the app. It is not a boundary. Tests: `a_program_the_app_wrote_is_not_executed_unless_exec_written_is_asked_for`, `tests/app_dirs.py`.
- **No silent fallback**: without Landlock the stub aborts;
  post-restrict self-test (`/dev/null` openable, create on tree denied).
- **TOFU + pin**: the key is self-signed (proves no identity); at the
  first `install` the fingerprint is shown and pinned, then enforced
  at every start (key change = refusal, tested).
  The record of the pin is read whole at the start: one that is damaged, or
  written by a newer Panpak, stops the app, and never counts as an app
  without a floor (protected mode; tested: `tests/record_unreadable.py`). A
  program of the user outside Panpak can still write that file.
- **Fail-closed ABI**: missing libs or incoherent B-world = error with
  a message, never a silently wrong lib (4-distro matrix).
- **Explicit file open** (`panpak open <app> <file>`, double click):
  the sandbox grants ONLY that file, for reading and writing (a person
  who opens a file with an app means to work on it: principle 3 of
  docs/PRINCIPLES.md; `--read-only` takes away only the write of that grant, not a read-write folder right that the
  manifest already gives the app: with such a right the file can still be overwritten), before startup,
  without widening anything else: a program that saves by a temporary
  file and a rename in the folder fails (fail-closed, tested), and the
  folder is never opened but by `--write-rename`. Since 2026-11-23 the
  write is the default; before it was opt-in with `--write`, and a save
  with Ctrl+S ended in "Save as".
  The path is canonicalized (the rule covers the real target of
  symlinks); symlinks/hardlinks to NON-granted files stay denied,
  even in the same folder (fork tests: sibling, symlink, hardlink,
  create denied; names with spaces and special characters ok). The
  picker, if needed, runs outside the sandbox (host portal/picker).
- **Opt-in atomic save** (`--write-rename`, never default, and only used without the document portal: with it the file is a document and the portal lets the app save by replacing it):
  editors saving via temp+rename (e.g. vim with backup, gedit) fail
  with the file-only rule (fail-closed: the temp is never created).
  The opt-in adds to the parent folder ONLY execute (traversal),
  create, rename and remove: NO read and NO listing (neighbors
  unreadable and unlistable, tested). Documented cost: neighbors stay
  overwritable and deletable (writing the temp requires WriteFile on
  the folder, which also covers them; deletion requires RemoveFile). A Landlock rule on a
  folder covers everything below it, so the grant reaches the subfolders too: it is refused for
  the home, for a folder that holds it, and for a folder that holds or lies in a place that starts
  programs later (`~/.config/autostart`, `~/.local/bin`, `~/.ssh`, the shell start files; the
  list is `STARTUP_PLACES` in the stub). In the isolated view without the document portal the file, or that folder, is mounted by its
  path, so it is also refused when it is or holds a place that the view makes itself (`/tmp`) or lies strictly below `/var/tmp` or
  `/dev/shm`; with or without the view, a file in the folders that Panpak keeps for the apps, and a folder that holds them, are refused (§2.6,
  `PANPAK-E5001`).
  Warning printed at every use. The "whole folder RW" alternative is
  NOT offered.
- **Temporary files**: the stub points `$TMPDIR` and `$SQLITE_TMPDIR` at the
  private `tmp` folder of the app. Without this, SQLite used `/var/tmp`
  (default-deny) and temp-file operations (FTS indexes) failed even with
  a writable DB. `/tmp` stays shared and writable as below; it will be
  narrowed in a later step.

### 2.1 Installation: paths, `.desktop` files and links (tested)

A signed package is attacker-controlled data, as in A1: the signature proves
who wrote the manifest, not that its text is harmless. Several fields become
file names or file content outside the store.

| Threat | Defence |
|---|---|
| `app.id` such as `../../x` or `/etc/x` makes `install`, `update`, `rollback`, `open` or the stub build a path outside the store, the launcher directory or the data directory | One grammar for `app.id` (spec §3.1.1), checked inside `panpak_core::verify`, so every command and the stub refuse it even when the package is signed (`PANPAK-E0006`). Ids given on the command line use the same check. Test: `hostile_manifest_fields_write_nothing`, conformance fixtures `invalid-id-*` |
| `app.name` or another text field with a line break adds keys such as `Exec=` to the `.desktop` file, or terminal escape sequences to the TOFU prompt | Text fields reject control, line-separator and bidirectional characters (`PANPAK-E0007`). The `.desktop` writer also escapes values as the Desktop Entry Specification requires and quotes the `Exec` path (spaces, `"`, `` ` ``, `$`, `\`, `%`). Test: `desktop_entry_values_cannot_start_a_line`, fixture `invalid-name-newline` |
| `app.entry`, `[abi]` library names or index paths with `..`, `/` or control characters reach `Command::new(tree.join(entry))` or `farm.join(name)` | Same field rules in `verify`; index paths and symlink targets reject control characters. The names of the libraries of the tree are also read from the files (the `DT_SONAME` of an ELF file is any bytes): `abi::apply` makes a farm link only for a name that is one plain file name (not empty, not `.` or `..`, no `/`, no control character), stops the start for a decided name that is not, and leaves out one that nothing asked for (`panpak-core/tests/farm_only.rs`). Fixtures `invalid-entry-*`, `invalid-abi-name`, `invalid-index-control` |
| The links of a package lead a read of the runtime out of the tree: each link stays inside, but two lead out together (`x/b -> ..` and `x/a -> b/../y`: the file system follows `b` before the `..`), and with deeper folders a pair reaches any path of the host; a link through `.farm` (which install adds to the root and which leads to the farm, out of the tree) does the same. Outside the sandbox the runtime reads files of the tree at install, at a start that resolves the libraries again, before it starts the entry, and in `verify`, `doctor`, `inspect`, `update` and `repair` | Two layers. (1) `install` makes `.farm` first, then follows every link with the kernel below the root of the tree (`openat2(2)` with `RESOLVE_BENEATH`) and refuses one that leads out or is part of a loop (spec §5 point 6); `pack` follows them by the same rules on the list of the names, without the kernel (`panpak-core/src/listfs.rs`; `the_list_answers_as_the_kernel_does`, `the_limits_are_the_ones_of_the_kernel` and `fuzz_listfs` make the same trees in a folder and compare each answer with `openat2`), and refuses a link whose way goes through `.farm`: a mistake there gives a package that `install` refuses. The name `.complete` (the runtime's mark) is refused in a package and the mark is made with `O_NOFOLLOW`. (2) Every read of an installed tree outside the sandbox that could follow a link goes through `panpak_core::treefs::Tree`: the root is opened once and every path below it with `openat2` and `RESOLVE_BENEATH \| RESOLVE_NO_MAGICLINKS`, so a path that leads out is refused by the open itself, whatever any check before it missed. The library resolution reads the tree only through its cache of files, which holds the `Tree`; the inventory keeps real paths (no `..`) and an included loader is kept by its real path, resolved through the `Tree`; the entry and the program of a start script are checked through it before they are started by path (the tree is read-only, so what was checked is what runs); `verify`, the reuse of the installed files by `update` and `repair` (chunks, patch bases and the check of their hashes) and the installed version that `pack` makes patches from read through it too. The few looks that stay on paths never follow a link at their last name (`lstat`, `readlink`, `O_NOFOLLOW`), and the folders on their way are the real folders that install made (a tree changed by hand is KL-18): the icon of the menu, the data folder of the tree, the kind of each entry in `verify`, the files not in the index, the mark `.complete`, the `.farm` link and the `.panpak-lib-*` marks at the root. The paths of the store below the tree that a start puts in its views (the app, the probe, the compile of the Python files) are not resolved on the host (they are in the view with the tree). `verify`, `repair`, `doctor`, `update` and the daily check stop with `PANPAK-E2010` where `openat2` is refused, instead of calling every file damaged. There is no fallback to reads by path: a system that refuses `openat2` itself stops panpak with `PANPAK-E2010`. Until 2026-12-14 the check of `install` resolved `..` on the names and accepted such pairs (found by the security review of another change). `convert` and `floor-check` take out the links that lead out of their trees with the same kernel check and read them through `Tree` (the rows on `convert` and `floor-check` below). Tests: `materialize_rejects_links_that_leave_together`, `pack_refuses_a_link_that_points_outside_the_tree_and_says_which_and_how_to_fix_it`, the unit tests of `panpak_core::treefs` (`no_read_leaves_the_tree`, `the_walk_follows_at_most_40_links`, `a_filter_that_answers_eperm_to_openat2_is_e2010`), `no_read_of_the_cache_leaves_the_tree`, `the_real_path_outside_the_tree_ends_on_a_loop`, `an_entry_that_leads_out_of_the_tree_is_not_started`, `repair_makes_right_a_tree_whose_entry_was_replaced_by_a_link_out_of_it`, `verify_does_not_read_a_file_through_a_folder_that_leads_out_of_the_tree` |
| A symbolic link planted at `~/.local/bin/<id>` or `applications/<id>.desktop` makes `install` or `update` overwrite another file | The destination is checked with `lstat`; a link, a directory or a non-regular file is refused (`PANPAK-E2001`). The file is written to a temporary file in the same directory (O_EXCL, O_NOFOLLOW) and renamed over the destination, which replaces a link instead of following it. Test: `symlink_in_place_of_the_launcher_is_refused` |
| `install` overwrites a launcher or `.desktop` file of another program | A file is replaced only if it carries Panpak's marker for the same app (`# X-Panpak-App-Id:` in the launcher, `X-Panpak-App-Id=` in the `.desktop` file) or is one written by an older panpak. The check runs before the store is touched. Test: `foreign_files_are_not_overwritten` |
| `panpak convert` copies strings from an untrusted AppImage (names, versions, file names, and the `.upd_info` section of its runtime into `origin.update_info`) into `panpak.toml` or into a shell wrapper, so a quote or a newline adds a `[permissions]` section or shell code; or a hostile section header makes the reading slow or large | The strings go through the TOML serializer and are single-quoted for the shell. Test: `convert_strings_cannot_add_keys_or_sections`. The update information follows the rules of PANPAK-FORMAT.md §3.1.15 (printable ASCII, at most 1024 bytes, an https address whose host is a name whose last label starts with a letter (never an IP address, in any form), plain names) or is left out, and `convert`, `pack` and `resign` never sign a text out of those rules; a Reader that meets one ignores the field (it does not refuse the package) and `inspect` and `doctor` say so without showing the text; the section is found by comparing ten bytes per header, at most 4096 headers, and read up to 1025 bytes (tests in `panpak-core/src/updinfo.rs`). It is the AppImage author's text, not verified, carried under the converter's signature: it gives no trust and nothing follows it; an updater that follows it later MUST treat it as untrusted input |
| `panpak convert --permissions <file>` reads a file that the converter gives and adds its `[permissions]` to the manifest, so a conversion can ask for any permission; `--wm-class`, `--update-url` and `--update-info` carry one value each into the manifest | The converter is trusted for what it declares, as an author is, and the permissions are shown at install as for any package (an update that asks for more waits for the user). Only `[permissions]` tables are read (another table is refused), each value goes through the checks of `pack`, `--wm-class` must be a plain window class and `--update-url` an https address. Tests: `the_permissions_option_declares_what_the_converter_gives_the_app_and_reads_nothing_else`, `the_wm_class_option_sets_the_window_class_that_the_desktop_groups_by`, `a_conversion_can_name_where_it_is_updated_from_and_follow_an_earlier_one` (`convert_icons.rs`) |
| `panpak convert` without `--permissions` gives a conversion default permissions (PANPAK-FORMAT.md §7.9): the five personal folders read and write, the internet, sound, notifications, printing and `x11`, the same for every conversion, with Wayland preferred for Qt and SDL; nothing of the tree is read to choose them. `inner_sandbox = "chromium"` is the exception: the names of the files, the desktop file and the code of an Electron app decide it | The defaults are narrower than the AppImage they replace, which saw the whole home, every socket and the X server: no hidden folder, no other folder of the home, nothing at the level Very high risk. Known limits come with them: with `audio` the app can stop the sound of other apps, and make the sound server load modules outside the sandbox where Panpak cannot start its own (PulseAudio, no `pw-config`, or no user systemd) (KL-30), the five folders are open to the rest of the session too (KL-14), and `x11` lets the app watch and control the other X11 apps and read what is copied in any app (KL-1). They are written into the signed manifest like any declared permission, `install` and `inspect` show them before anything runs (the X11 row at High risk), and an update that adds one waits for the person. The signs of a web engine are chosen by the author of the AppImage: an app that imitates them gets the shapes of the browsers of Panpak (§9.10 of the specification), only in the isolated view, and nothing more. Tests: `the_permissions_option_declares_what_the_converter_gives_the_app_and_reads_nothing_else`, `the_start_is_the_apprun_whatever_it_does_and_every_conversion_gets_x11` (`convert_icons.rs`), `doctor_names_the_x11_permission`, `a_conversion_keeps_the_sandbox_of_the_apps_that_use_it` (`convert_icons.rs`), the tests of `webengine.rs` |
| The start script of a converted app sets one variable to a path of the system (`GIO_MODULE_DIR=/usr/lib/gio/modules`), and the record of its environment (PANPAK-FORMAT.md §7.5) is taken without it | The variable is left out, never taken: the program gets the value it was started with, as if the script had not set it, and each start says on standard error which variable was left out. A path outside the tree in `PATH`, `XDG_DATA_DIRS`, `APPDIR` or `G_RESOURCE_OVERLAYS` still refuses the whole record. Tests: `one_value_with_a_path_outside_the_tree_is_left_out_alone_and_named`, `a_value_that_breaks_another_rule_still_refuses_the_whole_record_and_names_it`, `tests/env_record.py` |
| A converted tree carries an old glibc (world B) and the runtime gives it the glibc of the system instead (PANPAK-FORMAT.md §7.9): a program could end with a loader and a libc of two builds | Only when the system's glibc is not older than the tree's, defines every glibc version that the entry and the other libraries of the tree ask, and no executable file of the tree names an interpreter of the tree (`/t/...`, as GIMP 3.2's; or a relative path that leads to a file from the root of the tree, or holds `..`); every member of the family and every library of the tree that asks `GLIBC_PRIVATE` are left out together. A file that cannot be read, or a bound passed (8192 files read, 200 000 entries seen, 4096 version needs in one file; counts, never a time, so a slow disk does not change the result), keeps world B, and `doctor` names the bound. The version reader runs in the outer stub, before the sandbox, so each of its loops is bounded (`MAX_VERSION_NEEDS`, test `a_file_with_more_version_needs_than_the_cap_is_not_read`). Not covered: a start script that runs the tree's loader by its path, an app that changes to a folder of its tree holding a loader at the relative path its programs name, and the programs of the tree outside its library inventory; with a glibc that does not suit them they may fail to start, and the sandbox is the same. It changes which signed files run, not what the sandbox allows. Test: `a_converted_tree_leaves_its_glibc_out_only_when_the_system_one_is_enough` (the program under `/t`, `GLIBC_PRIVATE`, each bound keeps the tree's glibc and is named) |
| `panpak convert --append <path>=<file>` changes a file of the program in the tree (adds text at its end), so the converter decides a setting for everyone who installs the conversion | The converter is trusted for what it signs, as for the files that it takes from the AppImage; the option can only add at most 4 KiB of text to a regular file that the AppImage already has, with no link on the way and a path that stays inside the tree (never a new file, never a link, never a folder), and the report of the conversion says that it was done and why. The change is in the signed index like any file. Tests: `the_append_option_adds_a_setting_at_the_end_of_a_file_of_the_app_and_nothing_else` (`convert_icons.rs`) and `append_to_tree_file_adds_the_text_keeps_the_mode_and_follows_no_link` |
| `panpak convert` unpacks an AppImage into a folder and writes into it (wrappers, `panpak.toml`); a link in the AppImage (`usr -> /some/folder`, `bin -> ..`, `panpak.toml -> ~/.bashrc`) makes a write land outside the folder | The unpacked tree is a private `mkdtemp` folder (0700, removed on every way out; after a kill or a power cut by the next run, below). Every write to it goes through folder descriptors that never follow a link (`panpak_core::safefs`, `panpak/src/treewriter.rs`): folders are made name by name (only the folders of one path are kept open, at most 128, the deepest path `convert` takes, checked on the index before anything is written; a folder that was closed is opened again from its parent, never through a link, so a tree of many folders does not need a high limit of open files, and each folder is opened once since the entries come in the order of their paths), files with `O_EXCL | O_NOFOLLOW`, links with `symlinkat`, and `panpak.toml` and the wrappers replace what is there instead of being written through it. Two links that are each inside the folder can leave it together (`d/e/l -> ..`, `x -> d/e/l/../../secret`): every link is followed by the kernel below the root of the folder (`openat2(2)` with `RESOLVE_BENEATH`, `Tree::link_leaves`) and one that leaves, or a loop, is not taken, and `convert` says so; then everything `convert` reads of the folder (the desktop file, at most 1 MiB, the entry and the link it is, the icons and the check for an SVG-only icon) goes through `panpak_core::treefs::Tree`, so a link that leads out is refused by the open itself. The walks that look for Qt plugins, CUPS and the libraries that a dropped link took away never follow a link (a link is only a name to them), and `--append` reads the file it extends by path only after a walk that refuses any link on the way. Icons are not written to the tree at all: they are read (links followed only inside the tree) and handed to `pack` in memory, and `pack` puts them in the package under `.panpak/icons/`. Tests: `tests/convert_links.py` (two links that leave together), `a_chain_of_links_is_followed_the_way_the_file_system_does` (the kernel check: a pair, an absolute link, a loop), `a_link_in_the_way_never_lets_a_write_leave_the_tree`, `a_usr_link_to_a_folder_outside_the_tree_is_never_written_through_or_read`, `a_bin_link_to_a_folder_outside_the_tree_is_not_taken_and_the_wrapper_is_never_written_through_it` (the link is not taken, so the wrapper goes in a real `bin/` of the tree) |
| `panpak convert` writes `/t/.farm/loader` as the interpreter of a program whose interpreter is a relative path that leads to nothing in the tree (PANPAK-FORMAT.md §7.9), and in world B the entry `loader` of the farm is the loader next to the tree's `libc.so.6` | The same in-place write as for `.//X`, through the descriptor of the file just made, never by path, padded with NUL bytes to the old length: only a plain relative path (no `.` or `..` component, no control byte, ending with a NUL byte) that no path of the AppImage leads to, and the segment is read back. `/t/.farm/loader` is the entry `loader` of the farm: the system's loader, as for every package of runtime 2, or, when the tree keeps its glibc, the loader of the machine's architecture in the folder of the tree's `libc.so.6` (a link there is followed inside the tree; never another loader of the tree; with none there, the system's): a file of the system or of the signed tree, never one the app names. `doctor` names the start of a conversion from its wrapper, read at most 4 KiB, and prints only a plain path of the tree. The app chose its own interpreter anyway. Tests: `a_relative_interpreter_that_leads_nowhere_becomes_the_loader_of_the_farm`, `in_world_b_the_loader_of_the_farm_is_the_one_next_to_the_libc_of_the_tree` (another glibc copy and a 32-bit loader in the tree), `doctor_names_the_start_of_a_converted_app` (an escape byte, a path out of the tree, an 8 MiB wrapper), `tests/convert_interp.py` |
| A conversion starts through its `AppRun` (PANPAK-FORMAT.md §7.9), as the AppImage starts, so a script of the AppImage runs at every start | The script runs in the isolated view with the permissions of the app, like the program it starts; it is a signed file of the tree, and it was what the AppImage ran. (`convert` may make the link of `usr/bin` that the command of `Exec=` names lead to the script beside its program, both files of the AppImage.) Its environment goes through the record of §7.5 with the same checks (a value outside the tree is left out); it gets `APPDIR`, the root of the tree, and never `APPIMAGE`, `ARGV0` or `OWD`. Tests: `the_start_is_the_apprun_whatever_it_does_and_every_conversion_gets_x11` (`panpak/tests/convert_icons.rs`), `doctor_names_the_start_of_a_converted_app` |
| For a conversion that carries `libdrm`, `libgbm`, Vulkan or the Wayland client and no program of its tree asks for them, the system's copy is linked in the farm (PANPAK-FORMAT.md §7.9) | A library of the system, which the start already gives for `libGL`; the same list as for a name that a program asks for (§7, addition 1a). It changes which file the loader finds, not what the sandbox allows. Test: `a_graphics_library_that_no_program_asks_comes_from_the_system_when_it_has_one` |
| `panpak convert` rewrites the interpreter of programs of an untrusted AppImage (`.//X` to `/t/X`, PANPAK-FORMAT.md §7.4), and the view gives every app the link `/t` to its tree: a rewrite that changes more than the interpreter, an interpreter led out of the tree, or a link that widens what the app can reach | The rewrite writes two bytes at the place the program header names, through the descriptor of the file that `convert` has just made (never by path), and reads the segment back; it takes only the form `.//X` with `X` a plain relative path (no `.` or `..` component, no control byte, not empty, not absolute), so the result names a file under `/t`, and the size and the rest of the file do not change. An interpreter under `/t` is in the signed index like any byte of the program. The link `/t` leads to the tree that the view already shows read-only (at its real path, or below `/panpak/home` when the store is in the home, §2.6): no new file, no write, no mount; a host link with the same name is not put in the view. An app chooses its own interpreter today anyway (an AppImage can name any absolute path): the rewrite gives it nothing it could not name itself. Without the view the runtime gives no `/t`, and it refuses a package with a program whose interpreter is under `/t` with `PANPAK-E2009` instead of starting programs that fail (it reads the interpreters of the files that the signed index marks as ELF, only then; no field of the manifest says it; a program that the index does not mark as ELF is not counted, and it then fails to start without the view: a functional check, not a barrier, since an author can name any absolute interpreter anyway). Tests: the unit tests of `panpak_core::interp` (only `./` changes, other forms left untouched, the same bytes twice, the count from the index), `the_tree_is_at_t_in_every_view_and_a_host_link_of_that_name_is_not_copied`, `programs_under_t_are_refused_without_the_view_and_others_are_not`, `tests/convert_interp.py` |
| The start script of a converted app (its `AppRun`) prepares an environment once, in a probe, and the next starts use it without the script (PANPAK-FORMAT.md §7.5): the recorded environment comes from code of the app and could carry a library path or a preload, a path outside the tree, or the name of another program, into every later start; the copy of the stub that records it could be reached by a variable left in an environment | The probe runs in a view of the app with no network, socket or bus, under the same seccomp and the same or a narrower Landlock (it may write only the private home, its cache and the mounts of the home below `/panpak`, and the runtime folder of the view), with the links of the private home that a start makes; the stub is mounted read-only over the programs listed in `.panpak/modules`, at their real paths in the tree, so none of those that resolve inside the tree runs (a listed name that does not resolve inside the tree gets no stub; it, other files of the tree and the host's tools that the script calls do run, inside that view; resolving the names is bounded by the time limit of the probe). What the recorder writes is read by the outer stub (at most 1 MiB, a strict frame) and taken whole or not at all, but for one case (below): never any `LD_*` or `PANPAK_*` variable, any name the runtime gives a value of its own for (the folders, the buses, the agents, the opener, the portal switches of the toolkits, `GIO_USE_VFS`, `GTK_THEME`: one table, checked against the stub's sources by a test; the list is in PANPAK-FORMAT.md §7.5) or the display, the lists the runtime extends (`PATH`, `XDG_DATA_DIRS`) only with folders of the tree in front, never `OWD`/`APPIMAGE`/`ARGV0` or the working folder, `APPDIR` only as the root of the tree, every path of a value inside the tree with no `.`/`..`, the program one of `.panpak/modules`, exactly one. One case does not refuse the whole record: a variable outside those rules whose value, or an entry put in front of it, has a path outside the tree is left out alone (never taken), the rest is taken, and each start says which variable was left out (PANPAK-FORMAT.md §7.5); a path outside the tree in `PATH`, `XDG_DATA_DIRS`, `APPDIR` or `G_RESOURCE_OVERLAYS` still refuses it. The record is in the store (0600), which the app cannot write, bound to the root, the script, the session and the language. The program then gets the library path of the runtime, not the script's; when the script set `LD_LIBRARY_PATH`, the record is kept only if every library the program loads is the same file without it (KL-22). That check runs in the outer stub, outside the sandbox, on paths the package chose (the script's value, `DT_RPATH`, `DT_RUNPATH`, `DT_NEEDED`): it looks only in folders whose real path is in the tree and in the farm, never reads a library of the system (a farm link to one counts as another file), and has bounds (4096 files, 64 folders, 200 000 lookups, 5 s, 256 MiB per comparison) past which the record is refused. The recorder is only a copy that runs as a file of a tree of the store with the variable set; the write end of its pipe is inheritable only in the child that becomes bubblewrap (the threads of the stub that start other programs never get it), and the read has a time bound. A start with an option, and any start without a record, run the script as before. A probe that failed for a fault of the machine (no start mark from the stub in the view, the time limit) is not kept as a refusal: the next start probes again, at most 3 times in a row. Tests: the unit tests of `panpak_core::envrecord` (each rule, a path outside the tree leaves that variable out alone and names it, or refuses the record in the lists above, two programs, frames cut short, each entry of `G_RESOURCE_OVERLAYS`, the libraries, the faults), `tests/env_record.py` |
| The compiled Python files of a tree (PANPAK-FORMAT.md §7.6) are code that the Python of the app runs at every start: a `.pyc` that someone could write would run with the rights of the app at its next start, outside what the signed tree says; the compile runs the Python of the tree, which is code of the package, on the host | The folder is in the store, which no app can be granted (§2.1, the protected paths), and is in the view read-only with a Landlock rule for reading only; only the runtime's compile writes it. If the read-only bind is not made (the folder went away before the view), the variable is not given either, so the app never writes `.pyc` files under that path in its private home. The list of the first files is made when the tree is made by code of the runtime that reads the sources as text and resolves names in the signed index; nothing of the tree runs. That reading is bounded, since it reads files of the package outside the sandbox. Time: the whole scan stops after 10 s (GIMP 3.2.8 takes 0.07 s after its install, 0.3 s on a cold disk). Size: 4 MiB per file and 128 MiB in all, plus the first 256 bytes of each `.py` outside `sys.path`. Work: one import statement, its first line too, cut at 64 KiB and joined over at most 200 lines; a module longer than 256 bytes builds no names; at most 4096 names per file, each counted once, of at most 256 bytes and 32 parts, and a relative level of at most 32; at most 64 folders of `sys.path`, found from prefixes of 4 and 5 parts of each path, so linear in the index; at most 1 000 000 lookups in the index, one per part of a name tried (GIMP 3.2.8 makes 14 715). Memory: one statement of 64 KiB and the text of one file per reading thread (up to 3 times its 4 MiB once decoded); of each file at most 4096 resolved paths and 256 KiB of them, for a batch of 64 files at a time, so at most 16 MiB; besides, per reading thread, the set of one file (256 KiB), and the lists of the waves and the search for the private modules of `gi`, linear in the `.py` paths of the index. The deadline is checked before each file, each import statement and each name. A bound that is reached makes the list shorter: a package can only shorten its own list, which orders the compile and never limits it (tests: a parenthesis never closed over 200 000 lines, a name after the cut of a long line, levels of 32 and 33, a long module before 4000 names in 64 statements, 200 000 names in a file, 300 chains of 21 packages, long paths of resolved files, 2000 paths of 2000 parts, 500 folders of packages, the lookup and byte budgets spent, a deadline spent). The compile runs in a view of its own (the tree and the folders of the store read-only, only the folder writable, no network, no home, no socket, no bus, the same Landlock and seccomp filter) and runs the interpreter of the tree as `python -I -S` (no environment, no `site`, so no `.pth` file and no `sitecustomize`) with a script of the runtime; the interpreter itself is code of the signed package, as when the app runs it, here cut off from what the app gets at run time; it starts only at a start that the person made, as the rest of the app (ADR 0007). Every `.pyc` is checked-hash and written by a rename, and is kept only when it is right as a whole (a body that loads), so a changed source makes Python use the source, not a stale `.pyc`. The test modes of the compile (`PANPAK_TEST_PYC_*`) are compiled only in the build with test points, never in a release (`scripts/check-no-failpoints.sh`). Not covered: whoever can write the store (the person, KL-18) can write a `.pyc` with the right hash of a source and other code, as they can change the tree itself; a disk that spoils a file after the mark: `panpak doctor --fix` takes the folders away |
| `pack` (and so `convert`, on an AppImage from anywhere) reads the start scripts of the tree to find the programs that the entry runs (PANPAK-FORMAT.md §7.2), outside any sandbox; a tree made for it could make that reading endless, or turn a library that the app needs into one that is only said | The files are read as bytes and never run. Size: 1 MiB per file, 64 MiB in all; an ELF file is known by its first four bytes and not read further. Work: the words of a file are counted once, the files they lead to at most 1,000,000 in all, links followed at most 8 deep and inside the tree only, scripts three levels below the entry; the closures of the secondary programs visit at most 4,000,000 library names in all. Past any of these, or when no program is found, every program is main: every library is required, the side that refuses a missing one. The budgets are counts, so the same tree gives the same report. A script that names one program and runs another is the case the specification accepts: that program becomes secondary; in a conversion a library it lacks stops it at its start (the loader's message) instead of the install, and in a package built from source the install refuses it (a library of a secondary program is required there, PANPAK-FORMAT.md §7.9); no other library is loaded. Tests: `the_main_programs_are_the_ones_that_the_entry_script_names`, `the_closures_of_the_secondary_programs_have_a_budget_past_which_every_program_is_main` |
| The symbol check of the resolution (PANPAK-FORMAT.md §7, rule 4) reads the ELF files of a package and asks the file system about the library names written in them, outside any sandbox (the stub at a start whose cached decision no longer holds, `install`, `update`, `repair`, `doctor`): a package could name a path (`/home/<user>/.ssh/id_ed25519`, `../..`, an absolute `RUNPATH`) to learn whether a file exists from the choice that follows, or make the check endless | A loader name (`ld-linux*`, `ld.so`), a library name that is not a plain file name, and a folder of the `RUNPATH` of a file of the tree that is not written from `$ORIGIN` or leaves the tree, count as found with no question to the file system. The places that are asked about are: the folder of each file read and the folders directly below it (listed once), the `$ORIGIN` folders inside the tree, the `RUNPATH` folders of system files, and fixed system folders. Inside the tree these paths are looked at through the kernel (`openat2(2)` with `RESOLVE_BENEATH`, as every read of the tree, PANPAK-FORMAT.md §5, rule 6), so no link leads a question out of it; in the copy of a system that `floor-check` checks, with `RESOLVE_IN_ROOT`. The answer for one name is found once per folder and `RUNPATH`, and each check, together with the search for the system libraries next to the files, is bounded (1,000,000 steps per check: pairs of a file and a library, folders of a `RUNPATH`, places looked at, entries of listed folders; at most 27 checks per resolution; 16 MiB of paths and names kept by the checks of one resolution). Every place is made only when it is looked at, and every place looked at and every entry of a listed folder is paid for (a folder where a library is looked for is read only up to the steps that are left, so such a folder with millions of names costs no more than the bound in steps; the folder of the entry, whose ELF files the check reads, is still listed whole at each check); past a bound the check stops looking (also for the system libraries next to the files) and no file is left out. Its result only changes a count, which chooses between the two copies of a library that the rules already allow. Tests: `the_symbol_check_follows_runpath_and_never_looks_at_a_path_that_the_package_names`, `the_symbol_check_looks_for_a_name_once_per_folder`, `a_runpath_of_a_copied_system_stays_inside_the_copy`, `a_folder_is_read_only_up_to_the_steps_left`, `leaving_out_is_linear_and_ends_on_cycles` (panpak-core/tests/bundle_first.rs) |
| A small AppImage decompresses to hundreds of gigabytes (or millions of files) and fills the disk, or the memory when the temporary folder is a tmpfs | `convert` counts before it writes: the index of the image (squashfs or DwarFS) gives the number of entries and the size of every file, and over 8 GiB for the whole tree (what `pack` takes), 8 GiB for one file or 1,000,000 entries it stops with nothing written (`Limits::check_index`). It unpacks in `panpak/convert/` of the cache folder (`$XDG_CACHE_HOME`, or `~/.cache`), on disk, never in `$TMPDIR` or `/tmp`, and refuses a cache folder that is in memory (tmpfs, ramfs). While it writes, the read of a file is cut at what is left. Tests: `tests/convert_workdir.py`, `the_index_is_checked_before_anything_is_written`, `a_file_larger_than_the_limit_stops_the_unpacking`, `the_whole_tree_and_the_number_of_entries_have_limits` |
| What a stopped conversion leaves is removed later by another run (`convert`, `floor-check`, `panpak gc`, the collection after an update or a removal), and a partial package is removed or replaced in the folder of the result, which others may write (`/tmp`, a shared folder): the wrong thing could be deleted or written over | Removed is only what has the exact form of our names, belongs to this user, is a file or a folder and not a link, is on a disk of this computer, and whose lock is free: the process that made it holds the lock until it ends, however it ends; the thing is looked at again (device and inode) with the lock held. At a Ctrl+C the same: a thing is known by its device and inode, and a file is never removed as a folder. The path of a result is opened first as it was given, so that the kernel refuses the link of another user in a folder that everybody writes (`fs.protected_symlinks`). *Not covered:* on a network folder nothing is removed, since a lock says nothing of another computer: `panpak gc` names a work folder, and a partial package beside the result stays until the person deletes it. Tests: the unit tests of `panpak/src/outfile.rs`, `tests/convert_interrupted.py` |
| A malformed image of an AppImage (squashfs or DwarFS) makes the reader of `convert` crash, loop or read past the image | Both readers run as the person who converts, never as root, and read the image as data, from the end of the runtime or 128 KiB after it when the first image only describes the app (PANPAK-FORMAT.md §7.9). The DwarFS reader is a pinned copy of the crate `dwarfs` 0.2.1 in `third_party/dwarfs/`, zstd only, with five fixes of its checks and a limit of the bytes unpacked (`third_party/dwarfs/PANPAK-CHANGES.md`: an unpacked table refused, names not in UTF-8 refused instead of a panic, tables of ranges that are not sorted refused; found by `fuzz_dwarfs`: a list or map longer than its metadata or than 4,194,304 elements refused, where 1269 bytes asked for 24 GB, positions in the metadata checked, and the size of a file never reserved in one piece, since a reserve that cannot be met aborts `convert` past any `catch_unwind`); `convert` keeps at most 64 MiB of its metadata and 256 MiB of unpacked blocks, unpacks at most four times the bytes of the files plus 1 GiB in all (chunks of one byte that go back and forth between two large blocks would otherwise take hours; VSCodium and RPCS3 unpack 0.88 and 1.10 times, `docs/bench-data/dwarfs-unpack-2026-12-19/`), stops the walk of its index at 1,000,000 entries, 128 names or 4096 bytes in a path or a link target, 256 MiB of paths in all, and 2^24 chunks counted for the sizes of the files, a file met again counted once (checked while the list is made: names are not unique or bounded in a DwarFS image), refuses a name that is not one plain name and a folder reached twice (a loop), and a panic of either reader becomes an error that says the image is malformed, with nothing kept. backhand 0.25 adds the offset of a squashfs image to a position read from it without a check (found by `fuzz_squash`): `convert` gives it the image as a file of its own, through a window that checks every position (`panpak_core::appimage::Window`). Not covered: a fault that the fuzzer did not find. Tests: `a_panic_of_the_reader_is_an_error_that_says_so`, `the_walk_of_a_dwarfs_index_stops_at_its_bounds_before_the_list_is_made`, `the_dwarfs_reader_stops_at_its_limit_of_bytes_unpacked`, `convert_gives_the_dwarfs_reader_its_limit_of_bytes_unpacked`, `a_squashfs_position_that_would_wrap_is_refused_by_the_window_not_by_a_panic`, `a_dwarfs_name_is_one_plain_name`, `a_dwarfs_name_that_is_not_utf8_is_an_error_not_a_panic`, `dwarfs_images_made_by_mkdwarfs_are_read_as_dwarfsextract_reads_them` (`panpak/src/image.rs`), `the_window_reads_from_its_base_and_refuses_a_position_that_wraps` (`panpak-core/src/appimage.rs`), `tests/convert_dwarfs.py` (an image cut in half is refused with an error), the fuzz targets `fuzz_dwarfs` and `fuzz_squash` with the inputs that they found (`fuzz/corpus/*/regress-*`); the reading of VSCodium 1.143 and RPCS3 0.0.44 was compared file by file with `dwarfsextract` 0.15.10 (2026-12-19) |
| The `systemd-run` of the view of a converted app gives the app more than it had | In the view of a converted app, when the host has `/usr/bin/systemd-run`, that path holds a short shell script of the runtime (a sealed memfd, mounted read-only, never a file that the app can write): it drops the options, exports `--setenv`, changes to `--working-directory`, and runs the command in the same process. The app could run the command itself, so the script gives it nothing; it reaches no user manager, starts no unit and sets no property, and the command stays in the sandbox of the app. What is lost: the limits and the name of a unit that the app asked for. Tests: `the_systemd_run_of_a_converted_app_is_a_sealed_file_mounted_read_only_and_runs_the_command_in_place` (`panpak-stub/src/view.rs`) |
| `panpak floor-check` (a check of the CI for developers, not in the help) opens a package file whose signature it does not check against any key, and the copy of another system's libraries: a package made to attack the machine that checks it (a program or a script that runs, a link that leads a read or a write out, a file that a tool started on it misreads) | The command only reads. The index is checked against its root hash and every chunk against its hash before it is written; the files are written in a private `mkdtemp` folder in the cache folder, on disk (`panpak/convert/`, a folder in memory is refused), all the folders first and with `O_NOFOLLOW` and no execute bit, the links last, and a link that leads out of the tree, or a loop, is taken out (the kernel check of `Tree::link_leaves`); the folder is removed at the end. A patch of a previous version is refused. The files are read only by the ELF reader of `panpak_core`, which has bounds on every count; nothing of the package is started and no program is run on its files (the only program run is `ldconfig -p -C` on the library cache of the copied system). The copied system is read through `panpak_core::treefs::Tree::open_in_root` (`openat2(2)` with `RESOLVE_IN_ROOT`): its folder is `/` for every path, so an absolute link of that system starts again at its folder and a `..` stops there (`real_path` follows the links one by one, but every step is an `openat2` in the copy); a library of its cache or its folders that leads to nothing inside the copy is dropped, never taken from this machine; its library folders, its `ld.so.cache` (given to `ldconfig -p -C` by its real path), its gconv modules, its loader and the libraries that the resolution reads (`InfoCache`) are read that way. The image of a build (`panpak build`) is read the same way when the libraries to carry are looked for (`find_lib`, `ld.so.conf`) and when its toolkit plugins and data folders are copied (each plugin opened in the image; each data folder by its real path in the image, then copied with its links kept as links): no file of the machine that builds goes into the package through a link of the image. The copy of a data folder works by path below that real path, which holds because no build step can be running then (each step runs to its end in its own PID namespace, `--die-with-parent`), not because of the kernel. A system call filter that refuses `openat2` is `PANPAK-E2010` when `build` and `floor-check` open the image or the copy, before anything is read, not a library or a file reported missing. It touches neither the store nor the configuration. Not covered: the size of the package (it is the developer's own file). Tests: `a_copy_of_a_system_is_its_own_root`, `a_path_of_another_system_never_leads_out_of_its_folder`, `the_libraries_of_another_system_are_read_inside_its_folder`, `the_library_cache_of_another_system_is_read_inside_its_folder`, `the_plugins_and_data_of_the_image_are_read_through_it`, `libraries_are_found_by_soname_in_the_image_folders`, `tests/floor_check.py` (a package with a program and a script that would leave a mark, and `readelf`, `ldd`, `objdump`, `file`, `nm`, `strings` and `ldconfig` replaced by programs that would leave one: no mark) |
| An app stopped by a signal leaves a lock file that names a process id; in the next view process ids start again at 1, so the file looks alive and the app does not start (denial of use after a logout or a `kill`) | The last copy to end removes the stale lock files of the private folders at exit, before the mark "in use" (PANPAK-FORMAT.md §9.4); the next start searches again if the mark stayed (a hard kill of the runtime itself). A copy that is not the last touches nothing. Test: `tests/stale_lock_exit.py` |
| A launcher path with shell metacharacters (`$`, backtick, `'`) in `$HOME` runs code when the launcher starts | Paths are single-quoted in the generated launcher; control characters in them are refused |

| The SVG or the PNG of an AppImage, or of a tree that is packed, is drawn into the icon of the package on the computer of who converts it, and a parser bug runs code, or the file fetches an address, shows a file of the person, or takes the memory or the time | The image library of the system runs in a process of its own in `bwrap` (`panpak/src/app_icon.rs`): no network, only `/usr` and the settings of the fonts, read-only, none of the variables or open files of who runs `panpak`, the system call filter of the apps, 1 GiB of address space for each process, 20 seconds for each picture and at most three pictures of a package, and before them the one given with `--icon`. The picture goes in and the PNG comes out by pipes, at most 256 KiB are read, and the PNG passes the check of every icon. An `.svgz` is inflated up to 4 MiB; a PNG that says more than 16 million pixels is not read, nor one inside gzip; of the files that an AppImage has for its icon the first 64 are read. **Left:** a bug of the library can choose the picture that comes out, and could draw into it what `/usr` and `/proc` say of the computer (its programs, its processor); any format that the library knows reaches it when the file has `<svg` near its start or is inside gzip; the memory is limited for each process, and files in memory are not counted, so such a bug can use the memory of the computer for 20 seconds. Tests: `tests/icon_pictures.py`, one hostile file for each limit, and the limits read from the kernel; `many_links_to_one_bad_picture_cost_a_few_tries` |
| A package supplies an icon that a host library (gdk-pixbuf, Qt, librsvg) decodes outside the sandbox, in the shell, a dock or a file dialog, and a parser bug runs code or an image bomb exhausts memory | The icon is not copied: the entry names the stable link `<store>/apps/<id>/icon.png`, which the runtime points at a file of the installed tree (`panpak_core::desktop::point_icon`; the folder `apps/<id>` is in the store, which an app cannot write; the link is relative and replaced by one rename; `panpak_core::desktop::icon_in_tree`: the largest PNG of `[desktop] icons`, a regular file reached without a link, a PNG header of a square 16 to 1024 pixels, never an SVG), so the path stays inside the store and the host decodes the very bytes that were checked (the tree is read-only after it is made: write bits stripped, Landlock, a read-only mount in the view; its files are hard links of content-addressed blobs; a tree damaged on disk by something outside the sandbox is not covered by this row). The icon is checked by `panpak-icon` in `pack`, `convert`, `install` and `update` (PANPAK-FORMAT.md §3.1.3): PNG only (an SVG in a package is refused), a short list of chunks with right checksums (`IHDR`, `PLTE`, `tRNS`, `IDAT`, `IEND`; `pack` and `convert` remove every other chunk with one deterministic function and say which, `install` accepts only a file that is already clean), a square image of 16 to 1024 pixels, 8 bits, not interlaced, a file of at most 256 KiB, and image data that inflates, with a bound, to exactly the size the header says. The file is written as it was read: nothing is re-encoded by `install`. The icon with the initial of an app that has none is an SVG that Panpak writes itself, from a fixed table of shapes and a colour: no byte of the package goes into it. Fuzz target `fuzz_icon`; tests: `the_header_rules`, `only_listed_chunks_are_accepted`, `the_image_data_has_exactly_the_promised_size` |
| A package makes the menu entry carry a key that starts a program or changes the desktop (`Exec`, `TryExec`, `DBusActivatable`, `X-GNOME-Autostart-*`) | The entry is made from a template; the package gives only the name, the window class and the URL schemes, each checked. A test lists the keys the writer may emit (`only_the_allowed_keys_are_ever_written`) and feeds it hostile values |
| The lazy update of the entry at the start of an app overwrites a file that is not panpak's, or follows a link | The stub opens the entry with `O_NOFOLLOW`, rewrites it only when it is a regular file with the marker for this app, writes through a temporary file and `rename`, never creates a missing entry, and a failure never stops the start. Tests: `what_is_not_ours_is_left_alone`, `a_launcher_that_is_not_ours_stays_but_the_entry_is_updated` |

Not covered: a same-uid process that swaps a destination between the check and
the rename (the home directory is trusted, see §1), and a parent directory
(for example `~/.local/bin`) that is itself a link, which users may set up on
purpose. The test and bench scripts are development tools; they refuse to run
with a HOME outside their work directory and never delete outside it
(`tests/isolation.py`).

### 2.2 Private folders, user settings and home paths (tested)

Each app has its own home (spec §9.1), created with mode 0700 outside the store:
`$XDG_DATA_HOME/panpak/userdata/<id>/{.config,.local/share,.local/state}` and the cache
`$XDG_CACHE_HOME/panpak/<id>`. In the isolated view the private home is mounted at the path of
the real home and the cache at `/panpak/cache`, with `~/.cache` a link to it (§2.6); `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` name
the folders there, and these are the only writable places besides `/tmp` (a folder of the system's `/dev/shm` shared by the copies of the app, KL-13) and the `rw` home paths of the manifest. Without
the view `HOME` is the private home. The old `~/.local/share/<id>` is not touched and not writable. What the app
writes in its home is its own data: it cannot reach the real home, so a program it starts finds only that. The user's fonts,
themes, icons and toolkit settings are mounted into it read-only (§9.1): the app cannot change them. A file the app writes in its home may
be a program (a script, a binary): the view does not stop it from being run (§3, W^X is a separate decision).
`tests/app_dirs.py` runs an app in an isolated HOME and checks that:

- writes through each XDG variable and `TMPDIR` land in the right folders, and a file written anywhere in `~` lands in the private home;
- nothing the app writes reaches the real home: `~/.config/<anything>` and `~/stray` are in the private home only;
- `~/.config/gtk-3.0` and the theme folders of `~/.local/share/icons` can be read and not written, and the real files are unchanged; `gtk-3.0/bookmarks` is empty and `~/.local/share/icons/hicolor` (where the menu icons of earlier versions went) is not in the view;
- `~/.config/gh` with a fake token file cannot be read, and `~/.config` lists only what is in the private home;
- missing optional paths do not stop the start;
- `panpak data clear` deletes only the two roots of one space (PANPAK-FORMAT.md §6.11) and, when the installed app does not use it, the file that says whose it was; data whose owner is not certain only with `--unknown-owner`, after a question that `--yes` does not answer (a file about them that cannot be read here, or is of a newer Panpak, stays); it follows no link and refuses a
  root that is a link.

The user's folders are mounted as they are, read-only: there is no copy of them in the private home (it holds links to the
mounts, §2.6), no upper layer, and so no memory an app could fill by writing there. A file the user changes while a running app has it open
may be seen half changed, as for any program that reads a file that is being written. The mounts show what is in the folder
of the user at the time, so what is in them is as private as the folder: the settings of the theme can reveal which software the user
runs and hold no secret (`gtk-3.0/bookmarks` and `servers`, which list what the user has been doing, are empty files).

`permissions.home_paths` (spec §3.1.2) is the last resort for apps that insist on
a fixed place in the home folder. The manifest validation refuses broad
folders and a list of places that run code at login or hold credentials. The
list is incomplete by nature: a path outside it is not thereby harmless, and
`install` lists the access (Attention for a plain folder, High risk for the whole home and for places with passwords, keys or startup files),
so the user can judge.
The first line says the protection of the app here, by one decision (`panpak_core::protection`) that the window and the `protection` field of `inspect --json` use too. It is
"Limited" for an app with a permission that can get around the protection, by the list of `panpak_core::leaves`: the bus of the whole desktop, writing in the whole
home, in a place of passwords, keys or startup files or in another one that starts programs, a service such as Docker or the systemd of the user, an agent of the keys (one of SSH loads a library of the system for whoever talks to it), a service or a hidden place of the home that Panpak does not know, GVfs, the
native socket of PipeWire, and sound where the sound server can still load modules (KL-30). The warning of that permission says why and comes first; on the page of an installed app the line "Limited protection" says it, and the warning does not say it again when that line speaks of programs outside the protection. The request for full access (`host = "always"` or `"on-request"`) is not in the list: the app opens in the view until the person gives it, and then the line is "Off, by your choice". X11 is not in that list: nearly
every converted app has it, so the line says "On" and what X11 opens is said only by its warning ("Old-style windows (X11)"), which is always shown; "On" is therefore not
a promise that an app with X11 cannot act through the other X11 windows (KL-1). With the view on a kernel below Landlock V6 the line is
"Partial on this computer", with what is missing. Without the isolated view only a package converted from an AppImage starts, after the person allowed it (KL-4): the line is "Off, by
your choice" with the date, or "Not available on this computer" with the note that Panpak will ask, a row at the level Very high risk says that it will run without isolation, and the
line under it says only what was measured ("Panpak still limits direct access to your home folder, but the app can reach other programs on this
computer."); for every other package, and for every package without Landlock or the seccomp filter, it says that the app does not open. When more than one holds the worst is said.
For an app that is "Limited", and without the view for every app, the list of
what the app cannot do is empty, and the technical lines say what Panpak does there, not what the kernel blocks ("session bus: not
filtered (no isolated view)").
At start the stub refuses a path that is, or has above it, a symbolic link.
Landlock ties each rule to the folder opened when the rules are built, so
replacing a path by a link afterwards does not widen the access. An `rw` path is
readable and writable by the app and by every other process of the user.

An update that adds permissions (X11, network, a port, a socket, a home path or
`ro` raised to `rw`) is not published without an explicit yes: an answer at a
terminal, or `--accept-new-permissions`. `--yes` never accepts them
(`PANPAK-E5004`; `PANPAK-E1003` when the answer is no). Installing a package over an
installed app follows the same rule.

### 2.3 User folders, links and copies of an app (tested in tests/view.py)

- **`xdg_dirs`.** The folder is found by `install` outside the sandbox, with a parser that takes only the lines it understands and never grants a key it does not know, shown to the user
  and pinned. At start it is granted only if it is still the same, with no symbolic link in the way; a
  `user-dirs.dirs` changed later by anything the app can reach (it cannot write it) or by the user gives
  a warning and no access. The folder passes the same rules as `home_paths`. Listing the home folder
  is allowed only in the isolated view, where the home folder holds just the granted folders.
- **Opening addresses (new outward channel).** The app can ask the outer runtime to run the system `xdg-open`.
  The outer runtime is the only one that runs it, with its own environment, one argument and no shell. The
  rules are in PANPAK-FORMAT.md §9.3: `http`, `https`, `mailto` only, bounded length, at most 10
  processes alive in each copy, and for each app 10 addresses at once and then one every 6 seconds.
  - *Without a gesture.* An app can have addresses opened that nobody asked for, and a browser may download files from them on its own; Panpak cannot tell a click from no click. The limit slows
    them: ten at once, then at most ten a minute. The count does not begin again with a new start of the app. It does not hold without the view, with the whole session bus or with full access.
  - *`file:` and paths* are refused: they would make an application outside the sandbox open a file the
    app cannot read.
  - *`mailto` and attachments.* Some mail clients take `attach=`, `attachment=` or similar fields in a
    `mailto:` address and attach that local file to the message. The attacker then reads a file of the user
    that Landlock denied (for example `~/.ssh/id_ed25519`), by sending a mail the user may only have to confirm.
    Only `to`, `cc`, `bcc`, `subject` and `body` are passed on, field names are compared as written, and
    a line break may only be in `body`, so a header cannot be added to a mail by a subject. Tested with
    `attach`, `Attach`, `%61ttach`, `x-attach`, `;attach` and `?x?attach`.
  - *Remaining exposure.* The app can make the user's browser or mail client open any web or mail address,
    including a page that tries to deceive the user, ten times at once and then every six seconds;
    the user sees the window. The address is not hidden from the user by the runtime.
  - *Detached.* The system `xdg-open` runs in a session of its own with no inherited descriptor (the job
    descriptor of the view is not close-on-exec, and is closed for it), so it holds no handle of the app and
    no signal of the app or the stub reaches it.
  - *Browsers started by a full path.* An app that starts `/usr/bin/firefox` itself, without `xdg-open`, is not
    intercepted: the browser runs inside the sandbox with the same limits as the app (no home, no sockets
    of the session), which usually makes it useless rather than dangerous. An `xdg-open` at a path that
    is not in the `PATH` of the outer runtime is not replaced either.
  - *Without the isolated view* nothing is intercepted; the app runs the system `xdg-open` inside Landlock.
- **Copies of the same app** share `/tmp` and `/dev/shm` of their own (not of the machine): the folders
  `panpak-<uid>-tmp/<id>` and `panpak-<uid>/<id>` of the system's `/dev/shm`, 0700 below a top folder 0700 of the user. Another user
  does not reach them; another app does not see them in the view. The paths can be guessed: the programs of the person outside the
  sandbox, and so an app that is not isolated (a converted app without the view that the person allowed), can write the system's
  `/dev/shm` and so reach them (KL-13). If another user made the top
  folder first, it is not used: each copy has a `/tmp` of its own, and two copies do not meet there. A copy can read and replace the files of another copy of the same
  app: they are the same app with the same rights. Without `x11 = true` two copies each have their own IPC
  namespace and a single-instance guard based on System V IPC does not see the other copy (known limit).

### 2.4 Removal (tested in panpak/tests/remove.rs)

The folders that `panpak remove` deletes in (the store, `userdata`, the cache, the runtime folder, the folders of the app in the
system's `/dev/shm`) can be written
by the user and by any program that runs as the user, including another app whose permissions give it a `home_paths`
entry. A link put in place of a folder must not make the command delete something else.

- Below the first folder every step is `openat`, `fstatat`, `unlinkat` or `renameat2` on a descriptor of the folder
  that was opened before, with `O_NOFOLLOW`; no path is built from strings. The folder a walk enters is the one that
  was looked at (same device and inode), a link met inside is removed itself, and a walk does not cross to another file
  system and stops at 512 levels (leaving the rest in place and saying so).
- A data or cache folder that is a link is not followed and not removed; the command ends with `PANPAK-E2003` naming it.
  A link in place of `apps/<id>`, a tree or a farm is moved or unlinked as a link, never entered. Tested for each place the
  command touches (`a_link_in_place_of_any_folder_never_deletes_outside`).
- The folder of the app is moved to `removing/` by one rename before anything shared is deleted, with a journal. If the
  process is killed, the next command finishes from the journal, which is parsed strictly (package names are plain file names,
  roots are 64 hex digits) so that a damaged or planted journal cannot name a path outside the store. A fuzz target
  (`fuzz_journal`) covers the parser. An install of the same id first finishes any interrupted removal that nothing holds up.
- When the person chose to delete the data too, the journal says so, and any later command can finish it, one that only reads (`panpak list`) too. It takes the lock of the app and that of its copies without waiting, and leaves the work to a later command when one is held. It deletes nothing
  when the app is installed again or a package file used the data meanwhile (its start leaves a mark), when the note on whose the data are names another key than the journal, or none; and an app that was installed again loses neither its record nor its tree. What cannot be deleted is said once.
  A package file runs the runtime that is in it: one made with a Panpak from before this rule leaves no mark, so its new settings can go with the old ones (its documents stay, and data of another owner too).
- **The files that look like documents stay** when the data of an app are deleted (PANPAK-FORMAT.md §9.6): a person may have saved them there. So an app can leave visible files behind, which take room and are only files; they are never run or opened by Panpak. A file whose name begins with a dot, or in a folder whose name does, is not one of them: notes and archives that an app keeps in such a folder go with its data. The count that is said is bounded (5000 files, 2 seconds, folders of at
  most 5000 names); when it is not known no number is said, and what stays is the same.
- A removal cannot run while a copy of the app is alive (the lock of the copies); the lock is held for the whole removal.
  A copy that a runtime before the short folder name of PANPAK-FORMAT.md §9.2 started holds the lock where that runtime put it, and the removal looks
  at that one too; a `panpak` command older than the runtime that started a copy does not see that copy.
  A start takes the shared lock of the copies before it reads anything of `apps/<id>` and checks again, once it has the
  lock, that the app is still installed: a start that comes in during a removal waits, then ends with `PANPAK-E2004` and
  does not run the app (tests/remove_race.py); a removal that holds the lock for more than 10 seconds (one that asks, with `--purge-data`)
  makes the start end with `PANPAK-E2012` instead, without running the app either. Without bubblewrap the lock goes on to the app itself, so a copy is still seen.
- A launcher or desktop entry that panpak did not write (no marker), or that is a link, is left alone and listed.

The menu action `remove --ask` runs with the rights of the user from an entry that panpak wrote with the absolute path of
its own binary; it uses `zenity`, `kdialog`, `notify-send` or `gdbus` only from `/usr/bin`, `/bin` and `/run/current-system/sw/bin`,
passes the app name (which comes from the package) as one argument without a shell (and, without those tools, as text of a notification of the user's own session, to the notification service of the desktop and, if it is not there, to the portal, with the characters that start markup written as entities and no control characters; the buttons are the only way to answer, an answer from the service counts only if the signal is sent by the owner of the name `org.freedesktop.Notifications` and carries the number of that notification (the number is small and another program of the session can guess it, but cannot write another sender), and a question is withdrawn after 5 minutes on the service and 1 minute on the portal, which is asked only from a scope of an app, because it refuses other callers in silence: a late click does nothing), removes markup characters and control
characters from it, and never deletes data. Another program that can write the user's `~/.local/share/applications` could
point an action elsewhere, but it could do the same with the launcher entry itself.

What the portals keep for an app (its documents, and the permissions for the camera, the notifications, the screen and the like) is kept by its name on the desktop. `remove` takes both back, also when the data stay: the same
owner is asked again. When the store cannot forget the permissions, or it is not certain whose they are (the record of the key is damaged), the app is removed all the same, and it is said (in the output of `panpak remove`; a removal from the menu or from the Panpak app does not show it). Before a name goes to another owner of the id, or data are given to another package, both are taken away, from every table of the store that names the app (never from a list of Panpak: portals and desktops add tables, as GNOME does for the
shortcuts of the desktop, which every app may ask for through Wayland), and the store is asked again. The documents of a drag, which are in no table, go with the document portal that runs. When something is left, or the store cannot say (no session bus, and the store on the disk names the app), the name is not given and
the data stay where they are (PANPAK-FORMAT.md 6.11, `tests/second_owner_portal.py`). *Not covered:* a removal while the store cannot write the table of the documents (a full disk): they are said to be taken back, and the same owner can find them at the next session; a desktop whose permission store is not the one of `xdg-desktop-portal`, or keeps its tables elsewhere than `$XDG_DATA_HOME/flatpak/db`; what the store has only in memory (its files were deleted by hand, or it could not write them); a
question of the desktop that is open at that moment and writes its whole entry back afterwards. An app with the id `<id>.desktop` has on the desktop the name that GNOME writes for `<id>`: it loses its answers with the other one, and gets none.

### 2.5 Hardening of the app process (tested in tests/hardening.py and the unit tests)

- **What the store guarantees about the installed files, and what it does not.** (PANPAK-FORMAT.md 6.2 to 6.5.)
  *Guaranteed, and tested:* the signature and the pin are checked at every start; a version is never named (`current`, a tree, a blob) before what it leads to is on disk,
  so a crash or a power loss leaves the app on a whole version (`tests/interrupt_8a.py`, `tests/blob_visibility.py`, `tests/failpoints.py`: every step of every command stopped);
  a blob in `blobs/` was complete and on disk when it got its name (on ext4, btrfs, xfs and f2fs with Linux 5.17 or later by one `syncfs` of the file system, which also
  waits for the data other programs have not written back there, so a program that keeps writing can slow an install but not make it name a blob early; elsewhere by an `fsync` of each file); two commands never change one app at once (the lock of the app); `install` (from a file or from an address), `update` and `repair` check every blob they reuse, also a blob that another app put in the store and that is why a file was not downloaded (a blob that does not match is made again from chunks downloaded then),
  against the signed index, large or small (the file of a tree is a hard link to the blob, so a tree would inherit a damaged or altered file; this replaces the rule of step 8d that `install` did not hash a blob that was in the store, and costs one read of the file); `panpak doctor <app id>` compares the whole tree with the signed index; a start whose files are gone stops with a message and a command (`PANPAK-E2007`).
  *Not guaranteed:* that the files are what they were at install. a start does not hash the tree, because **a program
  that can write the store of the user can change an installed tree** (and the launchers, the records, `panpak` itself): the signature cannot protect against what runs as the user outside the sandbox.
  The sandboxed app cannot write the store (the tree is read-only to it, and the folders outside its own are not granted), except an app with the permission `gvfs` when a location that exports the store is mounted in the session (KL-33). Bit rot is not guaranteed against either, except as below.
  *Built in step 8d (`PANPAK-FORMAT.md` 6.7):* the daily background job of each app also reads part of the installed files against the signed index: a budget of megabytes per day
  (`background.verify_mb`, 64 by default, 0 turns it off), going round all the files in the order of the index over the days (the cursor is in `update-state`). What it finds is noted there, shown by
  `panpak list` and `panpak doctor`, and repaired from the chunks of the update URL when no copy of the app runs (right away, or when the last copy ends; a start never waits for the network). It finds silent damage; it does not
  stop a program that is running as the user from changing a file after the check (or from writing `update-state`), and it is not integrity protection against such a program. Limits that remain:
  a repair from the update URL needs the URL to serve the installed version (when it has moved on, `panpak repair --from <package>` or an update is the way), and only the installed version is
  read, not `previous`. The translations of a language that the tree does not have (`PANPAK-FORMAT.md` §7.8) are not read when they are absent; when such a file is there
  (for example a tree that a direct start of the package made whole), it is read like any other, so the unsigned list `trees/<root>.langs` can only explain files that are missing,
  never hide a changed one.
- **What Panpak cannot read it does not take for missing.** (PANPAK-FORMAT.md 6.4, 6.6, 6.8, 6.10.) A record made with a newer Panpak, damaged, or not given by the system keeps its files in the collection, by the root in its name; without that root nothing is
  collected. No package takes the place of a version made with a newer Panpak; over a damaged one the floor holds, every permission is asked, and an older package needs `--allow-downgrade`. An installed app whose trust record is not whole takes no package at all, so
  damage to that file never turns a package of another key into a first install (`tests/record_unreadable.py`). *Not covered:* the trust record has no checksum, so a character changed inside the floor, the seen revision, the key or the recovery commitment that leaves a valid value reads as another one (another key stops the start and every package, and `list` and `doctor` name it; another commitment stops every package, so also the updates, while `list` and `doctor` see no fault; damage in the number of the format, or in the word before the `:` of a key, can read as "written by a newer Panpak");
  a `waived_floor` that became higher turns the warning of the author off. The floor and the owner of the data outlive a removal (PANPAK-FORMAT.md 6.11), also when the key record is damaged: they are taken from the installed version then. That one knows only its own floor: a higher one, seen in a later update, is lost with a damaged key record unless it was written beside the data
  before, and both are lost when the installed version cannot be read either; an install over data whose owner is not known asks, and so does a package file started by itself; with nobody to ask the app starts without them. A package file started by itself does not start while the key record of the app cannot be used (`PANPAK-E1004`, `PANPAK-E0002`), or a file that says whose the data of the id are or what the author warned about is damaged, cannot be read or is of a newer Panpak (`PANPAK-E2013`): it may hold a warning. For such a file `install` says so and asks whether to go on, and leaves the data and the file as they are;
  damage to the format version in a record reads as "made with a newer Panpak" (when Panpak is already the latest, the app has to be removed and installed again; its data stays, and 6.11 says who gets them); builds from before 2026-12-25 have the defect.
- **A staged update is applied only as the user would have applied it.** The background job (step 8d) and `panpak update --stage` download and prepare a version; they do not move `current`. `panpak update --all` applies the versions that ask for no new permission and can do nothing more (PANPAK-FORMAT.md §3.3) and only stages the others: it never accepts permissions, and it refuses `--accept-new-permissions`, `--allow-downgrade`, `--switch-channel`, `--force-host` and `--despite-domain-mismatch`, which stay choices for one app. At the start of the app the stub applies it only when the checks of `PANPAK-FORMAT.md` 6.6 hold again at that moment (signature, pin or a succession signed by the pin, a complete tree), no copy of the app runs, and the version asks for no permission that the installed one lacks (or the person already accepted them, for these two records): a version that asks for more waits until the user accepts the permissions (`panpak update --accept-new-permissions`), however long that takes. A staging that was tampered with (a link to another record, a record that does not verify, a key that is not the pin) is refused at apply, not trusted from the staging. What it does not do: it does not protect against a program running as the user that replaces `current` or the pin itself (see above).
- **Test points are not in a release.** The names, the message and the variable that arms a point exist only in test builds; CI fails if a release binary holds one (`scripts/check-no-failpoints.sh`).
- **The record of an installed version is not a package.** The store keeps the signed index and manifest of each installed version in a file with
  its own magic (`PANPAK-FORMAT.md` §6.3), not the package. A reader of packages refuses it (`PANPAK-E0010`), and the stub runs one only when its
  path resolves inside `<store>/packages/`, so a record that is copied out of the store cannot be installed, and a file put in the store cannot be
  taken for a package. Tested: `panpak-core` unit tests, `tests/store_flow.py`. What it does not do: a program that can write the user's store
  (the app cannot: it has no access to it) could replace a tree; the signature is checked at every start, the tree is not hashed at every start
  (`panpak doctor <app id>` compares it with the signed index, `panpak repair` makes it right).
- **The library path reaches only the app's own programs.** `LD_LIBRARY_PATH` of the app is `/$ORIGIN/.panpak-lib-<h>/...`
  (`PANPAK-FORMAT.md` §7.1), not a list of paths of the store. A system program that the app starts inherits the text but
  finds no such folder next to itself, and uses its own libraries (before this, it loaded the package's: a defect, and a way
  for a package to change what a host program runs). When the value starts with `/$ORIGIN` (every library file of the folders of
  the programs of the tree, and of their subfolders three levels down, is the copy that the farm links, and the tree has no glibc
  of its own, §7.1), every program searches its own folder first: a program of the tree finds there the same files as through
  the farm, and a system program its own folder (`/usr/bin`, or a folder next to its libraries such as
  `/usr/lib/libreoffice/program/`), before its `RUNPATH` and the cache of the system. Those are files of the system, not of the
  package, so the package still cannot change what a system program loads. Tested: the harness reads the environment of every process of a run and
  fails when the outer stub, bubblewrap or a helper holds the variable, or when the app holds a path of the store; unit tests;
  checked by hand on glibc 2.39, 2.41, 2.43 and 2.44 and on musl (the slash in front of `$ORIGIN` keeps a folder of the current
  directory from being used there). It is a rule about names, not a barrier: a program of the package can still set its own
  `LD_LIBRARY_PATH` or `LD_PRELOAD` for what it starts, as it could before, inside the same sandbox.
- **Seccomp deny list.** The inner stub installs a filter as the last step before the exec, after Landlock, with
  `no_new_privs`, on all threads; nothing runs between the filter and the exec (every start goes through one function,
  `exec_filtered`), except for the converted apps under a process of Panpak (below), where the filter comes first and then the fork. It returns an error number, it does not kill. It refuses `io_uring_*` (`ENOSYS`), `bpf`,
  `userfaultfd`, `perf_event_open`, the kernel key ring, `ptrace`, `process_vm_*`, `pidfd_getfd`, `kcmp`, kernel modules and
  `kexec`, the mount calls old and new (`ENOSYS` for the new ones), `chroot`, `setns`, `open_by_handle_at`,
  `syslog`, `reboot` and the like; `unshare` and `clone` with any new namespace (user namespaces first of all); `clone3`
  (`ENOSYS`, so that the C library goes back to `clone`); `ioctl` `TIOCSTI` and `TIOCLINUX`; `personality` other than plain Linux;
  every non-native architecture and x32. The full table with the reason of each entry is `PANPAK-FORMAT.md` §9.8. Tested:
  the program against an interpreter for every entry; the filter loaded in a child process of the real kernel; the same calls from an app
  started by the real launcher (ENOSYS or EPERM as documented, threads, fork and exec still work). Costs about 0.1 ms
  at start and tens of nanoseconds a call. `panpak doctor` reports kernel support; without it the app does not start.
- **Device ioctl.** From Landlock V5 the app can do an ioctl only on `/dev/tty`, `/dev/dri`, the pseudo-terminals `ptmx` and `pts` and, with the
  category `camera` of `devices`, the capture nodes of the camera (and on descriptors it inherited, such as its terminal). `/dev/null`, `/dev/zero`, `/dev/urandom` and the other nodes refuse it with `EACCES`
  (tested per device).
- **Variables that point at the tree (`[env]`).** The manifest can set a short list of variables, with values made of `${PANPAK_ROOT}` and a relative path inside the tree
  (PANPAK-FORMAT.md §3.1.6). The list leaves out everything that changes how code is loaded from outside the tree (`LD_*`) or that the runtime protects; `pack`, `install` and the runtime check
  each value, and `pack` refuses a path that is not in the tree. What a package can load is therefore what its signed files contain. It replaces the shell script that a source build used to need as its entry.
- **Builds from source (`panpak build`).** The build runs in a user namespace of bubblewrap with one user id, no network (except the first run of a recipe that says `network = "fetch"`), the source
  read-only, and a memory cap. The commands of the recipe get an empty environment (only the variables the build sets; none of the user's) and their own terminal session (`--clearenv`, `--new-session`).
  The steps that fetch (`apt-get`, and the first Zig build with `network = "fetch"`) run with the network of the host, so a recipe must be trusted for those steps; a package name that starts with `-` is refused.
  The packages of the image come from a dated archive, whose signature apt checks, not its day. Lists that were kept from before (`PANPAK_BUILD_DEBS`, for the CI) are checked by apt again, and panpak takes only the ones of the day, by the SHA-256 that it has for it. A package that was kept from before enters only when panpak finds in it the SHA-256 of those signed lists: apt looks at its size only. For Ubuntu the connection is https and the server is checked with the certificates of the computer that builds
  (read-only in the image; without them the build stops). For Debian it is plain http: who controls the connection can give the signed packages of an earlier day, never packages that the distribution did not sign.
  What the build leaves in its output and what a source tarball unpacks is never followed: a link that would take a write out of the tree or of the source folder stops the build.
  It is a build sandbox, not a security boundary against a malicious build script: a recipe is code, and the commit or hash it pins is what the author vouches for.
  The build steps can write to the build image, which is kept in the cache and shared by the recipes that name the same image and packages: a
  recipe can change what a later build of another recipe takes from that image (its compiler, its libraries, and the glibc family that a package built on a Debian
  image carries, KL-35). Only recipes that the person trusts should be built with one cache.
  The package records where the source and the image came from (`[provenance]`), and the libraries taken from the image instead of the pinned source are declared one by one.
- **Pseudo-terminals.** Every app may open a pty (terminals, IDEs and editors with a terminal need one), so it is not a permission. What makes it safe is
  that the view has a devpts of its own: a pty of the app is not a terminal of the user, and the app cannot read the keys the user types in another terminal
  or write into one. `TIOCSTI` and `TIOCLINUX` are refused by seccomp. A shell on a pty is still inside the same view, Landlock and seccomp as the app.
  A pty gives no new authority; what it removes is a reason why a whole class of apps could not run (`tests/pty.py`: shell, window size, job control, a full-screen program).
- **Wayland socket with a security context.** When the compositor supports `wp_security_context_v1` the app is given a
  socket of its own that the compositor knows is sandboxed (engine `io.github.panpak`, app id `panpak.<id>`), instead of the user's own
  socket. What a sandboxed client may do is the compositor's choice (screen capture, virtual input and global shortcuts are the usual
  refusals). Tested with a fake compositor, with the real Mutter (which does not offer the protocol: the app keeps the normal
  socket and `doctor` says so), and a parser fuzzed on its own (`fuzz_wayland`).
- **The resident stub in two pieces.** What reads the bytes of the app (the open-address channel) is a receiver process with no rights:
  Landlock with no rule, a seccomp allow list of 17 calls, `no_new_privs`, 32 files, 128 MiB, no new process. It passes
  validated requests to the actor (the outer stub) as frames, which the actor checks again and answers; a frame
  that is not a frame ends the conversation. Taking over the receiver gives an attacker two sockets it already had. Fuzz target
  `fuzz_receiver`; tests: the receiver runs, serves, and shows its confinement in `/proc`; the actor against a hostile receiver.
- **System font cache.** `/var/cache/fontconfig` is read-only in the view, which makes the first start with an empty private
  font cache 9 times faster (446 ms to 48 ms with `fc-match`); read-only, so an app cannot poison the cache of other apps.

### 2.6 Mount points of the view (tested in tests/view.py and the unit tests of the stub)

**The invariant.** Bubblewrap never makes a mount point by following a symbolic link that an app in the isolated view can write. Every mount point of
the view is in a tree that no app can have changed: a file system that bubblewrap makes new in the same call (the root of the view, `/run`, `/tmp` when it
is not shared, `/var`, the runtime folder) or a read-only folder of the system, never strictly below `/var/tmp` or `/dev/shm` of the view (folders of the
host that the copies of the app write), with two kinds of exception. The shared `/tmp` of the copies of an app (KL-13) is a folder of the host: the view
makes only the point `/tmp/.X11-unix` there, which a copy in the view can neither remove nor move (tested), and a program of the person outside the
sandbox, an app without isolation among them, can put a link at that name before a start (KL-13). The other: a mount nested in a folder of the user that the view mounts (an empty file over
a private file of the environment of the user, such as `gtk-3.0/bookmarks`; a writable folder below a read-only grant; a file or socket opened inside a
read-only grant) has its point in that folder of the user, which this app cannot write in this view but another program of the user, or another app with
a writable grant of it, can (KL-47 (5)). The sources of the mounts are paths of the user or of the store, and folders that Panpak keeps for this app
(its private home and cache, the source of its `/var/tmp`, its shared memory and its shared `/tmp`, the folder of its view in the runtime folder), never those of another app,
except a socket that the manifest names in `sockets_allow`, which is mounted from its own path wherever it is.
The stub, bubblewrap and the inner stub never resolve a name that an app can change on their way to the inner stub, the tree, the program or a
Landlock rule.

**The defect (closed by this rule).** Up to 2026-12-16 the view made the mount points of the home (the environment of the user, the grants, a file
opened with `panpak open`, the tree, the farm and the stub when the store is in the home, the cache) inside the private home of the app, which the app
and its running copies can change, and the source of `/var/tmp` was a folder inside the cache of the app. A link that the app left at one of those
places was followed by bubblewrap 0.9.0 at the next start, and an empty read-only file was made at its target outside the private home (bubblewrap 0.13.1
refuses a link at the place of a mount point, and the app did not start). A running copy that put a link in the place of the source of `/var/tmp` made
some of the later starts mount the folder that the link led to, with bubblewrap 0.9.0 and with 0.13.1: the source is opened by path, on every version.
Measured on Ubuntu 24.04 and Fedora 45: `docs/bench-data/view-mount-points-2026-12-16/`.

**The fix.** Every mount that the app finds in its home is made at the same path below `/panpak/home`, and the cache at `/panpak/cache`, in the root of
the view, which is read-only at the end (PANPAK-FORMAT.md §9.2, "Mount points"). Before bubblewrap runs, the stub makes in the private home a symbolic
link to each mount at its usual place, through descriptors: it never enters a folder on the way that is a link, and creates, opens or removes nothing
through a link. The links only show the app where its mounts are; the stub starts the inner stub, gives the tree and the program, and makes the Landlock
rules from the paths below `/panpak`, and refuses to start when the stub or the tree would be reached through the private home. A mount that would be
strictly inside a folder that the app may write by a grant is not made (the grant shows that place), except a mount or link that replaces what the host has
at a place (the session bus, the folder of the proxy, the Wayland socket, the opener): then the start is refused, since leaving it out would give the app
the host's object. The start is also refused, before the links of the home and the view are made (before that, some folders of the runtime folder and
the lock of the app are made, stale lock files are removed, the shared folders of the app are emptied, its cache may be wiped, the socket of the opener
of addresses is made, the layer of the session bus is started, with its systemd scope and its proxy, and the Wayland security context is registered
with the compositor; the probe of a start script, when there is one, makes the links of the home of its own view), when a granted folder is or holds a place that the
view makes itself (`/`, `/tmp`, `/run`, `/var`, `/var/tmp`, `/dev`, `/dev/shm`, `/proc`, `/panpak`, `/t`, the runtime folder by its name and by its real
path), when a mount would be strictly below `/var/tmp` or `/dev/shm` of the view, when the home is below `/panpak`, when the walk to the place of a mount
outside the home goes through the home or below `/var/tmp` or `/dev/shm` (walked as the kernel walks it, one name at a time: a link is replaced by its
text, read from the folder it is in, also when it leads nowhere on the host; in the view the home is the private home, whose links the app makes, and
`/var/tmp` and `/dev/shm` are folders that the app writes; a link on the way counts, also one directly in them; a walk that goes into `/tmp`
keeps the start from sharing `/tmp`, KL-13), when that walk goes through more than
40 links or 4096 steps, meets a name that cannot be looked up for another reason than being absent or not a folder, or
has `..` after an absent name, when a `..` of a place (also one below the runtime folder) or of the runtime folder goes above `/` (bubblewrap before
0.12 resolves the places from its own temporary root, where that leads to the host: read in its code, not measured; package paths have no `..`), and
when the walk to the runtime folder does any of that; the home is known by its canonical path and by the name that `HOME` gives it. A place that is
not walked (below the home or below the runtime folder, or any place when the view has no private home) is refused when it has a `..` at all, since its
names would not say where it leads. The walks are made when the view has a private home; without one (no home, `/` as the home, or the folders of the
app not available) only the names are checked: a place or the runtime folder with a `..`, or below `/var/tmp` or `/dev/shm`, is refused, so there the
invariant holds for the names only. When `/tmp` would be shared (KL-13) every place outside the private home and the runtime folder, the home and the
runtime folder are walked once more, with or without a private home, to find one that leads into `/tmp`: then `/tmp` is not shared. A place below the runtime folder, a
new file system of the view, is not looked up on the host, so a folder there that a program of the session serves (GVfs) is never asked for while the app
starts. The check costs, at each start, one `realpath` of the runtime folder, and one `lstat` for each name on the walk to the runtime folder (by its name
and, when that differs, by its real path) and to each place of a mount outside the home and the runtime folder, with one `readlink` for each link on
the way, and, when `/tmp` would be shared, one more `realpath` of the runtime folder and the same walks again; in the view, one `fstat`
for each socket rule. A file given to `panpak open` that is in the folders that Panpak keeps for the apps (their homes, their caches with the sources of
their `/var/tmp`, their shared memory and their shared `/tmp`, the folders of their views in the runtime folder) is refused (`PANPAK-E5001`) with and without the view and the
document portal, and so is a folder for renaming that is in them or holds them. A file that the view mounts by its path (without the document portal), or
the folder of a file opened for renaming, is also refused strictly below `/var/tmp` or `/dev/shm`, and when it is or holds a place that the view makes
itself; that check is made on the path that is mounted, where the view mounts it. In the view a socket of the
manifest gets its Landlock rule at the place where the view mounts it, opened without following a link, and only when it is a socket; a socket inside a
folder that the app may write by a grant gets no rule of its own. The probe of a start script and the compile of the Python files use the same paths
below `/panpak` as the app; the probe mounts its stub over each program at its real path in the tree (its links resolved inside the tree, within the
time limit of the probe: the links are the package's). The folder of the large temporary files of the view
(the source of `/var/tmp`) is `$XDG_CACHE_HOME/panpak/.tmp/<id>`, outside the cache of the app, in a folder that no app in the view sees. The rights of Landlock are
those that the home gave before. An app that changes its links (another copy of it included) changes only what it sees itself; at the next start the stub
puts them back. The tests: the arguments of bubblewrap have no mount point below the home but the home itself and no source inside the private folders
but those two roots (unit test of `view.rs`); a link at the place of a mount of the home, which leads to a folder of the test, is never followed, in a
real view (unit test of `view.rs`, `tests/view.py`), and the same check fails on `dea264a`; a link on the way, a link of the app, a mount point of an
earlier runtime and the app's own files at those places (unit tests of `homelinks.rs`); each refusal of the plan, a home named through a link, and the
places refused for a file opened on its own (unit test of `view.rs`), a file of the private folders of the apps and a folder for renaming that holds
them refused for `panpak open`, with and without the view (`tests/open_rename.py`), and in a real view a granted folder that holds the runtime folder refused at the start (`tests/view.py`; it fails without the
check of the plan); the private folders of the apps all named (unit test of `layout.rs`); a socket rule on the socket itself, never on a folder or
through a link (unit test of the stub), with one exception: the folder of the socket of the sound server of Panpak, mounted read-only and
holding nothing else, where with Landlock V9 the app may only connect, so that a server that restarted is found (PANPAK-FORMAT.md §9.2;
the rule is on the folder itself, never through a link, and reaches a socket made after the start and no socket outside: unit tests of
the stub, the second only with Landlock V9); the paths of a recorded environment compared with the tree as the view showed it (unit test of
`envrecord.rs`); the programs of the probe found inside the tree and within its time limit (unit test of `envprobe.rs`). What remains: KL-47.

### 2.7 Programs that Panpak runs outside the sandbox (tested in the unit tests of `panpak_core::hostprog`)

- **Only programs of the system.** Panpak, its runtime and its stub run some programs of the system outside the sandbox: `bwrap` for the
  isolated view and the builds from source, `xdg-dbus-proxy` for the bus, `pipewire` and `pw-config` for the sound server of Panpak,
  `xdg-open` for the links an app opens, `ldconfig` to read the library cache, `gsettings` and `systemctl` at a start, `zenity`,
  `kdialog`, `notify-send` and `gdbus` for the questions and notices of the command line, `lpstat`, `update-desktop-database` and
  `update-mime-database`, `git`, `systemd-run` and `chmod` for the builds from source, and `pkexec` for the dialog of the system permission. Each is taken only from the folders `/usr/bin`, `/bin`, `/usr/sbin`, `/sbin` and
  `/run/current-system/sw/bin` (NixOS), in this order, a folder that is the same as an earlier one looked in once, and only when the file,
  after its links, is a regular executable file that belongs to root and that neither its group nor others can write, in folders that
  belong to root and that others cannot write (a folder that others can write is accepted with the sticky bit, as `/nix/store`, where they
  cannot remove or rename a file of root). Never from `PATH`, from the program of a running process or from a folder of the user: an app
  that can write the hidden folders of the home could put a program in `~/.local/bin` or make a process of its own look like the one
  Panpak looks for, and Panpak would run it outside the sandbox. A program that is not found this way is not run. Where its absence
  changes what Panpak does (bubblewrap, `xdg-dbus-proxy`, `pipewire`, `pw-config`, `xdg-open`, the programs of the builds), the message or
  `panpak doctor` names it; where it only skips a step (`update-desktop-database`, `gsettings`, `ldconfig`, `lpstat`, `systemctl`, the
  notifications of `remove`), nothing is said. A `bwrap` that is there and refused is named as refused, not as missing. The sandbox helper
  (`PANPAK-FORMAT.md` §9.10) runs only `/usr/bin/bwrap`, the path that its AppArmor profile names, and checks that file and its folders
  with the same rules before it runs it. The dialog of the system permission (`PANPAK-FORMAT.md` §9.10) runs `pkexec` with `/bin/sh`:
  `/bin/sh` passes the same checks at that path and is run by that name, because the password window of the system shows the command it
  runs; the script runs as root and finds its programs in its fixed `PATH` of the folders of the system (`/usr/sbin`, `/usr/bin`, `/sbin`,
  `/bin`), which only root can change. The programs of Panpak that root installs (today the sandbox helper) are taken only from
  `/usr/libexec/panpak`, with the same rules, never through a link (its profile attaches by path), and that folder may not be writable by
  others even with the sticky bit (another account could put there a hard link to another file of root); it is not looked in for any
  other program. A folder of root that this account cannot enter (the ACL of the sandbox helper has no entry for it) is told apart from a
  missing file, so that `doctor` says which.
  Each search reads the metadata of the file and of every folder on its way: measured 2026-12-20 on commit 56ade91c of this change, 8 to 14 µs for one,
  warm (Ryzen 7 7735HS); a start of an app in the view makes about seven (`bwrap`, `xdg-dbus-proxy`, `gsettings`, `xdg-open`, `systemctl`), under 0.1 ms.
  A program installed elsewhere (in `/usr/local/bin`, by Homebrew in `/home/linuxbrew`, in `~/.nix-profile`) is not used.
- **Not covered.** The programs of Panpak itself (`panpak` and the stubs of the runtimes in `~/.local/share/panpak`) belong to the user and
  are not checked: an app that can write there can already change Panpak, and only an app at the level Very high risk, or with the whole
  home, can (KL-18). The programs of the system run with what the user's files tell them: `xdg-open` and the portals choose the program
  that opens a link from the `.desktop` files and `mimeapps.list` of the user, so an app that can write `~/.local/share/applications` or
  `~/.config` (the hidden folders of the home, or the whole home) can choose what opens the next link outside the sandbox.

### 2.8 Front ends and the JSON contract (tested in panpak/tests/json.rs)

- **A front end cannot answer for the person.** With `--json` every option that answers a question (`--yes`, `--trust-first-key`) is refused, and so is any option that is not in a closed list.
- **What comes from a package is cleaned.** Names, versions and files have no control character, none that hides text or changes its direction, and a limit on their length; what an app can do is not cut
  at that length. The icon leaves as bytes, never as a path, and is one of two: the PNG of the app, after the check of `panpak-icon`, or the initial that Panpak draws itself (an SVG of a fixed table of shapes; one that is
  read from a file or from a package never leaves).
- **The window of the Panpak app (`gui/`) shows every text as plain text.** Only its links are markup, and it writes their address itself. That an app with full access "is a terminal" is what the desktop file of its AppImage says, read by `panpak` below the root of its tree (at most 8 files, 64 KiB of each), and it changes only that sentence. It reads at most 16 MiB of an answer (4 MiB come through the channel), for 15 seconds; a side of the channel that then does not say its version in 5 more is given up for good, and the window has to be opened again. It reads a PNG only when the
  bytes begin as one. From its package (`gui/package`) it runs in the isolated view with one permission, X11 where there is no Wayland, asks `panpak` through its channel alone (PANPAK-FORMAT.md §9.11), and decodes the PNG of a package there. **A build that is run by hand, with no package, is outside the sandbox**: it finds `panpak` by the variable `PANPAK_BIN` or in the `PATH`, and decodes the PNG with the library of GTK, with the rights of the person, as the menu does with the same file
  (section 2.1, the row on icons).
- **`panpak start --json` runs the installed version with the runtime of the store**, not the file in `~/.local/bin`, and passes no open file of the front end to it, but the lock of a start that the window of Panpak asked for (`PANPAK_START_LOCK`), which the runtime keeps from the app.
- **`panpak update --json` installs only what the command without it would.** The key, the floor, the channel and the history are checked by the same code, and again where the version is put in place. With the `offer` of the list, which is made of the
  hashes of the installed and of the ready version, it is that version or none. A version that asks for something new waits: no answer can come through the contract.
- **A package that was refused says nothing.** Of a file whose signature was not checked no text and no version number is shown, only sentences of Panpak and the code of the error.
- **A front end that closes, or that does not read, does not stop an operation half way**, and a request to cancel counts only before the new version is put in place (`tests/operations.py` closes the front end, and cancels, during a download).
- **`rollback` and `remove` ask nothing with `--json`** (`remove` never deletes the data there): the front end asks. **Not covered:** a program that runs outside the sandbox can run `panpak` with any option, as the person can.

## 3. What the sandbox does NOT guarantee

**X11 opt-in (`[permissions] x11 = true`)**: default false. Explicit rule for `/tmp/.X11-unix`; `/tmp` is writable (without the view the
machine's, in the view the folder of the app), so no per-path X11 deny is promised by default. The abstract-socket scope (not the signal
scope) depends on the system's libxcb and on every copy of libxcb in the tree (PANPAK-FORMAT.md §9): when they all reach the display by the
path of its socket (libxcb 1.16 and later), the scope stays on and the runtime gives `DISPLAY` as that path; otherwise it is off, and non-X11 abstract sockets are open too, because
Landlock cannot limit it to the X server alone. Measured with the scope on (`docs/bench-data/libxcb-path-2026-12-19/`): libxcb 1.15
(Ubuntu 24.04) reaches no form of `DISPLAY`, 1.17.0 (Ubuntu 26.04, Fedora 45) reaches both path forms. The sign is the string `unix:`
in the file of the library, read as data, because no exported symbol changed between 1.15 and 1.17.0 (the same 676). Its weak point: a
compiler can write the `strncmp` of five bytes inline and drop the string; then the sign is missing and the scope stays off, as before
this rule. The opposite, the string in a libxcb that does not read the path, is in no source read; it would leave the app without its
window, never widen the sandbox. The copies of the tree are read too because a start script can load them before the system's (the binary
`AppRun` of appimage-builder puts the folders of the app first in `LD_LIBRARY_PATH`; Cura 5.14 then loads its own libxcb, which has no
sign, and with `DISPLAY` as a path did not start; with this rule its scope is off and it starts: `docs/bench-data/final-parity-2026-12-19/`). A copy that the index does not name as libxcb (another
SONAME and another file name) is not read: then the app may fail to reach the display, and gets nothing more. `install`, `doctor <app>` and
every start say which case holds. An update that adds a copy without the sign turns the scope off with no question: `x11` was already
granted, the permission screen never promises the scope to an app with `x11`, and the update prints its isolation lines before the
download: the copies are read only from a complete tree of the new version already in the store, otherwise they count as unreadable;
the start and `doctor <app>` say it afterwards.
Proven with real `xdpyinfo` on Xvfb and XWayland: default refused, opt-in works; signals to the parent still denied.
Warning at install and in `doctor <app>`: the app can see and control the other X11 apps of the same X server (not Wayland windows), read
what is typed in them, and read what is copied in any app, at any time. At every start, a shorter warning: it can see and control the other
X11 apps and read what is copied in any app.
The clipboard, measured on GNOME (Fedora Silverblue 45, 2026-12-19, `docs/bench-data/x11-clipboard-2026-12-19/`): an X11 app in the
view, never in front, read the clipboard and the primary selection that a Wayland app had set, at every try, through the selection
bridge of Mutter, with the cookie of the session and with an untrusted cookie alike. Other compositors are not measured.
The same reading of selections would give an X11 app the key of a drag and drop between other windows when it travels over X11 (the
selection `XdndSelection`), and with it the files of that drag before the app they were meant for: deduced from the rules of X11, not
measured (KL-7).
How it controls them, read in the sources, not measured here: `XSendEvent` sends an event to any window of the
X server with no check on who sends it, and GTK 3 and Qt act on such key events; the fake keys and clicks of XTEST stay in Xwayland,
unless the compositor set it up to pass them through libei, where GNOME (the RemoteDesktop portal) and KWin ask the user first. Wayland
windows get input from an X11 app only that way.
Known limit: where the scope is off (above), an app with `x11 = true` and the network reaches the abstract
sockets of the host, also in the isolated view, as Flatpak with
`--share=network` does (abstract sockets belong to the network namespace).
Among them is the socket of the session manager (ICE): the app reaches it,
but ksmserver (Plasma 6.8.2) and gnome-session 46 refuse its registration
without the cookie of the session, which is not in the view (measured,
with the view: `docs/bench-data/x11-ice-2026-12-15/`); on KDE a session
saved by hand after that held nothing to run at the next login. Not
measured: a login after a restart, another way to get the cookie, many
connections held open. Where the scope stays on, the app does not reach them.

- **X11**: the X11 protocol does not isolate clients (keylogging,
  screenshots, input injection across windows of the same server).
  Verified: X11 socket reachable. On X11 a malicious Panpak app can spy
  on other windows. Real mitigation only on Wayland (compositor-level
  isolation).
- **Unix sockets and D-Bus (known way out of the sandbox).** Landlock
  filters `connect()` to a path socket only from ABI V9. On older kernels
  it does not, and the sandbox grants `/run` for reading, so the app
  reaches Wayland, PulseAudio/PipeWire and the session bus through
  `$XDG_RUNTIME_DIR/bus` with no permission asked. Checked on kernel
  7.0 (Landlock V8) with a test app in an isolated HOME and the real
  session bus: the app reads `NameHasOwner` for `org.freedesktop.secrets`
  (true), introspects `org.freedesktop.systemd1` and `org.freedesktop.secrets`,
  and a call to `org.freedesktop.systemd1.Manager.StartTransientUnit` reaches
  systemd, which only rejected the deliberately wrong arguments. Nothing was
  started and no secret was read. With a correct call, the user's systemd
  would start a unit outside the sandbox. `sockets_allow` cannot change this
  below V9 (the stub refuses it there). On V9 the default is the opposite: a
  path socket is denied unless `sockets_allow` lists it, except, without the view, in the shared /tmp (KL-4). A package that lists
  a bus socket makes `install` and `update` list "Desktop services. It can talk to every service of your
  session." at the level Very high risk, the highest, and the first line (of `update`, when that is new) says "Limited" ("Not available on this computer" where apps do not start; §2.2): through the
  bus an app can start programs outside its view. An app that does not list a bus
  socket gets no bus, or, in the isolated view with a systemd user manager and
  `xdg-dbus-proxy`, the filtered bus below.

**The filtered session bus (PANPAK-FORMAT.md §9.5; tested in tests/dbus_filter.py).**
An app in the isolated view can have a session bus that goes through `xdg-dbus-proxy`, one per start.
What it can do: read the appearance settings and be told when they change; ask the desktop not to
sleep or lock (Inhibit); own and reach its own application id, so that copies of one app find each other
(single instance); and, with the permissions, show notifications, put a tray icon, own up to
8 names declared in the manifest. What it cannot do: everything else on the bus. The test calls every
method of the interfaces that the real portal exports on a private bus through the
proxy with the product rules and checks that the proxy allows exactly what the rules allow and refuses the rest: the methods of
`Settings`, `Inhibit`, `Print`, `ScreenCast`, `OpenURI`, `FileChooser` and the requests and sessions reach the portal, and
`Properties.Get`/`GetAll` on the portal object reach it (the router then decides each by the interface named in the body), with
`notifications` also `Notification`; every other interface is refused by the proxy; names of other services (`org.freedesktop.secrets`,
`org.freedesktop.systemd1`, the keyring, `ca.desrt.dconf`, the shell, the accessibility bus, `login1`,
`PolicyKit1`) are refused even though a service answers on each of them. The rules never use `--talk` for the
portal: `--talk` would open every interface. The same checks give the same result with the proxy 0.1.5 of
Ubuntu 24.04 (closed list and direct checks; the stub itself was run only with the system proxy, 0.1.7).
*What grew with the specification of 2026-12-09* (PANPAK-FORMAT.md §9.5, §3.1.5). Printing, screen sharing, the input methods and the
properties filter and the category `camera` are implemented; `remote_desktop` is not implemented yet (it comes with the code of its permission).
- Every app, with no key: printing (`Print`: the person chooses the printer in a window of the system; with the token of that choice the app
  can print again without a window), screen sharing (`ScreenCast`: the person chooses what to share in a window of the system; if the person
  lets the system remember the choice, the app can capture the same screen or window at later starts with no window, as an app of Flatpak
  can), and the input method portals of IBus and Fcitx (the input method portals do not fully bind an input context to the app that made it, and
  the router does: an app reaches only the input contexts it made, on the portal that made them, and the node above the Fcitx contexts is closed;
  an app outside Panpak is not bound in this way, KL-43; the buses of IBus and Fcitx stay closed; of the generic D-Bus interfaces only
  `Properties` on the input context objects and the two calls the clients make when they start are open: `Peer.Ping` on the IBus portal object and
  `Introspect` on the Fcitx input context objects; the `Properties` rule also reaches the IBus portal object, which has no properties).
- With `remote_desktop` (not implemented yet): the remote desktop portal, which sends keys and pointer events to every app; with a remembered
  choice the app can start a session with no one at the computer. A remote desktop session can also carry a capture of the screen.
- With the category `camera`: the camera portal, and the V4L2 nodes that only capture video, in the view with their ioctls
  (the kernel surface of the camera drivers, and through it commands to the camera itself: the ioctls of a node are not filtered one by one,
  and a driver such as uvcvideo passes the controls that the maker of the camera defines; whether one of them can change the camera for good is
  not checked) and the listing of the view's own `/dev` and of the folders below it (its own devpts among them); a node that can also output video at the start (a virtual
  camera that shows both sides) is not given; a virtual camera that shows only its capture side is, and the app can feed it once its producer
  detaches (KL-40). The stub asks each `/dev/video*` node for its capabilities at each start, only for an app with the category.
  Measured 2026-12-14 on Ubuntu 26.04 with v4l2loopback (the notes of the run are not in the repository): the capture-only node is in the view and gives frames,
  the node with both sides is not, an app without the category gets no node and is refused the portal; the portal passes through the router to
  the window of the system and hands over the PipeWire descriptor.
- The properties of the portal (`Properties.Get`, `GetAll`) for the interfaces open to the app: the proxy cannot select a call by its
  arguments, so the router is the only layer that decides by interface. It answers `OpenURI` and `FileChooser` itself (their properties never
  reach the host), forwards the open interfaces, and refuses the rest, `Set`, an empty interface name, a wrong signature, an unreadable body and
  a call with no interface field; while the identity is pending a call for an interface that needs it waits.
- *Identity.* The portal treats a host app as trusted (location is exact, background is
  always allowed, notifications are not asked, file choosers return real paths). The id it
  uses comes from the systemd scope of the caller, so the outer stub always makes its own scope,
  `app-panpak.<id>-<n>.scope`, even when started from a terminal (or reuses the scope the desktop gave the app, when its name already gives `panpak.<id>`), and starts the proxy only after the scope exists (the portal sees the
  cgroup of the proxy; tests/dbus_filter.py fails if the order is wrong); otherwise the app would be
  known by the id of the terminal (`app-gnome-org.gnome.Ptyxis-…`), with its permissions. The id is
  `panpak.<id>`, never the upstream id: an app converted from a Flatpak or an AppImage that has the
  Flathub id does not share the grants, documents or desktop entry of that Flatpak. The app can never call
  `org.freedesktop.host.portal.Registry.Register`, which would let it choose any id that has a desktop file.
  The identity is a label of the cgroup, not a boundary: a process of the user can ask the user's systemd to move processes of the user
  into another unit (the desktop does it after the start, `app-gnome-<id>-<pid>.scope`; a hostile process of the user could do it too),
  within what the kernel allows (write access to `cgroup.procs` of the common ancestor). The sandboxed app cannot, in the view: it reaches
  neither the user's systemd (the proxy refuses `org.freedesktop.systemd1`) nor a writable cgroup file system (`/sys` is a read-only bind
  in the view, and Landlock gives `/sys` read rights only, which also holds without the view; tests/dbus_filter.py tries to write
  `cgroup.procs` from the app). Without the view on Landlock below V9 the app reaches the session bus and so the user's systemd (KL-4): it
  could already start units and move processes of the user before the delegation below, which adds nothing there. *Delegation.* The
  scope of the app is made with `Delegate=yes`, so that the runtime can bring itself back into it when the desktop moves it out
  (docs/DESKTOP-INTEGRATION.md §6). Delegation lets the user, who already owns `user@<uid>.service` and everything below it, manage the subtree of
  that scope and have systemd move processes of the user into it; it gives the app nothing, for the reasons above. The runtime moves the
  processes it reads in the `cgroup.procs` of the desktop's scope: between the read and the call a process can end and its number be
  given to another process of the user, which would then be moved into the scope of the app (a window of one D-Bus call, in the first
  second of a start; the call takes numbers, not pidfds). The note `scope-split` in the runtime folder of the user is written without
  following a link and read by `doctor` as untrusted text (no link, no FIFO, at most 2 KiB, control and direction characters removed). The router reads the answer to its own
  `Register`: when the portal refuses the identity (for example because the entry `panpak.<id>.desktop` is missing or cannot be loaded), the app is without
  identity, and the router closes every portal interface except `Settings`, `Inhibit`, `OpenURI`, the file chooser and the requests and sessions of those
  (`NotAllowed`), so an app is never known to a portal that keeps permissions by the same empty name as every other app in that state. The app cannot pass for the answer to `Register`: a message of the app with a serial in the router's range ends the connection, and the answer is recognised by the number of the call on its way to the host. Known limit: while the portal does not answer, the closed calls wait, and the calls that the app makes after them wait behind them in order (no time limit; at most 16 calls and 1 MiB per connection). The older service
  `org.freedesktop.Notifications` (opened by the proxy rules with the permission `notifications`) is not a portal interface and is not part of this rule; the router lets the app change and close only the notifications that it made (PANPAK-FORMAT.md §9.5), because some services let any client do it to any number. The install and the
  update write the entry before the launcher. A menu editor can take the identity from an app (it deletes the entry or writes `Hidden=true`): the app then keeps working, with the
  portals closed as above, `panpak doctor` says it and `panpak doctor --fix` puts the entry back, the first start asks the person once when the entry is missing or hidden (a missing launcher alone is told by `doctor`, not asked), and only a button that was pressed writes (a closed window, an ignored or expired notification and a tool that fails write nothing: the app then starts with the portals closed and `doctor` and `inspect` say it), and `panpak hide` takes the app out of the menu
  with `NoDisplay=true`, which keeps the identity (seen with the portals 1.21.1 and 1.22.1, with `Hidden=true`, a missing entry and a missing launcher taking it away; the
  rule is GLib's: an entry that is hidden or whose program is missing is not loaded). The state of the choice (`apps/<id>/menu-hidden`) and the mark of the question
  (`apps/<id>/identity-told`) are in the store, which the app cannot write, and the entry and the launcher are in the protected folders `~/.local/share/applications` and
  `~/.local/bin`; the stub reads the entry at each start without following a link, `panpak identity-lost` is started by the outer stub only, a launcher that Panpak did not write is left as it is by `doctor --fix` and by the question (the entry then names it, so that program has the identity of the app: only a program of the same user can have put it there, KL-18), and the name of the app in its
  window and notification is written without markup.
- *Documents.* The app sees only the files granted to `panpak.<id>`, in `$XDG_RUNTIME_DIR/doc`, with the rights
  the outer stub gave each file, and the user can revoke them in the desktop settings. The app never has the document portal.
- *Addresses.* The portal's `OpenURI` is never given: the portal passes `mailto:a@b?attach=/home/user/.ssh/id_ed25519`
  to the mail program unchanged (tested in the study), and the proxy cannot look at arguments. Addresses
  go through the stub's channel (PANPAK-FORMAT.md §9.3).
- *Notification signals.* `NotificationClosed` of the older service is sent to everyone (measured on the GNOME Shell of
  the development machine: the message has no destination). `ActionInvoked` was not measured, because it needs a click;
  it is treated the same. Any client with a match rule would see them. Not forwarded.
- *Tray.* The watcher sees the app's object and, through `RegisteredStatusNotifierItems`, which other icons exist.
- *Attack surface.* The proxy parses the D-Bus protocol of an app that is not trusted, in C with GLib. It has
  been used by Flatpak for years, and it is a system package: Panpak does not ship it. The Rust client in the
  outer stub (`panpak-core::dbus`) parses the replies of the bus with strict limits and is fuzzed
  (`fuzz_dbus`, `fuzz_dbus_names`); it never reads from the app today, and was written to be able to.

  What the stub does today, and what it does not: it removes `SSH_AUTH_SOCK`,
  `GPG_AGENT_INFO` and `SSH_AGENT_PID` from the environment of every app, and it
  sets `DBUS_SESSION_BUS_ADDRESS` and `DBUS_SYSTEM_BUS_ADDRESS` to `disabled:` unless the manifest
  lists that bus. Libdbus, GDBus and sd-bus then report no bus (tested against a
  private bus; sd-bus would otherwise find `$XDG_RUNTIME_DIR/bus`). This is
  hygiene. An app that opens the socket by path still reaches the bus below
  Landlock V9. The system bus gets the same treatment: `DBUS_SYSTEM_BUS_ADDRESS`
  is `disabled:` unless `sockets_allow` lists `.../system_bus_socket`. Each address
  is kept only for the bus the manifest names.
  One function (`panpak_core::socket_isolation`) decides from the kernel, the isolated
  view and the permissions whether an app is isolated from local sockets, and reports
  which layers are active. `panpak doctor` and `install` show them ("isolation layers:
  ..."; without the view `doctor` says only that the local sockets are not filtered, KL-4); in the view `install`, `update` and `inspect` print a warning about abstract sockets when X11 access (or a kernel below
  Landlock V6) leaves them open. Without the view the level says it, the same on every kernel: only a converted app starts there,
  at the level Very high risk (KL-4), and `doctor` says "local sockets: not filtered (no isolated view)".

- **Layers against local sockets.** Each layer works without the others, and the stub uses
  every layer the machine offers:

  | Layer | Needs | Blocks | Does not block |
  |---|---|---|---|
  | Isolated view (bubblewrap) | `bwrap` of the system that works (user namespaces allowed) | path sockets anywhere: the view holds only `/usr`, `/etc`, `/sys`, `/dev`, `/proc`, the Nix and Guix stores and the folders the app is granted, so the app sees only the sockets the policy names | abstract sockets (the network namespace is shared); a socket inside a folder the app is granted (the user's own choice) or inside `/usr`, `/etc` or `/dev` (root-owned system folders that hold none on the systems tested) |
  | Landlock V9 (Linux 7.1) | kernel | `connect()` to any path socket that the policy does not name, outside the folders the app may write | without the view, the sockets of the shared /tmp (the X server in /tmp/.X11-unix, the session manager in /tmp/.ICE-unix) |
  | Landlock V6 scope | kernel 6.12 | abstract Unix sockets and signals outside the sandbox (off with `x11 = true`) | |
  | none | | | everything: only a converted app starts here, at the level Very high risk (KL-4) |

  The policy is the same for the two path layers: the sockets in `sockets_allow`, plus the
  sockets every app gets (the Wayland compositor, the journal, with the network the resolver of
  systemd-resolved, and with `audio = true` the PulseAudio socket). On Landlock V8 and below the view is the
  only layer for path sockets. The V9 rules were tested on Fedora 44 (Bluefin, kernel 7.2.7,
  SELinux enforcing): `tests/view.py` passes there, and the test on that kernel found that the
  rules for the sockets every app may reach were dropped on the musl build (fixed; the stub now
  prints a warning when it leaves any rule out).

  **The isolated view.** The stub runs `bwrap` of the system (§2.7: never `PATH`, owned by root
  and not writable by others) with: a new tmpfs as `/` (read-only) in which only `/usr`, `/etc` and `/sys` of the host (read-only), the Nix and Guix stores, the top-level links (`/bin`, `/lib*`, `/home` when it is a link) and `/dev` as it is are put; `/var` is a new empty tmpfs with the links `/var/run` and `/var/lock`; `/opt`, `/srv`, `/mnt`, `/media`, `/root`, `/boot` and `/snap` do not exist; a new `/proc`; new
  tmpfs for `/run`; `/tmp` is the folder of the app that its copies share (§2.3), or a tmpfs of its own when that folder cannot be used; an empty tmpfs on `$HOME`, made read-only after the binds,
  with only these paths put back: the app folders (writable), the `home_paths` (as declared), the
  settings Landlock lets the app read (read-only, those that exist), with X11 the Xauthority file
  (read-only), a file opened with `panpak open` (as granted), and from the store only the tree of the
  app, its library folder (`farms/<root>`), the loader and the stub (read-only), and the link `/t` to that tree (PANPAK-FORMAT.md §7.4; a host top-level link named `t` is not put in the view); a new tmpfs for
  the runtime folder holding only the allowed sockets; for an app with network the resolver folder in `/run` read-only, for an app
  without network only the file that `/etc/resolv.conf` leads to.
  The rest of the store (other trees, packages, blobs, the cache of other apps, pins) and the rest of
  the home folder do not exist in the view (tested with fake sockets in `~/.ssh` and `~/.gnupg`, a secret
  in `~/.config/gh` and the data folder of another app). With the home folder as a mount of its own the
  paths are resolved with `canonicalize` first. Inside, the session bus, the system bus, systemd of the user, gpg-agent and
  ssh-agent do not exist (tested with fake sockets in a private runtime folder).
  Why this set (defect found with real apps: a view with `/` read-only showed every socket under `/var`, `/opt`, `/srv`, such as the LXD or a database socket, and `connect()` to a path socket is not mediated by Landlock up to V8): Landlock only lets the app read `/usr`, `/etc`, `/sys`, `/proc`, `/run`, `/dev` and its own folders, so a folder outside that set was reachable only by `connect()`, never useful to read. `/usr` and `/etc` hold the libraries, certificates (`/etc/ssl`), fontconfig (`/etc/fonts`), `machine-id`, `localtime` and `/usr/share/zoneinfo` and locale data. `/sys` holds the GPU and input device data that Mesa and Qt read. `/var` has nothing the app may read (its caches, `/var/lib/dbus` and the certificate store of openSUSE are denied by Landlock anyway), but the links `/var/run` and `/var/lock` keep old paths such as `/var/run/dbus/system_bus_socket` leading to the new `/run`. `/opt` was in the first idea of the change and was left out for the same reason (Landlock never let the app read it). A test builds a fake host with sockets in `/var`, `/opt`, `/srv`, `/mnt`, `/media`, `/root`, `/boot`, `/snap` and Nix, scans the whole visible tree of the old shape of the view (finds them) and of the new view (finds none). Known cost: where the users come from SSSD or another daemon with a socket in `/var`, the app cannot ask it.
  **Stale lock files.** Because the view has its own PID namespace, the app is always process 2 (a converted app that has a process of Panpak above it: 3) and
  process ids repeat; a lock file with a process id left by a killed copy is never stale for the
  next one. The runtime removes such files when the per-app lock shows that no copy is alive and the mark
  `userdata/<id>.in-use` shows that the last run did not end normally (see PANPAK-FORMAT.md §9.4). The app can
  neither see nor reach the mark; deleting the files it can reach only makes its own next start skip the search. What this deletes is bounded: only files recognised by content, only in the app's
  own `config`, `data`, `state` and cache folders, at most 3 levels deep, no link followed (the link is
  removed, never its target), each unlink relative to the descriptor of its folder, so an app cannot make
  the runtime delete a file elsewhere by putting a link in its own folder. A random first process id was
  not used: it needs a capability in the user namespace, and the AppArmor profile that lets bubblewrap
  work on Ubuntu 24.04 and later removes the capabilities of its children.
  `--unshare-pid` hides the other processes of the user; `--unshare-ipc` is on unless the app
  has X11 access (MIT-SHM needs shared IPC); `--new-session` keeps the app out of the session
  of the terminal (no key injection with `TIOCSTI`; the cost is that Ctrl-C in the terminal does
  not reach an app started from it, but it ends the stub, which ends the app);
  `--die-with-parent`; `--unshare-net` when the manifest asks for no network (the app keeps a loopback
  interface and nothing else; path sockets, which the view mounts, do not depend on it).
  `TMPDIR` is `/var/tmp` there, the folder `tmp` of the cache of the app, on disk (a tmpfs of the copy when the shared folders could not be
  prepared, KL-13).
  Landlock is applied on top, inside the view, so the two layers add up: the view makes the
  folder read-only, Landlock decides what may be read at all (the user's secrets are not in the view at all; what is in it and Landlock does not allow, such as the tree of another path, gets `EACCES`).

  **The process above a converted app** (PANPAK-FORMAT.md §7.9, *Starts that need a hand*). The inner stub does not become the app: it starts it and waits, as the first process
  of the view. It has the Landlock rules and the seccomp filter of the app, so an app that took it over would gain nothing, and it is not dumpable, so the app cannot read its environment, which is the one of
  the session. A process that the app leaves behind, when its command ends well within 20 seconds, keeps the view, its lock and an update that waits for the end of the app only while it has a library of the
  display loaded; the others end after about 10 seconds. That is a rule for the life of the view, not a barrier: an app that wants to stay maps a file with such a name, and has what an app that does not end has. For it
  the process above reads the `maps` and the names of the processes of the view, under the filter of the app.
  Panpak does not start an app again because of how it ended: it may have written or sent something. (After a browser that Panpak closed, "Start without protection" is the choice of the person.) What the
  start script runs in the probe of PANPAK-FORMAT.md §7.5, before a start that has no record, may run twice; there it has no network, socket or bus, but it can write in the private home.

  **Starting inside the view without checking the package twice.** The outer stub verifies the
  package as it always did (signature, pin, stub hash, index, tree), then starts bubblewrap
  with the inner stub (`--panpak-inner <fd>`). The decisions travel in a sealed memfd (no
  write, no resize, no further sealing) that the inner stub reads and closes before it starts
  the app. This is safe because the inner mode only adds restrictions to a process that already
  runs as the user: it applies Landlock and starts the program it is told to start, and the
  same user could start that program directly. Read from the code: the inner mode (`run_inner`) reads
  the sealed memfd and closes it, applies the same Landlock rules as the start without the view
  (`sandbox`, same function), sets the environment and executes the app. It creates no folder and
  writes no file. Its Landlock self-test opens an unnamed temporary file (`O_TMPFILE`) in the tree, which
  must fail and leaves nothing behind. Two differences from the start without the view, both in the job
  the outer stub makes: the runtime folder, a tmpfs of the view's own, is writable, and with X11 the
  Xauthority file is readable. Landlock keeps the existing fallback to the whole `/dev` (with a warning)
  when the kernel refuses the per-node rules; that is the same in both modes. The app cannot use it to escape: it would need to
  run the stub (outside its Landlock rules), and Landlock rules only accumulate. A tampered
  tree between the check and the start is possible with or without the view: the stub does not
  rehash the tree at every start. Checking again inside would cost about as much as the start
  without the view (15 ms, measured) and would prove nothing more.

  **Not available.** `doctor` says why and how to fix it: bubblewrap missing (install the
  `bubblewrap` package), user namespaces off (`user.max_user_namespaces`), AppArmor
  (`kernel.apparmor_restrict_unprivileged_userns=1` needs a profile for `/usr/bin/bwrap`: where the
  system has the profile in `/usr/share/apparmor/extra-profiles/`, or can install it with `apt`, and
  `/etc/apparmor.d/` has no profile with that name, `doctor` and `inspect` give the commands that copy it into `/etc/apparmor.d/` and load it; it applies to every program that
  runs `/usr/bin/bwrap`, as on Ubuntu 26.04, which has it turned on; when the profile is in `/etc/apparmor.d/` and also in
  `/etc/apparmor.d/disable/`, it says that the administrator turned it off; it never says to turn the
  restriction off). An app with `inner_sandbox` (Chromium's own sandbox) needs more on Ubuntu 24.04 and later: the sandbox helper and
  its profiles (`PANPAK-FORMAT.md` §9.10, KL-41), because under that profile for `bwrap` the user namespace is made but its capabilities
  are refused. Without the view the stub starts only a package that starts there (KL-4: converted from an AppImage, after the person
  allowed it), with Landlock and the seccomp filter; it refuses any other one (`PANPAK-E2009`). The result of the
  quick test is kept in `$XDG_RUNTIME_DIR/panpak/view-probe`; only a success is kept. It answers
  only while the inputs that Panpak reads stay the same: the path, inode, times and size of `bwrap`
  (a new version is a new file), the kernel and the boot, `user.max_user_namespaces`,
  `user.max_mnt_namespaces`, `user.max_pid_namespaces`, `kernel.unprivileged_userns_clone`,
  `kernel.apparmor_restrict_unprivileged_userns` and `..._unconfined`, the revision of the loaded
  AppArmor policy (it grows when a profile is loaded, replaced or removed, from any file) and the
  inode and times of `/etc/apparmor.d` (a profile file added or removed), and the security label
  of the process that runs the test (`/proc/self/attr/current` and `/proc/self/attr/apparmor/current`:
  bubblewrap starts with it, and a profile can give user namespaces to a stub at a system path but
  not to the copy in the store, which shares the cache). A change in one of them
  runs the test again at the next start; two programs with different labels replace each other's
  entry, so each of their starts runs the test; reading them costs about 50 microseconds per start
  (measured on a desktop, release build: about 55 microseconds against 5 for the key before them). Not read: SELinux policy and booleans, BPF LSM programs, the AppArmor policy of a
  parent namespace (the revision is the one of the namespace Panpak runs in), and, where
  securityfs is not mounted, the AppArmor policy at all. A change there that stops bubblewrap
  leaves the kept success in place: the start then fails (it does not run the app with less), and
  `install` and `inspect` still show the view until `panpak doctor`, which always runs the test,
  removes the entry. A wrong entry cannot weaken the sandbox (bubblewrap would fail to start the
  app).
- **Socket probe (measurement, off by default).** With `PANPAK_SOCKET_PROBE=<file>` the stub
  stays as a supervisor and logs the `connect`, `sendto`, `sendmsg`, `sendmmsg` and namespace
  calls of an app. It answers CONTINUE every time, so it protects nothing: an app can change what
  it asked for after the supervisor read it. It exists to measure what apps do and to design the
  isolation levels in docs/SOCKET-PROBE.md. A manifest cannot turn it on, and `PANPAK_*` names are
  refused in `launch.env`.
- **`gsettings` is run outside the sandbox.** The stub looks for it only at
  `/usr/bin/gsettings` and `/bin/gsettings`, never in `PATH`, so a program
  placed in a folder of the user's `PATH` is not run by the stub.
- **Network ports**: `network_allow_tcp` and `network_bind_tcp` use the Landlock
  network rules (ABI V4, kernel 6.7 or later). They filter by TCP port, not by
  address: a port opened for `127.0.0.1` is open for any address the app
  uses. UDP is not filtered by Landlock (see below for what the view adds). Checked with Joplin, whose local server on port
  2658 needs both a connect and a bind rule.
- **Dark theme**: the stub reads `gsettings` once at start (at most 200 ms,
  before the sandbox) to set `GTK_THEME`, but for an app that carries libadwaita. The app does not follow a later change. A window of GTK 3 in an app that carries libadwaita too is light on a dark desktop, and so is an app with libadwaita that starts without the isolated view. One that takes
  libadwaita from the system still gets the variable: the index names what the package carries, not what it needs.
  GTK3 apps cannot read dconf with a private config folder; the settings
  portal is planned to replace this.
- **Shared `/tmp`**: visible and writable by all user processes,
  inside and outside the sandbox. Predictable names = race/symlink
  attacks between apps. Use private subdirs or `O_NOFOLLOW|O_EXCL`.
- **TCP networking**: `network = false` (default) denies bind+connect
  (ABI ≥ V4); `network = true` + allowlist opens only the listed ports
  (e2e with local server: default deny, targeted allow, rest denied).
  `network = true` **without ports is the whole network** (as `--share=network`
  in Flatpak): TCP is not filtered, any port of any address, the loopback and the
  local network included, and the start does not need Landlock V4. The permission
  screen says "Can use the network without limits." An app with such a permission can
  send any data it can read to any server, and can reach services that listen on the
  loopback of the host; the answer is to list the ports (the filter then stays), or not
  to give the permission. **The change reaches apps that are already installed:** the stub of
  the installed runtime does the filtering, so an app that was installed with
  `network = true` and no ports (and could use only UDP until now) gets TCP as soon as the runtime
  is updated, with no new question: its signed manifest did not change, and the row the person
  accepted ("Use the network") is the same. An update of the app that goes from listed ports to no
  ports is a new row and is asked about. The listed ports of an app with ports are a real limit only for TCP:
  the screen says it once, in a row under the rows of the ports: other traffic, such as UDP, is not limited.
  Ephemeral ports (`bind` on port 0 + rebind, e.g. the OpenShot
  thumbnail server) canNOT be expressed with discrete allowlists:
  verified with a probe on ABI V8 (bind(0) denied by default and with
  fixed-port allowlists; a port-0 rule only unlocks bind(0), not the
  rebind to the assigned port) → no permission added. Filtering by
  address (loopback only) is not possible: Landlock filters ports, not
  addresses — the warning would stay mandatory even with a permission.
  On ABI < V4 the network is NOT filterable: `network = true` with ports is always
  a hard error (`network = true` without ports has no filter and starts);
  `network = false` is default refusal, bypassable ONLY
  with `--network-unfiltered` from the CLI (never from the manifest),
  which prints a warning at every start. **Landlock never filters UDP,
  in any ABI** (its rules cover TCP bind and connect only). What stops UDP is the isolated view: when
  the manifest asks for no network (`network` not true and no TCP port) the view gets a network
  namespace of its own, with only the loopback interface, so a datagram, a name lookup or any other
  protocol has nowhere to go (tested: `tests/view.py`, a listener on the host receives nothing). The
  resolver socket of systemd is not in the view of such an app, unless its manifest names it in
  `sockets_allow`, so the resolver cannot be used to look names up for it: the view gets only the file
  that `/etc/resolv.conf` leads to, not the folder of systemd-resolved (tested: `tests/view.py`). Before
  this was fixed the whole folder, socket included, was in every view (the same test fails on the code
  before the fix, on Linux 7.0 with Landlock V8: `docs/bench-data/view-mount-points-2026-12-16/resolver/`),
  and below Landlock V9 nothing else kept the socket away (read in the code; no connection was tried). **Without the view the limit is exact:** with `network = false`, Landlock refuses
  TCP `connect` and `bind`, and an app can still send UDP datagrams (to loopback, to the local network
  and to the Internet, DNS included) and use any non-TCP protocol the kernel offers; that is an
  exfiltration channel. An app that asks for network (`network = true` or a port) shares the network
  namespace of the host and has the resolver; UDP is open for it in both cases.
- **The network of `panpak update` and of `panpak install <address>`** (one client): HTTPS only (HTTP only to
  localhost/test with flag, never redirects); max 3 redirects without
  downgrade; timeouts; caps on manifest/index/file before allocating;
  reads limited to `expected+1`; incoherent Content-Range or wrong
  bodies = error; confined staging. Tested against a hostile server
  (loop, slowloris, huge body, 200, lying Content-Range, corrupt/
  truncated chunks). The chunks of an update are asked for by ranges: neighbours with up to 16 KiB between them
  are one request (those bytes are dropped, never used; a chunk is checked by its hash when it is used), at most 4 MiB for each response and at most 6
  requests at once, so a server cannot make the client take more than 6 x 4 MiB in memory, and at most 16 KiB more than asked for each range. A server that answers 429 or 503 is
  waited for as it asks (`Retry-After`, in seconds or as a date, up to 300 s; a longer wait ends the update with the time it asked, and what came is kept), and the rest of
  the download goes one request at a time; a range that is refused six times ends the update. A request that a kept connection lost before any byte of its answer is made once more, on a new connection. Tested with a local server that answers busy (`panpak/src/ranges.rs`).
- **Scope (ABI ≥ V6)**: signals and abstract sockets confined (tested:
  out-of-scope `kill` denied, abstract `connect()` denied). On ABI < V6
  not applicable (kernel too old).
- **Path Unix sockets (ABI ≥ V9, or the isolated view)**: `sockets_allow`
  allowlist. Without V9 and without a usable view, the entry is refused if
  present. Up to and including V8, Landlock does not mediate `connect()` to
  filesystem sockets: only the isolated view hides them.
- **Per-ABI table** (best-effort detected with HardRequirement, never
  silent clamp; kernel 7.0: **V8**, kernel 7.2.7: **V9**):

| ABI | kernel | FS base | Refer | Truncate | Net TCP | Ioctl | sig/abstract scope | Unix path |
|---|---|---|---|---|---|---|---|---|
| V1 | 5.13 | ✓ | — | — | — | — | — | — |
| V2 | 5.19 | ✓ | ✓ | — | — | — | — | — |
| V3 | 6.2 | ✓ | ✓ | ✓ | — | — | — | — |
| V4 | 6.7 | ✓ | ✓ | ✓ | ✓ | — | — | — |
| V5/V6 | 6.10/6.12 | ✓ | ✓ | ✓ | ✓ | ✓ | (V6) ✓ | — |
| V7/V8 | newer | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — |
| V9 | 7.1 | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |

  On ABI < V4 the sandbox starts ONLY with explicit
  `--network-unfiltered` (warning at every start): the network stays
  unfiltered. Without the flag, refusal.
- **The seccomp filter is a deny list.** It refuses the calls of §2.5 and lets everything else through, so a
  call that is not on the list and is dangerous (a new one, or one that nobody listed) stays open; a kernel
  bug in a call that remains is not stopped. The filter removes the large surfaces that exploits start from
  (`io_uring`, `bpf`, `userfaultfd`, user namespaces); it is not a complete system call policy. See KL-10.
- **`/proc`, `/sys`, `/run` readable**: process/host enumeration,
  readable system D-Bus. In the isolated view `/run` is a tmpfs with only the
  resolver folder (for an app without network only the file of `/etc/resolv.conf`), the journal sockets and the allowed sockets, and `/proc` shows
  only the processes of the app. Per-node `/dev` + dri/shm: GPU render nodes
  are shared with the whole desktop (standard for GUI apps).
- **`$HOME` denied writing but readable?** NO: `$HOME` is in no rule
  → default-deny, neither read nor write. But
  `~/.local/share/<id>` is inside `$HOME` and is allowed (a more
  specific rule? Landlock merges per-object: access is allowed if AT
  LEAST one rule covers it — verify: path inside appdata covered by
  an RW rule → ok even if the `$HOME` prefix has no rules. Tested:
  data writes work.) Reading `~/.ssh`, `~/.gnupg`, wallets: DENIED
  (default-deny). Good, but fragile: every new broad RW rule reopens.
- **Local denial of service**: chunks up to 1 MiB, index up to 256
  MiB, manifest 1 MiB (anti-zip-bomb caps); beyond = refusal, not OOM.
- **Initial TOFU**: the first pin is authenticated only if the author
  published a domain file and the client could ask for it (§1.1,
  `PANPAK-FORMAT.md` §3.2.1). Otherwise whoever distributes the first
  package over a hostile channel can pin the wrong key. Mitigation:
  the domain confirmation, or out-of-band comparison of the key (shown whenever the
  domain does not confirm it).

## 4. Known requirements and limits

- **Minimum kernel: 5.13** (Landlock ABI V1). Best-effort detected up
  to V9 (kernel 7.0: V8, kernel 7.2.7: V9). Below 5.13 = hard error, never free run.
- **Alpine/musl**: no host libc → only packages with glibc in the
  bundle (B-world, tested) or static binaries; no `ldconfig`
  (fallback to dir scan). `prefer_host` with included glibc rejected by
  pack.
- **Wayland untested with a dedicated compositor** (only a real GNOME
  session, native backend OK); real GPU OK (renderD128), no explicit
  Vulkan test, non-persistent shader cache (`~/.cache` denied).
- **Clipboard, notifications, portal file/camera**: not mediated
  (they travel via Wayland/D-Bus; which portal interfaces an app reaches is the closed list of `PANPAK-FORMAT.md` §9.5, and the camera
  portal only with `devices = ["camera"]`); file-picker = access to files
  chosen BY THE USER, by design, not sandboxable at this level.
  `panpak open` covers the "open this known file" case (explicit
  per-file grant); the "the app asks the user which file to open/save"
  case stays with the future broker (see PORTAL-DESIGN.md).
- **Printing** (spec §3.1.5, `permissions.printing`, `docs/PRINTING.md`): an app that declares it has a socket at `/run/cups/cups.sock` in its view.
  Behind it is the router of its private bus, which passes to the cupsd of the system only the requests that print, read the printers or read
  the PPD of a printer, writes the headers that cupsd sees itself (never the app's `Authorization`), and answers every refusal before it closes
  the connection. The app never has the socket of cupsd. This is less than Flatpak's `--socket=cups`: on the test systems the default user
  administers CUPS on its socket without a password, and the filter passes no administration request. The attributes of a request are read
  before anything goes up, and a subscription group is refused: with one, cupsd would send notices of the job to an address of the app's
  choice (`rss://` connects to any host), a way to the network for an app that has none. On the socket of cupsd itself, which Flatpak's
  `--socket=cups` gives, this works (tried on Ubuntu 24.04: cupsd's notifier connected to a local listener); through the router it is refused. What the app can still do: print as many pages as
  it wants on any printer that is set up, and read the names, options and states of the printers (the router puts the user's own name in every request: the app cannot give its jobs
  another user's name, KL-46);
  send documents of its choice to the print filters of the system (Ghostscript and others, which run as `lp` outside the sandbox), or raw
  bytes to a printer (`application/vnd.cups-raw`), and fill the spool of cupsd up to its own limits (`MaxRequestSize`, `MaxJobs`). An app of
  Flatpak with `--socket=cups` can do all of this too. A request is read with limits (lines, headers, chunks, 1 MiB of attributes,
  30 seconds without a byte in the middle of a request and 30 seconds for the whole head (request line, headers and attributes), 32 connections, 1 MiB waiting in each direction).
  The router now parses the app's HTTP and IPP for an app with `printing`: a flaw in that part gives the attacker the router and, through the
  stub, connections to cupsd as the user (see KL-31). Limits: KL-44, KL-45.
- **GVfs** (spec §3.1.5, `permissions.gvfs`): an app that declares it can talk to the file services of the system (`org.gtk.vfs.*` on the host session bus) and reach the sockets of `gvfsd`. Through them it can read and
  change any file that the user can, **also outside its sandbox** (a file of a location mounted in the session; for the folder of the installer, KL-33), as an app of Flatpak with `--talk-name=org.gtk.vfs.*` can: GVfs does the work in a process of the session that Landlock does not confine. The permission is
  therefore shown as a high risk, the weight of the whole home folder, with that sentence on the screen of the permissions, and an update that adds it asks again. Without it nothing changes: the names are closed
  as before, and in the view the app gets `GIO_USE_VFS=local` (a speed rule, not a barrier: an app can unset it, and then its GVfs module only meets the closed names). It opens no more than Flatpak does (no owned name; the FUSE tree `$XDG_RUNTIME_DIR/gvfs` is opened for reading and writing, as `--filesystem=xdg-run/gvfs` does). The app then sees the network mounts of the person (`sftp://`, `smb://`, shares and the other mounts that `gvfsd-fuse` shows) also as paths of files, not only through GIO: the file access that the sentence of the permission already names, in a second form, so the weight does not change. **A share that is stuck can stop the app that reads it** (a read of the FUSE tree waits for `gvfsd-fuse`, and `gvfsd-fuse` for the server), and a stuck `gvfsd-fuse` could delay the **start** of an app that has the permission, because bubblewrap makes a `stat` of the mount that waits for the daemon (measured: `stat` and the bind wait and `SIGKILL` does not end them; Flatpak has the same limit). So the runtime reads `/proc/self/mountinfo` to know that the mount is there, never resolves it in the process that starts the app, and tests that it answers with a `stat` in a child process that it waits for at most half a second: a stuck or a dead daemon (its mount is left behind) means the app starts without the tree. What is left: the daemon that stops answering in the few milliseconds between that test and bubblewrap's `stat`, and a mount that is replaced by a link between the reading of `mountinfo` and the bind (only the user's own processes outside the sandbox, or an app that makes gvfsd do it, which already has the weight of the whole home folder, can do that: an app in the view has a runtime folder of its own, the folder is the user's, and Landlock does not allow mounts). One more exception to the rule that a link inside a folder that the app can write is not trusted (the file dialog and the files given at the start): the two folders of GVfs, `$XDG_RUNTIME_DIR/gvfsd` and the FUSE tree, are added to the writable folders after that list is made, so a link that the app puts there is followed if the person chooses it. It stays inside the weight of the permission. What it does not do: it does not give the app the host's mounts without the permission, and a system without GVfs
  gives it nothing.
- **Rollback**: `apps/<id>/previous` + `panpak rollback` (atomic swap).
- **Patches** (spec §4.1): an update can download, for a file whose chunks all changed, a zstd frame that uses the installed file as its dictionary, instead of the chunks.
  The risk is the decompressor: it reads bytes that come from the network, with a second input (the installed file) and a window larger than the one of a chunk. What
  is done about it: there is no list of patches that nobody signed: the hash of each patch is in the *signed index* of the new version, next to the file it rebuilds, so a
  server cannot change, add or swap a patch, only keep it back (and then the client downloads the chunks, as it does for a server that does not answer); the client checks that hash **before**
  it gives a byte of the patch to the decompressor, so only data with a signed hash is decompressed; the file it starts from is the installed file and its hash is signed too (the
  `base` field), so the dictionary is never data of the server; the window is limited to 2^28 (the decoder is told), the output is limited to the size that the index gives for
  the file and a frame that ends before or after it is refused, and the memory is checked first (twice the two files, and a margin), so a patch cannot take more memory than the
  chunks of the same file can; and the rebuilt file is checked chunk by chunk against the index as any file is, so a patch cannot produce a file that the index does not describe.
  What remains: a flaw in the zstd decoder that a *signed* patch could hit; the author signs it, so it is the author (A3 with the key) who could, and the same decoder reads
  every chunk already. The cost is 76 bytes in the index for each file that has a patch, and a second file on the server.
- **Kept versions and the outcome of starts** (spec §6.10): a version that fails to start twice in a row makes the client ask the person whether to go back to the last version
  that worked; it never goes back by itself, because an attacker who can make an app fail (a hostile update that crashes, a file that is damaged) must not be able to choose the version that
  runs. The question names the app and the versions only, so what it says is not data of the app. The notification "the app did not start" is built the same way (the name, and the reason in Panpak's own words: an error code, a crash or a stop, or, for a start that Panpak stopped before the app ran, the first line of Panpak's own error with the paths taken out, only for a plain start (a start with a flag of the stub that starts with `--panpak-`, such as `--panpak-open` with a file, is not told this way, because the error text of such a start can hold words of a file name that the person chose; `PANPAK-E2011`, whose text holds only the name and the id of the app, is told for it too); nothing the app prints; the name is the id of the app when its record does not verify). A word that holds a `/` is replaced by `...`, and the brackets and quotes around it and the punctuation after it stay. The notification has the hint `transient` and one button that opens the log; the button counts only as an `ActionInvoked` from the owner of the name of the service for our number (the same check as the questions); the process that shows it is started by the stub, outside the sandbox. The log (`apps/<id>/last-start.log`, mode 0600, the last 16 KiB of the standard error of the failed start) is written by the stub, not by the app, in a folder that the app cannot write; it can hold personal data (paths, names, parts of documents), so it is readable by the user only and is never sent anywhere by Panpak (a backup tool of the user will copy it, like the rest of the store); it begins with a line of Panpak's, so that its first bytes are not the app's choice (this does not decide the type of the file where `xdg-open` looks at the content: see KL-8), and it is created new, with no link followed; the app cannot read it back (it is outside the view). The standard error is copied at once to where it went; the capture never closes the app. Errors inside the view (Landlock, seccomp, the set-up of bubblewrap) are not reported this way: they end with the status 1 and are told as the app closing right after starting, with the standard error in the log, and counted as a failed start (a limit: the inner part cannot tell the outer one yet why it stopped). The notification that follows "Go back" is plain (no action, sent as "Panpak", so another program of the session can imitate its text but not trigger anything): the name of the app (chosen by its author, sent as the title, which is plain text in the specification, and written in the body with the characters of markup as entities) and the versions, and on a failure the first line of Panpak's own error: the home of the person and the store are taken out by name (also when they hold a space), then every word that holds a `/` (a path, a `file://` address, a relative path) is replaced by `...`, because a path of the store holds the name of the user; without control characters, at most 200 characters of text (counted before the entities); it can hold the id and the version of the signed manifest, never anything that the app prints. A rollback does not go below the floor of the author (§3.1.10), so a version that
  the author withdrew for a serious problem does not come back this way. The outcome of the starts (counters in a file of the store) never leaves the computer. What is not solved: the
  data of the app (its settings) can have been changed by the newer version in a way the older one cannot read; the client says so (the line of `panpak rollback`, the documents) and does not
  try to undo it.
- **A version below the floor of its author (protected mode, spec §3.1.10)**: it is not blocked. The mode is decided by the signed id
  and the pinned key, not by the path of the start (`tests/data_owner.py`). A package file that is run by itself runs the stub that it carries, so one made with an older stub does not know
  the rule. The warning stays after the app is removed, with its data or without them (PANPAK-FORMAT.md §6.11), until the person sets it aside with
  `panpak allow-unsafe-versions`. It runs with **no network but its own loopback**: in
  the isolated view this is the network namespace of an app with no network permission, so no TCP, UDP (DNS and QUIC too), IPv6 or other protocol
  leaves it (tested with datagrams that a socket of the test must not receive); **without the view** the filter of the system calls makes every IPv4 and
  IPv6 socket fail, the loopback of the app included (unit test of the filter; `tests/protected_mode.py` masks the view with a built package, which
  no longer starts there, §7.9, so it no longer runs this end to end). An app that runs without isolation can reach other programs of the computer
  (KL-4), which have the network and run programs: a converted package without the view, and, in the view, an app with a permission of the level Not
  isolated (the whole session bus is one: through it an app can ask the session to start programs, §3; deduced, not measured for protected mode).
  For such an app the texts of protected mode do not say that it is kept off the internet, also next to "The internet
  is off again": they say that protected mode cannot keep the problem away from the files or from the internet. In the view, only an app whose
  permissions are all on a list that keeps it in is told that it runs without internet (no text says anything of the programs that it downloads, which can
  still run, PANPAK-FORMAT.md §3.1.8): the addresses it is opened with, notices of devices, a sandbox of
  its own, and what the mode takes away (the network, the direct start of the programs it writes); that list rests on the code, not on a measure. Where the document
  portal runs, every app has the files chosen in the dialog and the files given at the start, writable and kept, folders too: the same write as a
  folder of the person, so there no app is told that it runs without internet. A runtime folder that is not set or not absolute, and a folder of the
  portal that cannot be looked at, count as the portal; a portal that starts after the check is not seen (`panpak list` run before the portal of the
  session; at a start the stub looks again later, so for a few moments the two can differ). Without the document portal, a file opened with the app
  at its start for writing is given to the app directly, and with `--write-rename` the right to write, create and remove in its folder too (not the
  home or the folders that hold it, nor the folders that Panpak keeps for the apps, nor a place that starts programs that Panpak knows, which is
  not a complete list, KL-14): that start is not told
  that the app runs without internet (`panpak protected-start --with-file`); a file opened for reading only does not change it (the stub, like
  `panpak open`, takes only a regular file for it: the type is checked once at the start, and a swap by a writer of its folder between the check
  and the mount is not covered, as for `sockets_allow` below). One router serves all the copies of an app, and a copy that runs may not be kept in
  (started with such a file, or with the internet back on, which a copy keeps until it ends): while another copy of the app runs, a start is not
  told that the app runs without internet either (the copies also share the private home, `/dev/shm` and the folder of the large temporary
  files). The test is the lock that the copies hold while they run, asked without waiting; one that cannot be looked at counts as a copy, a
  missing lock file as none. A copy counts from when it holds the lock, after its own notice, its questions in a terminal and the update applied
  at the start: two starts close together can both be told that the app runs without internet. A copy that holds no lock in this runtime folder
  is not seen: one started with another `XDG_RUNTIME_DIR` or none, one that runs on after the runtime folder was made again at a new login, and a
  copy started without the view, which holds the lock itself and can let it go (KL-4). A file in the folders that Panpak keeps for the apps,
  the runtime folder of Panpak among them, is refused by `panpak open` and by the stub, and so is a folder for renaming that holds them (§2.6). A notice says the state at the start of its own copy: a copy that was told
  that it runs without internet is not told again when a copy that is not kept in starts after it, so that notice no longer holds, and it can
  reach that copy (deduced, not measured). Every other permission, a new
  one too, counts as a way to programs of the computer that have the network, and the texts say that the app can reach them: X11 (it can type in the
  window of a terminal, KL-1), the file services (GVfs, which open network locations, §4), a local service of `sockets_allow` (the network of that
  service stays, as said below), the services of sound and video and the camera (programs of the computer that the app talks to),
  printing (the print service sends the jobs to the printers of the computer, which may be on the network), the notifications and the tray (the desktop may open an address of the app on a click), the
  media keys, a write to a folder of the person or to a path of the home (the list of the places that start programs is not complete, KL-14), the
  files and folders chosen or given at the start (the same write), a folder given for reading (below Landlock V9 a socket that a program of the host keeps there can be reached), and the permissions whose rule the
  runtime does not give yet (PANPAK-FORMAT.md §3.1.14). Each is deduced, none measured in protected mode; a permission moves to the list that keeps
  the app in only with a measure. Not counted, and not checked: what every app has, for example the print and screen-sharing portals, which are
  meant to ask the person in a dialog of the desktop, the Settings and Inhibit portals, the input methods, the filtered accessibility bus, the
  journal, the display; if one of them is a way out, the text "without internet" holds for no app. A test makes every permission
  of the table have one of the two decisions. With the internet turned back on, no text says that the app runs without it. For an app that does not start on this
  system they say only that the author reported a serious problem. No text says that the files are safe. The direct start of a program file that it wrote is refused, which is not a boundary (PANPAK-FORMAT.md §3.1.8), and,
  in the view and without the whole session bus, it cannot open addresses through `xdg-open` and OpenURI (tested through the filtered bus too), which would otherwise carry data out in the browser of the person (an app with the notifications or the tray can still show an address that the desktop opens on a click, deduced: such an app is not told that it runs without internet); it fails, and the person is told in one line or one notification, so that a link that does nothing is not a mystery. **Without the view the app can run the `xdg-open` of the system itself: the addresses are not stopped there.** What it does **not** take away: the
  sockets the manifest asks for (D-Bus, portals, the display), what the app can already read and write, and the network of a host service that the app
  reaches through such a socket. The floor must have been seen by this machine (an update check, an install, an update that was refused): a machine that never
  saw it runs the version as usual. The person can turn the internet back on for one app; the direct start of the programs it wrote stays refused. Nobody is told to type a
  command: the notification has a button (only when an update is ready), the windows of the system show the permissions and the risk, and a program of the
  terminal asks where it is, once for each fixed version that is ready (after an answer, even a "no", the next starts have one short line until a new version is ready; the record is `apps/<id>/protected-asked`).
- **Keys and succession** (spec §3.2): the root key signs the packages; the recovery key (24 words of BIP-39 on paper, only its commitment in the package, from the first release)
  takes the app back. A chain of at most 8 successions, each signed by the key that was and bound to the app id, moves the pin; a succession of the root cannot change
  the recovery commitment, and one of the recovery key wins over any of the root, so a thief of the signing key can move the pin (he signs what the key is for) but only until
  the author uses the words. No delay is imposed (a clock is something to attack). `pack --recover` asks the words at the terminal without showing them, repeats none in a message, and
  its process leaves no core file and its memory cannot be read by other programs of the person (root can); a program that already records the keyboard or the terminal sees them, a word typed after the command was stopped from outside and continued may be shown, and words written on a command line stay in the history of the shell although Panpak refuses them. The first install has to say whom it trusts (the domain of the author confirms the key, or `--expect-key`, or `--trust-first-key`;
  `--yes` alone is refused unless the domain confirms; a domain that contradicts refuses it, §1.1), a new root is asked of the domain too, and updates are accepted from the author's own source only (`source=author` in `apps/<id>/trust`). Without a valid chain a key change =
  remove and install again.

## 5. Known limitations

One list of what Panpak does not do or does not guarantee today. Each entry says what
the limit is, what it means in practice, and where the detail is. The entries in §3 and
§4 give the reasons; this section is the summary to read before relying on the sandbox.
Status of the project: pre-beta.

**Sockets, buses and the desktop**

- **KL-1 X11 gives no isolation.** With `x11 = true` the app can read the keys and the
  screen of other windows of the same X server and inject input, and read what is copied in any app, Wayland apps too, at any time
  (measured on GNOME, §3). When the system's libxcb or a copy of libxcb in the tree cannot reach the display by the path of its socket
  (libxcb before 1.16, as on Ubuntu 24.04 or in Cura 5.14, or a library that does not hold the sign of §3), the option also turns off the abstract-socket scope, so non-X11 abstract
  sockets are open too, also in the isolated view when the app has the network (as with Flatpak and `--share=network`; the session
  manager refuses it without the cookie, §3). The sign can be missing from a libxcb that reads the path (a compiler that writes the
  comparison inline): then the scope stays off, the side of before. Every converted app has `x11` (PANPAK-FORMAT.md §7.9). In practice: use
  Wayland where possible and do not grant `x11` to an app you do not trust. An author who needs X11 only for old sessions writes
  `x11 = "fallback"`: with Wayland the app gets nothing of X11, and nothing below is printed for it. If the Wayland socket is there but the
  compositor does not answer, the app does not open: otherwise a program that stops the compositor would gain it X11. A start with
  `WAYLAND_DISPLAY` missing or wrong gives X11, as any program of the person outside the view can arrange. `install` and
  every start print a warning, `doctor <app>` says it too, and the explanation of X11 in the window and in `inspect` adds, where the scope is off for the app, that it can also reach some local
  services of the session. See §3 (X11 opt-in) and `PANPAK-FORMAT.md` §3.1.
- **KL-2 Copies of an app without X11 do not see each other's System V IPC.** Each copy has
  its own IPC namespace, so a single-instance guard that uses System V semaphores or
  shared memory does not find the other copy. In practice: such an app may open a second
  window instead of passing the request to the first. Copies share `/tmp` and `/dev/shm`,
  so guards based on files or sockets there work. See §2.3 and `CHANGELOG.md`.
- **KL-3 Landlock 8 and below has no rules for sockets by path.** `connect()` to a Unix
  socket is not mediated before ABI V9 (Linux 7.1). In practice: on these kernels only the
  isolated view keeps the session bus, ssh-agent, gpg-agent and the sockets of container
  managers out of reach, and the view is the only layer (§3, "Layers against local
  sockets"). The V9 rules were checked without the view on Fedora 45, kernel 7.2.15
  (`docs/bench-data/v9-bus-without-view-2026-12-15/`).
- **KL-4 Without bubblewrap only a converted app starts, and it is not isolated.** If bubblewrap is missing, user namespaces are
  off, or AppArmor blocks it (Ubuntu 24.04 as installed, where the bubblewrap profile is off), the view is not used. Then a package that is
  not converted (built, or packed by hand) and an app with `inner_sandbox` do not start (`PANPAK-E2009`), except a converted app that goes on without its own sandbox (`PANPAK-FORMAT.md` §3.1.13). A package converted from an
  AppImage starts, as the AppImage would, only after the person allowed it (a question on the terminal with No as the default, or `panpak
  allow`; `PANPAK-FORMAT.md` §7.9): it is shown at the level Very high risk, the first line says "Off, by your choice", the list of what it cannot do is empty, and
  the technical lines say that the bus and the local sockets are not filtered. `doctor` says why the view is missing, that the local
  sockets are not filtered, and which converted apps are allowed. A converted browser (`inner_sandbox` without a value of `inner_sandbox_else` that lets it go on, §3.1.13) or an app with programs under `/t`
  (`PANPAK-FORMAT.md` §7.4) does not start either, and cannot be allowed. The barrier is the consent, not `[origin]`: `pack` refuses `[origin]`, but a signer with
  a modified tool can write it, and gets the same start without isolation after the same question. What Landlock and the seccomp filter
  still do there is described here as a fact, not as a promise:
  - The files (measured with a converted app on Ubuntu 24.04.5, Landlock V8, and on Fedora 45, Landlock ABI 10:
    `docs/bench-data/noview-converted-2026-12-15/`): a document of the home outside the granted folders could not be read, listed or
    created. The line under the app, "Panpak still limits direct access to your home folder", says only this. A file of a USB disk was
    read on Fedora (`/run/media`) and refused on Ubuntu (`/media`); a file of a network share that GVfs mounts under
    `$XDG_RUNTIME_DIR/gvfs` was read on both; no file could be created in either.
  - The sockets. Below V9 the app reaches the session bus and the agents through their sockets, and through the session bus the user's
    systemd would start a program outside the sandbox (§3). With Landlock V9 the session bus, ssh-agent and the sound server under /run
    were out of reach in the measure (Fedora 45, kernel 7.2.15: `docs/bench-data/v9-bus-without-view-2026-12-15/`), but the shared /tmp
    is not: there the app reaches the X server, which accepts it with the cookie the app can read under /run and sees what is typed in
    X11 windows, an ssh-agent started by hand, and the session manager. With the session manager of Plasma 6.8.2 an app registered a
    command that ran at the next login outside the sandbox (no seccomp filter, no Landlock, the real home), when the person had saved the
    session; taking `SESSION_MANAGER` from its environment did not stop it, as it found the socket and the cookie itself (measured,
    `docs/bench-data/noview-converted-2026-12-15/`; other desktops not measured). /run, readable, also holds the root of the document
    portal (not measured).
  - `/proc`, `/sys` and `/run` are readable (KL-11), `/tmp` is shared with every process of the person (KL-13), and UDP is open (KL-15).
  - A program that the app gets started outside the sandbox, through systemd or through the session manager, runs with no filter at
    all: it can do what any program of the person can, also run any tool that the account of the person may run, such as one that
    makes user namespaces for it.

  So no sentence on what the app cannot do holds without the view, and none is printed. See §3 ("Not available").
- **KL-5 The bus is filtered only in the isolated view, and only with the needed system parts.** The filtered
  session bus (§3, "The filtered session bus") needs the isolated view, a systemd user manager, and
  `xdg-dbus-proxy` 0.1.5 or newer at a fixed path. Without one of them, or with a manifest that lists the
  bus socket in `sockets_allow`, the app is given no bus (or the whole bus, the second case), so notifications, tray icons and the
  appearance portal are missing. Not given is not out of reach: without the isolated view the bus is not filtered, and the technical
  line says "session bus: not filtered (no isolated view)" (only a converted app starts there, KL-4). Below Landlock V9 the app can
  connect to the whole bus by its socket path. On V9 the bus at `$XDG_RUNTIME_DIR/bus` under /run was out of reach in the measure
  (`docs/bench-data/v9-bus-without-view-2026-12-15/`); a session bus started by `dbus-launch` or `dbus-run-session` (dbus 1.15.2 or
  newer, from the NEWS file of dbus) has its socket in the shared /tmp, where the app can reach it (not measured) (KL-3, KL-4, KL-13).
  Since 13p the app also needs the router (a process of the stub itself, no extra package). Not mediated yet: the clipboard (KL-7), global menus. `doctor` says
  which part is missing. See `docs/COMPATIBILITY.md` (D-Bus summary), `PORTAL-DESIGN.md`, `docs/PORTALS-STUDY.md`.
- **KL-31 An app could talk to a native app that has the same D-Bus name (closed in step 13p).** The proxy rules `--own=NAME` and `--talk=NAME` could not
  tell the app's own name from the same name owned outside the sandbox (found with Ghostty: F22 and F23). Since 13p the names of an app are on a bus of its
  own, in a router process shared by the copies of that app, and none is on the host bus: the tests `tests/privbus.py` (A, B, C, F11, F22, F23) and
  `tests/dbus_filter.py` check that. What remains: the router reads the app's bytes and has no privileges (Landlock with no rule, seccomp allow list,
  `RLIMIT_NPROC` 0, fuzzed parser); a flaw in it gives the attacker the router, not the user's session. For an app with `printing`, the
  router also reads the app's requests to CUPS, and the stub gives it a new connection to cupsd for each `PRINT` (with the user's
  credentials on the socket, and no limit on how many): a flaw in the print filter gives the attacker what a program of the user can do with
  cupsd. On the test systems that includes administering CUPS without a password (`docs/PRINTING.md`), and taking every connection of cupsd. The media alias of `permissions.mpris` is the one name
  an app has on the host bus. The design is in `docs/PRIVATE-BUS.md`.
- **KL-6 No keyring.** `org.freedesktop.secrets` is never given to an app, because it would
  expose every password of the user's keyring. In practice: apps that store a password
  there (Bitwarden and Obsidian ask for it in the tests) start without a keyring, and the
  feature that uses it is not available. See `docs/COMPATIBILITY.md` (D-Bus summary).
- **KL-7 The clipboard is not mediated (the file chooser is, since step 11).** The clipboard travels
  over Wayland, which the app can reach: it is not protected. The file chooser of the desktop is given
  through the router and the outer stub (docs/FILE-CHOOSER.md): the app gets the files the user
  chooses as document-portal paths (in a folder that it can write, the path of the host, which it already sees), and the dialog starts
  in the folder that the app asks for only when the user gave the app that folder. Residual: a dialog the user confirms for a
  folder gives the app that folder until the grant is taken back (`panpak remove` does it); an app can
  label a dialog badly, as in Flatpak; the dialog of the desktop stays open when the app closes its
  request. Without the document portal the app keeps its toolkit's own dialog.
  Files dropped on the app (drag and drop) take the same way (docs/FILE-CHOOSER.md §11): the router serves only `RetrieveFiles` of the
  document portal, and the actor gives each file of the drag to the app as the dialog does, for the session. Residual: the portal does not
  tell the actor whether the sender opened the transfer for writing, so the app gets write on every file of a drag that the user can write,
  also when the sender asked for read only. Chromium as a sender does, and so do the apps of KDE Frameworks such as Dolphin
  (`kurlmimedata.cpp`, read, not measured): there Panpak gives more than Flatpak (owner decision of 2026-12-21). GTK opens every transfer
  for writing, and so does Qt from 6.12, on Wayland (read; Qt up to 6.11 starts none itself). The key of a drag is a secret only as long as it travels between the two windows: an app
  that reads it first can take the files (whoever retrieves first gets them, measured on a VM with a sender that uses `autostop`, as GTK does). KDE Frameworks starts a transfer
  without `autostop`: its key gives the files to every app that has it until the drag, or the content of the clipboard, ends (read, not
  measured; the same for Flatpak apps). On Wayland the compositor offers the data of a drag
  to the window under the pointer (the `wl_data_device` protocol; read, not measured). The clipboard is a second way to a key: GTK 4 offers
  a copied file also as a transfer of the portal, and makes a new writable key each time the type is read (`gdk/filetransferportal.c`,
  read, not measured). So when the user copies a file in a GTK 4 file manager, an app that reads the clipboard while it is in front (KL-7
  above: the clipboard is not mediated) can take that file, read and write, without a paste. Flatpak apps can do the same.
  Predictable keys (CVE-2026-55889): before xdg-desktop-portal 1.22.1 (the commit "file-transfer: Use xdp_generate_key to avoid
  stealing of transfers", between the tags 1.22.0 and 1.22.1) the key of a transfer is made of decimal digits from `g_random_int`,
  GLib's Mersenne Twister, which is not a cryptographic generator: from enough of its outputs its state can be rebuilt and the next keys
  guessed (https://github.com/flatpak/xdg-desktop-portal/security/advisories/GHSA-c5cf-79w8-pvfh). At 1.21.1 the key is four outputs printed as two 64-bit numbers, up to 40 digits (read in
  `document-portal/file-transfer.c` at the tag; the length varies, since the numbers have no leading zeros: privbus-G.txt gives the
  length of one key); at 1.18.4 and 1.20.3 it is one 64-bit number (read at the
  tags). The same process makes the identifier of every new document from the same generator (`document-portal.c`, one 32-bit output
  printed in hexadecimal, read at 1.18.4 and 1.21.1; at 1.22.1 a random token). Of the systems Panpak looks at, Ubuntu 24.04 and the systems
  built on it (Linux Mint 22.3, Pop!_OS 24.04, elementary OS 8.1, Zorin OS 18: 1.18.4), Debian 13 (1.20.3) and Ubuntu 26.04 (1.21.1) have
  such a portal; Fedora Kinoite 45, Aurora, Bazzite and Vanilla OS 2 are known only as 1.22, so they may too. These versions come from a
  survey of package lists of 2026-12-20 (not in the repository; some deduced from the base system), not measured on each. Ubuntu 26.04 was
  measured on the maintainer's computer: package 1.21.1+ds-1ubuntu3.1, whose changelog names no fix for it, and keys of decimal digits
  (docs/bench-data/drag-and-drop-2026-12-21/privbus-G.txt). Fedora 45 has 1.22.1 (measured on the VM). What holds for a Panpak app there:
  it reaches the document portal only through the router, which serves `RetrieveFiles` alone, one drag at a time and 20 a minute for each
  copy of the app; the methods that name or add documents (`List`, `Lookup`, `Info`, `GetMountPoint`, `Add`, `AddNamed`, `AddFull`) get
  `ServiceUnknown` from the proxy (measured, privbus-G.txt). It still sees outputs of the generator: the keys of the drags made onto it
  and of files copied while it is in front (above), and the identifier in the path of every document it is given, up to 4096 in one drag,
  one dialog or one start. So collecting outputs is in its reach; whether that is enough to guess another app's key,
  and to win the race for it with 20 tries a minute, is not measured (deduced from the upstream code). A file it takes that way still passes
  the rule of the destination below. A Flatpak app calls the portal directly, with no such limit, and a program of the host can too.
  Links and the rule of the destination: the rule of the dialog for links does not hold for a drag. GTK 4 opens a dragged file following
  its links, so the portal stores the path of the file a link points to, with no link in it. The actor opens that path with no link followed
  at any step: a link found there was put in place after the sender offered the file, and the drag gives nothing (stricter than Flatpak,
  which gives a link to a file of the same folder; read in `file-transfer.c`). It decides from the destination, on the object it has opened:
  for a file or folder that the app does not reach in a folder it can write, a drag gives nothing, and a notification says why, for a place
  of the system (`/proc`, `/sys`, `/dev`, the runtime folder of the user apart from the documents of the portal and the shares below, the
  rest of `/run` apart from removable drives, a folder of sockets in `/tmp`), a hidden name anywhere in the path, the folders where programs
  keep their settings and data (the XDG base folders wherever they are, GnuPG, the password store, `~/.var/app`), the folders of programs that
  the system runs (the folders of the home on `PATH`, `~/bin`, `~/.local/bin`, `~/Applications`) and the launchers directly on the desktop, the
  home folder or a folder that holds it, a whole main folder, a folder that holds a main folder, a folder of programs or a folder of program
  data, and a few folders that hold far more than one task needs, as a whole (`/tmp`, `/etc`, `/usr`, `/var`, `/media`, `/mnt`, the root of a
  share and others: the full list is in PANPAK-FORMAT.md §9.5). The shares of GVfs and kio-fuse of other machines pass, apart from hidden
  names; an sftp share of this machine (its names, loopback addresses and the addresses of its interfaces) is refused with all it holds,
  since GVfs follows links on the other side without showing them; an `admin:` share is refused as part of the system. A document of the portal is judged as its real
  file, which the portal gives in an attribute of the node since xdg-desktop-portal 1.19, and is given read only; the folders of the portal's
  own tree are refused. The rule and the table of the places it covers, with what Flatpak does at each, are in docs/FILE-CHOOSER.md §11.
  Measured before and after a first form of the rule with links the app could have planted, 2026-12-21
  (docs/bench-data/drag-and-drop-2026-12-21/destination-rule.txt). The rows of the table that a lab can make without a share, a drive or a
  real sender are cases of tests/privbus.py G (privbus-G.txt in the same folder); the shares, of this machine too, are covered by unit tests
  of `droprule.rs`, and were tried with the mouse on a VM on 2026-12-22 (docs/bench-data/drag-mouse-vm-2026-12-22/). The portal lists a socket in a folder given through it, but a connection to it is
  refused (measured from the host on both paths of the document, 2026-12-21, socket-through-portal.txt in the same folder).
  Residual, by design: an app that makes a link in a folder it can write, to a single file or an ordinary subfolder that it does not reach,
  gets that file or folder, read and write where the user can write it, for the session, if the user drags the link onto it (seen in a lab
  run before the rule, link-lab.txt in the same folder). Flatpak apps are deduced to get the same through a link (not measured), without the
  rule. A folder that is given brings all it holds, hidden names inside it too (a project's `.git` or `.env`), and with write the app can make
  links in it, which a later drag of them would follow as above. In a folder given from a GVfs share of another machine no later drag is
  needed: GVfs follows links on the other side at once and lets the app make them, so the app may reach all that the remote account reaches
  there, hidden names included; a file given from such a share could be swapped for a link by an app that can already write beside it.
  Measured on a VM on 2026-12-22 (docs/bench-data/drag-mouse-vm-2026-12-22/): a Panpak app and a Flatpak app given the same folder of an sftp
  share of another machine both made links in it and read a hidden file of the remote account through them, and a page in Chromium read it
  after a drag with the mouse. The same for both. An sftp share of `localhost` on a port forwarded to a VM, a container or another machine is refused too, though its files are not of this
  machine (a loss against Flatpak): copy the file to an ordinary folder first, or choose it with the file dialog. The rule goes by path: the same files reached another way are not known as
  such (an SMB or NFS export of the home from this machine, a loopback NFS mount, a bind mount, a hard link, a copy of the home on a drive, a
  name of the network that leads to this machine without being one of the names or addresses that the system itself knows, such as an alias
  or a full name only in the DNS, or an address forwarded to it); hidden
  names stay refused there. `~/.var/app` is refused whole, also its
  visible parts, where Flatpak apps without access to the home keep the user's work: such a file cannot be dragged onto a Panpak app (a loss
  against Flatpak). With a portal older than 1.19 (Ubuntu 24.04 and its family have 1.18.4) a document of the portal is refused, since the
  portal does not say which real file it is: a drag from a Flatpak app that has the file only through the portal (given by the file dialog
  or by Open With) gives nothing there. A Flatpak app that reaches the file with its own permissions gives the real path, which is judged as
  any other file (read in the portal's sources, 1.18.4 to 1.22.1; measured with Loupe and Brave on 1.22.1).
  An app with `x11 = true` could also read the key of a drag between two X11 windows, or one put on the clipboard, and
  so take files that were not meant for it: this is deduced from the X11 rules (any X11 client can read a selection, §3, KL-1), not
  measured.
- **KL-8 Opening addresses is a channel to the user's programs.** An app can make the user's
  browser or mail client open any `http`, `https` or `mailto` address, ten at once for the whole
  app and then one every 6 seconds (§2.3). In practice: it can show a deceptive page; it cannot open files or attach them.
  A browser the app starts by its full path runs inside the sandbox and is usually
  useless. See §2.3 and `PANPAK-FORMAT.md` §9.3.
  The button "Show details" of the notification of a failed start is a second, smaller channel of
  the same kind: after a click of the person, `xdg-open` opens `last-start.log` (or its copy `shown-start.log`, when a later start emptied it), a file whose text
  after Panpak's first line is the app's. On GNOME 51 the type comes from the name of the file
  (`xdg-open` calls `gio open`; `gio info` gives `text/x-log` for text, HTML, PDF and binary
  content; measured on 2026-11-26), so the program does not depend on the content. On a desktop
  where `xdg-open` looks at the content (not measured on KDE or on any other desktop) an app can
  write text that makes its log open in another program of the person, such as a browser or a PDF
  viewer, which then does what it does with that text. The first line of Panpak's does not stop
  that, and protected mode does not cover this click (it limits the address opener, not this
  button). It needs the failed start and the click of the person.

**Processes, files and the system**

- **KL-9 The internal sandbox of Electron and Chromium is not available without `inner_sandbox`.** Chromium needs
  user namespaces or a setuid helper for its own sandbox, and a user namespace cannot be
  nested in the view. In practice: without the key, Electron apps run in Panpak's sandbox only. Most start
  (Jitsi, Obsidian, Zulip and others, see the compatibility table); one that insists on its sandbox
  (balenaEtcher) aborts on its SUID helper. The seccomp filter now refuses `unshare` and `clone` with `CLONE_NEWUSER` too, so no program
  of an app without `inner_sandbox` can make a user namespace, with or without the view (WebKitGTK's own bubblewrap, `flatpak` and
  `bwrap` run by an app fail the same way). See `docs/COMPATIBILITY.md` (Defects).
  The specification now has the permission `inner_sandbox = "chromium"` (`PANPAK-FORMAT.md` §3.1.13 and §9.10, decision 0010): with it
  Chromium keeps its own sandbox in the view, at the costs written in decision 0010, D5 (the app makes its own user, PID and network
  namespaces, uses `chroot`, and writes to `/proc` of the view). In practice: it can administer the network of its own namespace (all of
  `net/sched` and the interface types of the distribution, except raw and packet sockets and the options of netfilter and IPVS at `setsockopt`; on Ubuntu, under `panpak-inner`,
  `net_admin` is refused, KL-41), and the parent of a
  process can write its `/proc/<pid>/mem`. An app that turns its own sandbox off keeps these rights with no question (they are then open for
  nothing; `inspect` says so), except a converted browser, which is closed. The runtime reads from `/proc` whether the sandbox came on, within 20 seconds, and closes the app when it did
  not (fail closed); the person may then start it once without protection, with the filter of an app without the key. That check finds a
  sandbox that did not come on in an honest app; it is not a boundary against a hostile package, which keeps the rights of the key whatever
  the check finds (it writes the arguments that the check reads, adds filters to itself and makes PID namespaces with the shapes), and it
  is made once, at the start. The rights rest on the signed key and the row of `install` alone. For the check the outer stub stays next to
  `bwrap` and reads `stat`, `status` and `cmdline` of the processes of the view, with bounds (4096 processes, 64 KiB of arguments each; more
  is "not on"); `inspect` reads `environ` of the init of each view of the user (1 MiB each), never the browser's, to find the copies. Nothing of it is written, and no file
  is opened through `/proc/<pid>/root`. For an installed conversion without the key `inspect` also searches the code of the app for the signs of §7.9, outside
  the sandbox, as `convert` does: names and lengths from the signed index, files opened through the tree and never out of it, read as bytes in pieces of 1 MiB, at most
  512 MiB in all; there is no time limit, and what it finds only chooses a line of text (test `an_app_converted_before_is_one_that_a_conversion_of_today_would_treat_otherwise`). The limit above
  still holds for a package without the key, and for an app whose sandbox is not one of the profiles (today only `"chromium"`).
  On Ubuntu 24.04 and later (AppArmor restricts user namespaces) the permission also needs the sandbox helper of
  Panpak's system package, or the same files installed from the dialog of the system permission, with an entry for the person in the ACL of its folder and file (`PANPAK-FORMAT.md` §9.10, KL-41, KL-42):
  there the user namespace is made, but AppArmor refuses the capabilities in it. Without the sandbox helper the app does not start, or starts
  without its own sandbox when the person chooses so for that start. The runtime uses the sandbox helper where its files are installed and this
  account has an entry; where they are missing, the dialog of the system permission installs them, from the file that came with the `panpak` in the store (a plain file of root or of this account, not writable by every account; without one the dialog offers no permission). The dialog of Ubuntu 24.04 as shipped,
  where the view itself does not work, is not implemented yet: there this limit holds.
  `convert` gives the key to browsers, to apps with Chromium and its `chrome-sandbox` that do not say what they are, to apps with the web engine of Qt and to the Electron apps whose code shows a use of the sandbox (`PANPAK-FORMAT.md` §7.9). The signs are texts in files that the
  author chooses, so the key goes also to an app that only imitates them, or never uses the code where they are: it then has the rights above for nothing, and the row of `install` says that it has them.
  A converted app that is no browser is never closed because its sandbox did not come on: its pages then have only Panpak's protection, as before the key, and where the runtime knows it at the start (no
  view, no permission of the system, no user namespace) the rights of the key are not given either. A converted browser is closed and the person asked, also when it turned its sandbox off by itself. A browser that does not say so in its
  desktop file is treated as the other apps. A signer with a modified tool can write `[origin]` and leave out the closing: it gets no right that a package without `inner_sandbox`, or an app started with
  `--no-sandbox`, does not have. An update that keeps the key and takes the closing away is asked as a new permission, and so is one that
  takes the key away too: the app itself loses rights, but its pages then have only Panpak's protection. Panpak sees what the package declares, not whether the app turns its own protection off in its code.
  `inspect` looks, in the views of the app that are open and, for an app that asks for full access, among the processes of the session whose program (`/proc/<pid>/exe`) is a file of the app and what their engine started, for the page processes of Chromium and Firefox and says when none, or only some, have a sandbox of their own. It is what the processes show at that
  moment, not a watch: an app can hide them or imitate them, and WebKitGTK is not known to it.
  The libraries of the host that start their own programs in bubblewrap fail for the same reason: the filter of
  Panpak refuses the namespace flags that bubblewrap needs (`clone` and `unshare`, `EPERM`), and a process that Landlock has
  closed could not `mount` or `pivot_root` either (kernel documentation, Landlock), so bubblewrap cannot nest in the view.
  What follows was read in the public sources of those libraries (their development branches, WebKit `main` and gnome-desktop
  `master`, on 2026-11-27; not the versions of a distribution) and was not run for this text: the web processes of WebKitGTK do
  not start in the view (WebKit tests bubblewrap only in a container it recognises, otherwise uses it, and when it fails the
  launch fails), and the thumbnail helpers of gnome-desktop do not run in builds with bubblewrap support (the command is wrapped in
  `bwrap`, with no test and no fallback), so no thumbnail is made. Apps that need these are not supported yet, and
  `docs/COMPATIBILITY.md` says so. glycin is a different case, see KL-32.
- **KL-32 Image decoding by the host's glycin runs without glycin's own sandbox in the view.** glycin (the image loading
  library of GNOME) starts each image loader in bubblewrap. In the view the `clone` with seven namespaces that bubblewrap makes is
  refused with `EPERM`. This was seen on 2026-11-27 on the Fedora VM, once, on one Electron app, under `strace`, **with a test
  build of the filter (not `main`)**; with `main` that app stopped earlier, on the SUID helper of Chromium, so glycin was never
  reached. `main` is expected to refuse the same way, because its filter refuses every namespace flag on `clone` (test
  `namespaces_refused_through_clone_and_unshare`). After the refusal the loader of glycin started directly. What glycin does
  then was read in the published source of two versions, not run: in `glycin` 3.0.1 (`src/util.rs:81-100`, `src/sandbox.rs:627-685`
  for the test of bubblewrap, `src/sandbox.rs:487-507` for the launch) and in `glycin-core` 4.0.5 (`src/util.rs:141-180`,
  `src/sandbox.rs:652-731`, `src/sandbox.rs:521-541`), when its test finds that bubblewrap is blocked glycin goes on without its
  own sandbox, prints a warning on its standard error (not seen in the run above), and starts the loader with a clean
  environment and a signal on the death of its parent, with no memory limit (`set_memory_limit` is called only in the bubblewrap
  path) and no seccomp filter (used only in that path). In `glycin` 2.0.1 (`src/util.rs:41-48`) there is no such test: bubblewrap
  is always used outside Flatpak, so there the loader does not start in the view. No other version was read.
  A loader that is taken over by a hostile image has every right of the app: its private home, the folders, sockets, devices and
  buses the app was given, and the network if the app has it. It does not get more than the app, because the view, Landlock and
  Panpak's filter stay around it. Flatpak gives the loader a sub-sandbox of its own (`flatpak-spawn --sandbox`: read in the source
  of glycin, not checked in Flatpak's), so on this point Panpak is weaker than Flatpak for every app that uses the host's glycin,
  not only for browsers. Not measured yet: the processes of a loader in the view; the statements about glycin and Flatpak come from
  the source of glycin.
- **KL-10 Seccomp is a deny list.** (Except `socket` and `socketpair`: only the families local, IPv4, IPv6 and netlink pass, and of netlink only NETLINK_ROUTE; the rest return `EAFNOSUPPORT` or `EPROTONOSUPPORT`. Without the uevent socket an app does not hear of devices that come and go (a game pad plugged in while the app runs, a camera or a microphone in a call): any category of `permissions.devices` gives it that socket, and nothing else of netlink. An app with `inner_sandbox` (`PANPAK-FORMAT.md` §9.10) owns a network namespace of its own, where it has the capabilities of the network; the filter refuses it raw IPv4 and IPv6 sockets, the packet sockets made from `AF_INET` with `SOCK_PACKET`, and the options of netfilter and IPVS at `setsockopt`, and the rest of the administration of that namespace stays open to it (decision 0010, D5).) System calls that are not on the list of `PANPAK-FORMAT.md` §9.8 stay
  available, and a kernel bug in one of them is not stopped. In particular `memfd_create`, `seccomp` and `landlock_*`
  are open on purpose, and `modify_ldt` (Wine) on x86-64. The view hides other processes with its own PID
  namespace; without the view Yama (ptrace scope 1) and the filter (`ptrace`, `process_vm_*`, `pidfd_getfd` refused)
  keep the app from other processes of the user. A runtime or a manifest cannot turn the filter off.
- **KL-29 The Wayland security context needs the compositor.** GNOME's Mutter does not offer
  `wp_security_context_v1` (checked in its source and on a running session); there the app gets the user's own
  Wayland socket, with the powers of any Wayland client of the session. KWin 6.7 and the wlroots family (Sway, Hyprland,
  labwc, river, niri) offer it. The protocol names the application but the compositor chooses what to refuse.
  `panpak doctor` says which case the session is.
- **KL-40 An app with the camera can feed a virtual camera whose producer detaches** (`PANPAK-FORMAT.md` §3.1.5). The category `camera` gives the V4L2 nodes that only capture video, as each node says at the start of the app. A virtual camera of
  v4l2loopback with `exclusive_caps=1` (the mode of OBS) says "capture only" while its producer is attached, so it is given; the node stays in
  the view for the whole run. If the producer detaches while the app runs, the node shows its output side again, and the app can take it and
  become the source of the camera that other apps (a video call) read. The check at the start cannot see a change after the start. Leaving
  such nodes out would remove the virtual camera from apps that use V4L2 (Chromium), which Flatpak gives them: a Flatpak app with
  `--device=all` (Chrome of Flathub has it) has the same node, in both modes, and every other node of `/dev`. Decision of the maintainer of
  2026-12-09 (decision 0010, Q2). Measured 2026-12-14 on Ubuntu 26.04 with v4l2loopback in the mode of OBS (`exclusive_caps=1`) and ffmpeg as
  the producer (not OBS itself): the app started with the producer attached, the producer was stopped, the node showed its output side, the
  app wrote to it for 20 s, and a reader outside the app got 10 frames that only the app could have written.
- **KL-41 What the sandbox helper gives to the accounts that may run it** (Ubuntu 24.04 and later, with Panpak's system package or the
  permission given from its dialog; `PANPAK-FORMAT.md` §9.10, decision 0010).
  `/usr/libexec/panpak/sandbox-helper` is a file of root in a folder of root (both made with mode 0700), and both have one entry of POSIX
  access control list (ACL) for each account given the permission, with the search or execute right only (`u:<account>:--x`). The person
  who gives the permission gets the entries. An account without an entry (a service account, another person of the machine) can neither
  reach the file nor run it through a descriptor that another account passes to it, and none of what follows is open to it. An account with an entry
  can run it with arguments of its own: not only Panpak, any program of that account. Through it a program gets what bubblewrap
  gives on a system without the AppArmor restriction of user namespaces, with less. bubblewrap itself (profile `panpak-bwrap`) has every
  capability in its user namespace and builds any view that its arguments ask for, overlay mounts included with bubblewrap 0.11 or later
  (`--overlay`). With `--uid 0 --cap-add ALL` its children get every capability, which AppArmor then cuts (measured). Every program that it
  starts runs in `panpak-inner`: only `sys_admin` and `sys_chroot` in a user namespace of its own; no mount, umount or pivot_root
  (AppArmor); none of the eight calls of the new mount API (the filter of the sandbox helper, once it is installed); `no_new_privs` set;
  `sys_ptrace` refused. What stays open is what `sys_admin` or `sys_chroot` in a user
  namespace of its own reaches in the kernel: the paths that check the capability against that namespace (`ns_capable`). Among them, not a
  complete list: new mount, IPC, UTS, PID, network, cgroup and time namespaces; nested user namespaces with their maps; `setns` into the
  namespaces that its own user namespace owns; the host name of its own UTS namespace; `chroot`; the checkpoint and restore powers that fall
  back to `CAP_SYS_ADMIN` in the namespace (`ns_last_pid`, `set_tid` of `clone3`, `map_files`). Only the UTS name and `chroot` were measured.
  `bpf` and `perf` check the capability in the first user namespace (`bpf_capable` and `perfmon_capable` call `capable()`,
  `include/linux/capability.h`) and stay closed. This is the attack surface that Ubuntu's restriction
  removes for programs without a profile. So, on a system with the sandbox helper, that restriction is narrower for every account with an entry: a program
  that wants these rights can have them through it. The administration of a network namespace needs `net_admin`, which `panpak-inner`
  refuses (measured: `ip link add` refused with a DENIED line). Measured on Ubuntu 24.04 and 26.04
  (`docs/bench-data/0010/sandbox-helper-2026-12-10/`). The sandbox helper executes only `/usr/bin/bwrap` (a fixed path), after the checks of §2.7, and is static;
  `LD_PRELOAD` is dropped by the secure `exec` of the change of profile (measured; the other variables that the loader trusts are dropped
  the same way, not measured). Where the restriction does not exist (Debian, Fedora), the sandbox helper gives nothing that unprivileged
  user namespaces do not already give. Panpak's profiles have no `deny mount` rule: with AppArmor parser 4.0.1 (Ubuntu 24.04) such a rule
  lets every mount through; the profiles refuse mounts by having no mount rule (measured, decision 0010).

  **Accepted: a tracer without a profile.** The class: a process without an AppArmor profile that traces the sandbox helper or
  bubblewrap, because it starts them or because it is their ancestor and Yama allows it, can hold a process in the label with the
  capabilities: at the stop after the `exec` of the sandbox helper (`panpak-sandbox-helper`: every capability, `userns`, `mount`, no
  `no_new_privs`, no filter), at the stop after the `exec` of bubblewrap (`panpak-bwrap//&panpak-sandbox-helper`: the same capabilities
  allowed, with `no_new_privs` and the filter, which removes the new mount API and calls of another architecture), or at any time during
  the life of bubblewrap's monitor, which stays in that label for the whole run of the app. On the test VMs
  the shell and `gnome-shell` have no profile. Code run there by the tracer would get a user namespace with every capability
  (and, before the filter, the whole mount API), as on a system without that restriction, for the accounts with an entry.
  - Measured (Ubuntu 24.04 and 26.04, `docs/bench-data/0010/sandbox-helper-2026-12-10/ptrace/`): the two stops. A parent without a profile
    that uses `PTRACE_TRACEME` gets its child stopped after the `exec` in `panpak-sandbox-helper` with `NoNewPrivs` 0 and no filter, and
    stopped again after the `exec` of bubblewrap in `panpak-bwrap//&panpak-sandbox-helper` with the tracer still attached; AppArmor
    refuses neither `exec` (`*-tracer-*.txt`). The ptrace rules of the profiles (of the confined programs, only Panpak's profiles, the app's
    `panpak-inner` included, may trace the sandbox helper and bubblewrap; decision 0010) make AppArmor refuse the `exec` when the tracer has
    a profile ("ptrace prevents transition", `*-control-fix2.txt`), not when it has none. The check read only the state at the stops and
    ran no code in the traced process.
  - Read in the source, not measured (Linux v7.0; bubblewrap 0.9.0 and 0.11.1, the versions of the VMs): AppArmor does not check the change
    of profile at `exec` under a tracer without a profile (`security/apparmor/domain.c:66`, `may_change_ptraced_domain`), and does not check
    the ptrace rules of the traced profile against such a tracer (`security/apparmor/task.c:248`, `profile_tracee_perm`); Yama's scope 1
    lets an ancestor trace (`security/yama/yama_lsm.c`); bubblewrap's monitor makes itself dumpable (`bubblewrap.c`, `drop_privs`:
    `prctl(PR_SET_DUMPABLE, 1)`), and the kernel lets a process of the same user attach to a dumpable process (`kernel/ptrace.c`,
    `__ptrace_may_access`), so an ancestor could attach with `PTRACE_ATTACH` during the life of the monitor; a file that the user can
    read leaves the process dumpable after `exec` (`fs/exec.c`, `would_dump`), and a tracer attached before the `exec` keeps the
    registers even of a process that is not dumpable (`kernel/ptrace.c`: the dumpable check covers memory, not `PTRACE_SETREGSET`).
  - No profile closes it: AppArmor leaves a tracer without a profile unchecked (above), and the first stop comes before any code of the
    sandbox helper runs, so a check made by the sandbox helper itself can be skipped by the tracer. The ACL of the folder and of the file
    closes the case for the accounts without an entry: they cannot run the sandbox helper at all (measured on Ubuntu 26.04 on 2026-12-15: running it,
    listing the folder, making a hard link of it and running a descriptor of it passed by an account with an entry are refused). It does not close it for an account with an entry, whose own programs can
    be the tracer. Accepted by the maintainer on 2026-12-14 (decision 0010), until a question that the maintainer handles outside this
    document is answered; the case is then decided again.
  - With the entry on the folder and on the file, the ACL closes as much as a group (owner root, group `panpak`, mode 0750; the choice of
    2026-12-14), with immediate revocation in addition: the removal of an entry counts at the next start, also for a descriptor kept
    open, while a removed member keeps the group in the sessions already open. The maintainer replaced the group with the ACL on
    2026-12-15 because a new member of a group gets the membership only at a new login (the programs started from the desktop keep the
    groups of the login at boot), while a new entry counts at the next start. An entry on the folder alone would close less: a
    descriptor of the file, opened by an account with an entry and passed to another account, runs with `execveat`, which does not look at
    the folder, and a descriptor kept open runs after the entry is removed; the entry on the file refuses both (all measured on Ubuntu
    26.04, decision 0010). One difference with the group stays: a group is part of the credentials of a process, an entry belongs to the
    account, so a program of the account that has dropped its supplementary groups (a rootless container, for example) could not run the
    sandbox helper under a group and can under the entry. That is a program of the person, a case that stays open under both.

  **Explained: one line of `chrome://sandbox`.** Through the sandbox helper Chrome says "Ptrace Protection with Yama LSM (Non-broker): No";
  the Chrome of Flathub on the same VM says "Yes". Chromium computes that line as "Yama enforcing and the renderers not in a user namespace
  of Chrome's own" and marks the No of its namespace sandbox as a medium state, "that is fine"; through the sandbox helper Chrome uses its
  namespace sandbox, while the Chrome of Flathub uses the layer it reports as "SUID". The view shows `ptrace_scope` 1 to the app, and the
  Broker line is Yes in both (decision 0010, the result table, with the sources). The difference is in Chrome's report; the protection
  between Chrome's pages was not measured in either. Inside a user namespace Yama's scope 1 gives way to `CAP_SYS_PTRACE` of that namespace
  (`security/yama/yama_lsm.c`), which `panpak-inner` refuses (measured, above). Whether the line stays among the points worse than Flatpak
  is the maintainer's choice.
- **KL-42 The `pkexec` fallback installs files that come from the user's account** (`PANPAK-FORMAT.md`
  §9.10). Without Panpak's system package, the dialog of the system permission installs the sandbox helper (to `/usr/libexec/panpak/`;
  the folder and the file get an entry for the person, with `setfacl`) and its profile file (to `/etc/apparmor.d/`, loaded with `apparmor_parser`) after one password; on Ubuntu 24.04 as shipped it also turns
  on the profile for `/usr/bin/bwrap`, a file of the system (`/usr/share/apparmor/extra-profiles/`, package `apparmor-profiles`; not implemented yet). The step that runs as root runs no
  program of Panpak, only programs of the system; one password covers its steps because `pkexec` runs one program, `/bin/sh`, with a
  script of fixed text (`panpak/src/helper_install.rs`), and the account that gets the entry is the one that `pkexec` names in `PKEXEC_UID`. The two files of Panpak come from the user's store, and whatever the root step checks them against comes from the user's
  account too: another program of the user could change them before the password. A changed profile file could define or replace any
  profile by name, Ubuntu's own included, and attach it to any path, and it stays across reboots; a changed sandbox helper would give every
  account with an entry the profile with every capability and no filter. A check of a hash only finds a damaged file. The root step MUST
  refuse links and files that are not regular, and check the files after it has copied them to a place that only root can write. It does
  both by reading the two files from its standard input into a folder made with `mktemp -d`: it never opens a path of the user's account. This is
  accepted: a hostile program that runs as the user can already ask
  for the password with a fake window, so the fallback gives it nothing new. Where the sandbox helper and its profile file are already there (the system package, or an earlier
  "Allow"), the root step only gives the entry and loads the profiles from the file that is there, and the files of the user's account are
  not used. The system package does not have this limit (the files come
  from the package manager), and it stays the recommended way. Decision of the maintainer of 2026-12-10 (decision 0010).
- **KL-30 `audio` includes the microphone.** The PulseAudio socket gives an app both playback and capture, and the recording
  of what other apps play (the monitors of the outputs): the protocol does not split them for a client that connects to the socket, and a
  split would need rules in the user's own configuration. The permission text of `install` says so. The `pulseaudio` socket of Flatpak
  gives the same.
  Until 2026-12 `audio` also gave the native socket of PipeWire. PipeWire gives a client that is not a Flatpak the access "default", which
  WirePlumber maps to every permission (read in their source, PipeWire 1.2.7 and WirePlumber 0.5.6), and that socket showed the cameras of
  the session to an app with `audio` and without the category `camera` (measured 2026-12-14 on Ubuntu 26.04, PipeWire 1.6.2, WirePlumber
  0.5.13: the camera node `Video/Source`, permissions `rwxm`, frames read with GStreamer `pipewiresrc`). Now `audio` gives only the
  PulseAudio socket, and pipewire-pulse makes no object for a video node (read in its source, `module-protocol-pulse/manager.c`), so it
  shows no camera. The native socket is a permission of its own, at the level High risk, named in `sockets_allow` (PANPAK-FORMAT.md §9.2):
  an app with it still sees every node of the session, the cameras and the streams of screen sharing included, without the portal, and its
  row says so. Measured 2026-12-14 on the same machine, by listing the objects only (no stream was read): an app with `audio` alone has no
  PipeWire socket, its pulse lists name no video node (the word appears only in the properties of clients), and it plays and records from
  the microphone; an app with the PipeWire row
  lists the camera node and, while a screen cast of GNOME runs, its stream (`Stream/Output/Video`, `gnome-shell`), both with permissions
  `rwxm`. An entry of `sockets_allow` counts only when it is a socket itself (not a folder, a link or a file, PANPAK-FORMAT.md §9.2); before
  2026-12 an entry that named a folder, such as the runtime folder, opened every socket under it, PipeWire's among them, while `install`
  showed one local service. Links in earlier parts of an entry are followed, so the rows go by the file name of the socket (`bus`,
  `pipewire-*`, `native`); another socket reached that way through a folder the app can write is shown as a local service with the path
  the manifest gives. A link swapped in at the end of an entry between the check and the mount of bubblewrap, by another running copy of the
  same app that can write that folder, is not covered: bubblewrap follows it, and in the view Landlock is applied after the mount, on the
  socket it then finds. Without the view and below Landlock V9 path sockets
  are not blocked at all (KL-4), so there the split does not hold.
  The PulseAudio socket also lets a client load modules into pipewire-pulse, which runs outside the sandbox: `do_load_module` and
  `do_unload_module` (`module-protocol-pulse/pulse-server.c` on PipeWire master 7c402ab) check only the global setting
  `pulse.allow-module-loading`, which is on unless the configuration turns it off (the shipped `pipewire-pulse.conf` shows
  `#pulse.allow-module-loading = true`), and not the access of the client: a Flatpak client is marked `flatpak`, but loading a module does
  not look at it (read in the source; no module was loaded in any test). This is public as CVE-2026-5674 (Red Hat: CVSS 8.8): an app in a
  sandbox, a Flatpak among them, loads a library through the pulse layer and runs code outside the sandbox. From PipeWire 1.6.3 the LADSPA
  modules open only libraries under the LADSPA search path (commit 6bc07dfe0e, "only dlopen from the defined search paths"); 1.6.6 relaxes
  that for filter-chain and keeps it for the LADSPA modules of the pulse layer and the filter graphs of audioconvert (aae60d8db). No
  advisory names the fixed version: that this change closes the route of the CVE comes from reading the code. In 1.6.2 (read) they open a
  library at any absolute path, so a package without such a change leaves the route open; the CVE tracker of Ubuntu lists 26.04 (PipeWire
  1.6.2) and 24.04 as vulnerable (read 2026-12-18). While module loading is on, the other modules that take values from the client stay
  loadable on master (7c402ab; no version read limits them), among them a FIFO at a path the client chooses (`module-pipe-sink`,
  `module-pipe-source`), a TCP listener (`module-native-protocol-tcp`) and a tunnel to a server it names (`module-tunnel-sink`,
  `module-tunnel-source`). The `pulseaudio` socket of Flatpak gives the same module loading: Panpak is on par with it. The remedy is on
  the host, `pulse.allow-module-loading = false` in the configuration of pipewire-pulse, and it also stops the programs of the host that
  load modules (`pactl load-module` and the audio tools that use it). Without the view and below Landlock V9 any app reaches the socket of
  the session, not only one with `audio` (KL-4).

  Measured 2026-12-20 on Fedora Silverblue 45 (PipeWire 1.6.11, WirePlumber 0.5.19), with the socket of the session: an app with `audio`
  and without the network could not connect to a TCP port of the machine itself, but loading `module-tunnel-sink` with that address made
  pipewire-pulse, outside the sandbox, open the connection and send data to it. A Flatpak app with the `pulseaudio` socket and
  `--unshare=network` did the same. The same app with `audio` changed the volume of another program's stream, moved it to another output,
  changed the default output and the volume of an output; the Flatpak app was refused all four ("Access denied"), because pipewire-pulse
  marks it as a Flatpak and WirePlumber gives it only read access to the objects of others (read in their source). Panpak's clients had
  no such mark.

  Since 2026-12 an app with `audio` in the view gets the sound server of Panpak instead of the socket of the session (PANPAK-FORMAT.md
  §9.2): a second pipewire-pulse for the session, started by the runtime as a transient service of the user's systemd. Its configuration
  is the one of the user's pipewire-pulse as `pw-config` merges it (the shipped file and the folders `pipewire-pulse.conf.d`), so the
  quantum, the latency and the rules for the apps are the same, with only what keeps its clients apart changed: one socket whose clients
  have the access `restricted`, no name on the bus, and `pulse.allow-module-loading = false`, set last so that a file of the user cannot
  change them (in `pulse.properties`, in a last rule whose match holds whatever the configuration sets, and at the end of `vm.overrides`,
  which a server on a virtual machine applies after the rules). Below PipeWire 1.6.12 pipewire-pulse takes `pipewire.client.access` from the properties that a client sends (the filter came
  with 1.6.12, commit 77dd1f0888f1 on the 1.6 branch), and WirePlumber gives the client the access it names: measured 2026-12-20 on
  Silverblue 45 (PipeWire 1.6.11) with an earlier build of the server, an app that sent `default` or `unrestricted` itself changed the
  volume of another program's stream, the default output and the volume of an output, all refused without it (loading a module stayed
  refused). The runtime adds a last rule of `pulse.rules`, which pipewire-pulse applies after the client's properties and before it
  connects the client to PipeWire, that sets `restricted` again for every client; PipeWire then refuses a later change of that property. `pulse.cmd`, `context.exec` and the modules beyond the six of the shipped file are left out: they run in the server of the
  session. Nothing is written in the configuration of PipeWire or of the user. Measured 2026-12-20 with a configuration made that way by
  hand from the output of `pw-config`, on Fedora Silverblue 45 (PipeWire 1.6.11, WirePlumber 0.5.19), Ubuntu 24.04 (PipeWire 1.0.5,
  WirePlumber 0.4.17) and Ubuntu 26.04 (PipeWire 1.6.2, WirePlumber 0.5.13): the same stream had the same quantum, latency and buffer
  sizes on the socket of the session and on that server, at the default latency and at 20 ms, and the server used as much CPU time as the
  server of the session for it; changing the volume of another program was refused on all three; loading a module was refused on 1.6.11
  and 1.6.2 and accepted on 1.0.5, which has no setting for module loading (it came with 1.1.81). With a file of the user that set the
  address, module loading, the name on the bus, `vm.overrides`, a rule, a `pulse.cmd` and a `context.exec`, the server had only its own
  socket and none of the user's, ran neither command, and kept the refusals, while a quantum that the file set was kept, as the server of
  the session keeps it. Measured again on 2026-12-20 on an earlier commit of this change (dc714391) on Silverblue 45 and Ubuntu 24.04,
  where the first app with audio starts the server: the refusals and the file of the user gave the same results, the stream had the same quantum as on
  the socket of the session (8192/44100, and 941/44100 at 20 ms), and one stream through the server of Panpak, with another program
  playing on the socket of the session, cost 0.23% (Silverblue) and 0.40% (Ubuntu 24.04) of one core more than both streams on the
  socket of the session. An app with audio took 52 to 74 ms to start when the server had to start too (72 to 98 ms on Ubuntu 24.04),
  against 24 to 48 ms when the server was already running; since 2027-01 the start does not wait for it.

  **The filter where PipeWire cannot turn module loading off.** Below 1.1.81, or when the version cannot be read (a server that is not
  ready when the view is prepared, with any PipeWire), each copy of an app with `audio` has a process of the runtime
  between it and the server of Panpak (`panpak_core::pulsefilter`, `soundfilter.rs` of the stub). The app sees a folder with the socket of
  that process; the socket of the server is not in its view. In what the app sends the process reads the head of each packet (20 bytes)
  and, in a command, the type and the number that follow (5 bytes). It changes `LOAD_MODULE` and `UNLOAD_MODULE` into `TIMEOUT`, a number
  for which pipewire-pulse has nothing to run, so the server itself answers "not supported" and the connection goes on; a command that has
  no number in that place ends the connection. Everything else passes unread, and so does everything that the server says. The
  functions of pipewire-pulse that this relies on are the same in 0.3.70 to 0.3.85 and 1.0.0 to 1.0.9 (read in the source of each). The
  process has no rights: Landlock with no rule, a short list of system calls, no way to open a file or make a connection (the stub makes
  them and hands them over). It takes 64 connections and holds at most 128 KiB for each. Descriptors and credentials that the app sends
  stop there. The server sees the stub as its client, and its clients have the access `restricted` by its configuration, as before. When
  the process does not start or ends, the app has no sound, its page says so, and it never gets the socket of the server or of the
  session. Whether the filter is needed comes from the libpipewire that the process behind the socket has loaded, read at each start of an
  app with `audio` (one connection and one file of `/proc`);
  when it cannot be read, the filter is there. What this layer does not do: it does not look at the other commands, and a process of it
  that the app took over could send any command on the connections of that app.
  Measured 2026-12-24 on Ubuntu 24.04 (PipeWire 1.0.5) with an app in the view: of 12 modules of the distribution 9 loaded without the
  filter and none with it; a question to the server and its answer took 49 to 50 us instead of 33 to 41 (medians of 5000, three rounds),
  the time from a write in the app to the sound at the output, with a buffer of 20 ms, was 61.6 to 62.3 ms and 61.5 to 61.6 without
  (medians of 100, three rounds), the process used 0.2 to 0.7% of one core with one stream of `pacat`, and 3.0 MB. Chrome (started with
  `--no-sandbox`), Firefox and VLC played, the browsers with the microphone, without interruptions; so did a Chromium converted from its
  AppImage, with its own sandbox on. On Ubuntu 26.04 (PipeWire 1.6.2) no filter runs when the server was there at the start, and the server
  refuses the modules by its own setting; a filter that is there because the server was still starting changes nothing of that.

  What stays:
  - below PipeWire 1.1.81 (Ubuntu 24.04 has 1.0.5) the server of Panpak still takes the commands that load and unload a module, from any
    client: there only the filter above keeps them from the apps. An app that was open when Panpak was updated has no filter until it
    is opened again. Modules that an app loaded before the update stay until the server stops (`systemctl --user stop
    panpak-sound.service`, or a new login), and what they opened stays with them: a TCP listener of `module-native-protocol-tcp` with
    `auth-anonymous` gives its clients the access `unrestricted` (read in 1.0.5), without the filter, to any app with the network. A server
    that systemd starts again with an older PipeWire, after a downgrade in the same session, has no filter for the apps already open. With
    PulseAudio, when there is no user systemd (no
    `$XDG_RUNTIME_DIR/systemd/private`, and nobody with the name of systemd on the bus, if there is one), or when `pw-config` is not installed, the app has the socket of
    the session. `pw-config` came with PipeWire 0.3.70; Debian, Ubuntu, Arch and openSUSE install it with PipeWire, Fedora ships it in
    `pipewire-utils`, which `pipewire-pulseaudio` does not pull in, but Fedora Workstation, Silverblue and Kinoite 45, Bluefin, Aurora
    and Bazzite have it in their images (read in the comps file of Fedora 45 and in the images, and seen on Silverblue 45 and Bluefin,
    2026-12-20);
  - a start whose server is not ready, or whose user systemd does not answer, never gets the socket of the session: the app has the filter, where what it asks waits for the server
    for 0.9 seconds at most and is then closed (PANPAK-FORMAT.md §9.2). The connections are held by the process of that copy, 64 at most, so an app that opens many stops only itself. An app
    can have the server of Panpak started again by asking: systemd starts the service again at most five times in a minute after a failure, and the runtime makes a new one at most once a minute, for all
    the apps together, so an app that makes the server crash has no more tries than that. The server is the same one for every app, and nothing of its start comes from the app. So after
    repeated failures every app can be without sound for a minute or more. While any copy is without sound a process of the runtime keeps trying, in the systemd unit of the app that had it started; it
    stays there for about half a minute, and the try that is going on, after the last such copy is closed;
  - a copy that started with a recent PipeWire and the server already there has no filter: when the server stops, the app finds no sound until a start of an app brings the server back;
  - an app that keeps its connection open does not always find the server again after a crash: Chromium did not, and it did not with the
    server of the session either (measured 2026-12-20); an app that connects again does;
  - the clients of the server of Panpak can end the streams of other programs and disconnect them from the sound server, as a Flatpak
    app can: WirePlumber gives `restricted`, like `flatpak`, read and execute access to the objects of other clients (read in its source,
    0.5.12), and pipewire-pulse turns the commands that end a stream or a client into a removal of the object without checking whose it
    is (read in pulse-server.c, 1.6.11), which PipeWire allows with that access (impl-core.c). Measured 2026-12-20 on Silverblue 45
    (PipeWire 1.6.11, WirePlumber 0.5.19) and Ubuntu 24.04 (PipeWire 1.0.5, WirePlumber 0.4.17) on commit 56ade91c of this change: an
    app ended the stream of a program on the socket of the session, disconnected that program (which ended), and ended the stream of
    another app with `audio`. The server of Panpak is shared
    by the apps with `audio`, so this holds between them too. Panpak does not change the configuration of WirePlumber;
  - recording from the microphone and from what other apps play is unchanged (the row of `audio` says so), and the server of Panpak runs
    the same code as the server of the session, with the protections of systemd that the unit of PipeWire sets (PANPAK-FORMAT.md §9.2),
    with the values of the user's `pipewire-pulse.service` where it sets them (a list of allowed system calls there replaces the one of
    PipeWire's unit); other protections that a distribution adds to that unit are not copied. A fault in it is the same surface as
    before, within those protections.

  The explanation of `audio` that `inspect` shows follows what the app gets there (`install` shows the rows without their explanations): with the socket of the session it says
  that the app can also change the volume and the output of other apps and make the sound system add components that run outside the
  protection of Panpak and use the network for it; with the server of Panpak, that it can stop the sound of other apps. The list of what an app cannot do never says "It cannot control your other apps or the services of your
  desktop." for an app with `audio`, and is there only where the app gets the server of Panpak (elsewhere the app is "Limited", §2.2): pipewire-pulse,
  `pw-config`, and the bus of the user's systemd, seen when `install` or `inspect` runs (while the server is not ready the app waits for it a moment, as above). `panpak doctor` names the sound server of the
  session (a process `pipewire-pulse` or `pulseaudio` of the user in its own mount namespace, so not one in the view, or `pipewire-pulse.socket` listening in the user's systemd, which it
  asks without starting anything): an OK line where the apps have the server of Panpak; a NOTE where the apps have the socket of the session (PulseAudio, no user
  systemd, no `pw-config`, with the packages that hold it, no `pipewire` among the programs of the system), and for each app that is
  open and asked for sound without getting it, with the reason. Doctor does not
  read the configuration of the server of the session. Where module loading stays open and PipeWire is below 1.6.3 it adds that the
  LADSPA route may be open, since a fix carried by a distribution cannot be seen from the version, which comes from the libpipewire loaded
  by any PipeWire process of the user. When none of these is there, doctor says nothing about the sound server.

  To turn module loading off on the host, for pipewire-pulse a drop-in file such as
  `~/.config/pipewire/pipewire-pulse.conf.d/no-module-loading.conf` (or the same name under `/etc/pipewire/pipewire-pulse.conf.d/` for
  every user) holds the option inside `pulse.properties`:

  ```
  pulse.properties = {
      pulse.allow-module-loading = false
  }
  ```

  For PulseAudio, the `daemon.conf` that it reads (usually `~/.config/pulse/daemon.conf` when it exists, else `/etc/pulse/daemon.conf`)
  holds:

  ```
  allow-module-loading = no
  ```

  The server reads its configuration when it starts: `systemctl --user restart pipewire-pulse` (or `pulseaudio`), or a new login.
- **KL-11 `/proc`, `/sys` and `/run` are readable without the view.** The app can list
  processes and read the system bus socket directory. Without the view `/run` is readable: the cookies of the X server and of the session
  manager in `$XDG_RUNTIME_DIR` (both were read in the measures of KL-4), the GVfs mounts (a file of a share was read, KL-4) and the root
  of the document portal (not measured). With the view `/proc` shows only the
  app, and `/run` holds only the allowed sockets. In the view `/proc/sys` is also a
  read-only mount of its own, for every app: the sysctl files of the network namespace of
  the view cannot be written (a write gives `EROFS`; before this, `ip_forward` of a network
  namespace that the app made for itself was writable by a process that is the administrator
  of that namespace, as seen on a test build), and the app cannot remount it, because
  Landlock and the seccomp filter refuse `mount`. Render nodes of the GPU are shared with
  the whole desktop. See §3.
- **KL-12 Stale lock files in formats Panpak does not recognise.** After a kill or a crash
  the runtime removes the lock files it recognises by content (Chromium, Qt `QLockFile`,
  Firefox style). Any other format stays. In practice: an app with its own lock format may
  refuse to start after a crash; `panpak data unlock <id>` removes the recognised ones, and
  `panpak data clear <id>` removes all data. See §3 ("Stale lock files") and
  `PANPAK-FORMAT.md` §9.4.
- **KL-13 Shared `/tmp`.** Without the view, `/tmp` is the machine's `/tmp`: visible and
  writable by every process of the user, with the usual race and link attacks on
  predictable names. On Landlock V9 the sockets in it can be reached (measured: the X server and the session manager). In the view it is
  shared among the copies of the same app: a folder of the system's `/dev/shm` (`panpak-<uid>-tmp/<id>`, private to the person), so
  their single-instance pipes and sockets meet, as they do without the view; the last copy to end empties it. No other app in the view
  sees it: an app in the view reaches neither the `/tmp` nor the `/dev/shm` of another app (each is a folder of its own, and the view of
  an app shows only its own). The programs of the person outside the sandbox can write the system's `/dev/shm`, and the path is known: they
  can connect to the single-instance sockets of an app in the view, or put their own there, and they reach the `/dev/shm` of the apps in
  the view the same way. An app that is not isolated (a converted app without the view that the person allowed, or an app with a
  permission of the level Very high risk, KL-4) is such a program. The sandbox keeps the computer safe from the app, not the app from
  the person's own programs: "not isolated" means as a program installed normally, and Flatpak is the same (its `/tmp` of an app is a
  folder of the host that the person's programs can write). It is memory without a cap of its own, as the `/dev/shm` of the app
  already was: an app can fill the system's `/dev/shm` (half of the memory by default), and what a copy that was killed left stays in
  memory until the next start of the app, its removal or a restart. A copy can change what is in the folder while another starts, so
  the view makes only one mount point in it: bubblewrap makes the folder `.X11-unix` there at every start and mounts a small tmpfs of
  that copy on it before the app runs; in the view the app can neither remove that folder nor move it away (`EBUSY`, tested in
  `tests/view.py`). A program outside the sandbox can (see above), and so it can put a link at that name before the next start. A view
  that mounts anything else below `/tmp` (a socket of `sockets_allow`, a granted folder, a file opened for writing with `panpak open`
  there), or at a place that the host reaches through a link that leads into `/tmp` (the walk of §2.6, outside the home and the runtime
  folder), keeps a `/tmp` of its own. The client empties the folder through descriptors without following links; what it cannot remove (for
  example a tree deeper than 512 levels) is moved aside as `.left-<pid>-<name>` and never used again as `/tmp`, `/dev/shm` or `/var/tmp`;
  a later start tries again. In the system's `/dev/shm` `panpak remove` tries again too, and what still cannot be removed stays until a
  restart. The folder of the large temporary files is `~/.cache/panpak/.tmp/<id>`, outside the cache of the app and in no view: what is moved
  aside from it stays in that folder (`.left-<pid>-<id>`), where no copy of the app sees it; a later start, the end of the last copy and `panpak
  remove` try again, and a tree deeper than 512 levels stays until the person removes it (`panpak remove` reports it, `PANPAK-E2003`). After a partial
  removal, when four such folders are already aside for that folder, the start uses folders of its own; a copy of an installed app that was alone then keeps
  the lock of the app exclusive until it ends, so the next starts of the app wait for it and give up after 10 seconds with `PANPAK-E2012`, told
  in a notification (a running copy can cause this for its own app only; another program of the person, outside the sandbox, can hold the lock
  file of an app in the runtime folder too, which stops its starts the same way). When the folder in the system's `/dev/shm` cannot be used, `/tmp` is a tmpfs of the copy with a cap of 256 MiB;
  when the whole preparation fails, `/var/tmp` is one too. The folder of the large temporary files is checked through descriptors and then
  bound at `/var/tmp` by its path. Before the mount points of the view moved out of the trees that the app writes (§2.6), it was in the cache of the
  app, and a running copy that put a link in its place made some of the later starts mount the folder that the link led to (measured before that
  change, with bubblewrap 0.9.0 and 0.13.1: `docs/bench-data/view-mount-points-2026-12-16/`). It is now in `~/.cache/panpak/.tmp`, which no view
  shows, so no copy of the app can put a link there (deduced from the mounts of the view; the window was not measured again). See §3.
- **KL-14 `rw` home paths are open to the whole user session.** An `rw` path from
  `home_paths` or `xdg_dirs` is readable and writable by the app and by every other process
  of the user. The list of refused places is incomplete by nature. `install` lists the access (Attention for a folder, High risk for the whole
  home and for places with passwords, keys or startup files), and the first line says "Limited" when the app
  can write in the whole home, in a place that starts programs, or in a hidden place that Panpak does not know. Another visible folder of the home that
  holds programs (one with a name of its own, or the desktop folder in another language) is not known as such, and the line stays "On". See §2.2.

**Network**

- **KL-15 Landlock never filters UDP.** Landlock filters TCP `bind` and `connect` only. In the
  isolated view an app that asks for no network has a network namespace of its own with only the
  loopback interface, so UDP, DNS and every other protocol are cut. Without the view (KL-4), with
  `network = false` the app cannot connect by TCP but can still send UDP datagrams to loopback, the
  local network and the Internet, DNS included, and use any other non-TCP protocol: a way to send data
  out. An app that asks for network has UDP in both cases. See §3 ("TCP networking").
- **KL-16 Ports, not addresses; no ephemeral ports.** A rule for a port opens it for every
  address, and a rule cannot express `bind` on port 0 followed by a connect to the
  assigned port. In practice: apps that use a random local port (OpenShot thumbnails) do
  not work with a network allowlist. On kernels below V4 the network cannot be filtered
  at all: an app with no network is refused unless `--network-unfiltered`, an app with ports is refused
  even with it, and an app with `network = true` and no ports starts, because it asks for no filter. See §3.

**Trust and the store**

- **KL-17 The first key is pinned without proof, unless the author's domain confirms it.**
  Trust on first use has no proof of identity in the package. Where the author
  names a domain and publishes `https://<domain>/.well-known/panpak.toml`, the client asks for it before
  the first pin and at every succession, and a domain that contradicts stops the install
  (§1.1, `PANPAK-FORMAT.md` §3.2.1). What stays open: an author with no file, an offline
  machine or one with the check turned off (the key is then the only proof, and it is
  shown); a look-alike domain (the package names its own); a domain whose web server is
  taken over, which confirms the thief's key as it would the author's; and a person who
  does not read the domain. The request tells the server of the domain that an address
  installs one of its apps (said once, before the first request). In practice: install
  from the address of the author, read the domain that is shown on a line of its own (in the `xn--` form if it is not plain ASCII), and compare
  the key with one published elsewhere when it is not confirmed.
- **KL-18 The local store is trusted.** The store is under the user's account, and a
  process of the same user outside the sandbox is out of the model. The tree is checked
  when it is built and not rehashed at every start, so a change between the check and the
  start is possible. So is the file that says whose the data of an app are (`userdata/.owners`, PANPAK-FORMAT.md §6.11):
  its hash finds damage, not a change made on purpose. See §1 and §3.
- **KL-19 The theme is read outside the sandbox.** At start the stub runs `gsettings`
  (found only at `/usr/bin` or `/bin`, at most 200 ms) to set the dark theme. In practice:
  the app does not follow a later change of theme. See §3.
- **KL-20 The socket probe protects nothing.** `PANPAK_SOCKET_PROBE` is a measurement mode,
  off by default, that logs the calls of an app. See §3 and `docs/SOCKET-PROBE.md`. It runs the app
  without the view, so a package with programs that find their loader at `/t` (PANPAK-FORMAT.md §7.4), and an app with `inner_sandbox` that does not go on without it (§3.1.13),
  are refused under it (`PANPAK-E2009`) and cannot be probed. On a system where the view works, it also runs a package that is not converted
  outside the view, with Landlock and the seccomp filter and without the question of the consent: the exception to the rule of
  PANPAK-FORMAT.md §9.2, layer 3, for a mode that the person turns on.

- **KL-34 The Wayland libraries of a built package are updated by its author.** A package built with `panpak build` carries the Wayland
  family of its image in `.panpak/wayland/`, and the start uses it by the rules of PANPAK-FORMAT.md §7.7: where its
  `libwayland-client.so.0` exports more than the system's, where only it has what the files ask, or where the system has none. The package
  decides those cases, and an author can always make its copy the richer one. There, a security update of `libwayland` from the system does not reach the app until the author builds it
  again. `libwayland` talks to the compositor, which is trusted; where the system's copy has every symbol of the package's, the system's is
  used, as before. With full access to the computer (§3.1.14 of the specification) the package's Wayland copy is never used, and the other libraries of the package come before the system's. The folder holds only the four members as files: `pack` refuses anything else (`PANPAK-E0013`), and the start takes only
  those names as regular files from it, also from a package made by hand. `panpak floor-check` says which side each floor system gets.
- **KL-35 The glibc of a built package is updated by its author where it is used.** A package built with `panpak build` on a Debian image carries the glibc
  family of its image in `.panpak/glibc/` (the loader and the libraries of the closed list of §7.7 of the specification). The start uses it only where the system cannot run the
  files of the package: where the highest `GLIBC_x.y` of the system's `libc.so.6` is lower than `[host].glibc`, and the system is at least the
  floor of the runtime (glibc 2.39; below it `install` and `update` refuse, unless the person gives `--force-host`, and then the family is used
  there too). There, the system's security updates of glibc do not reach the app until its
  author builds it again (`panpak doctor` names the apps where this is so, and `panpak inspect` says the side of each app), and the app uses the system's conversion modules (gconv) with the family's `libc.so.6`. Everywhere else the system's
  glibc is used, as for a package without the family. The author decides what the folder holds, as for any library of the package: `pack`
  accepts only the names of the family as files (`PANPAK-E0013`), the start takes only those names as regular files and not through a link, and
  a program of the system in the view keeps the system's glibc. Such a package starts only in the isolated view (its programs name
  `/t/.farm/loader`, §7.4 of the specification).
- **KL-36 The GLib of a package comes whole from one side, chosen by the rules of the Wayland family.** The start decides the GLib family
  of every package that carries it by the rules of PANPAK-FORMAT.md §7.7: the system's copies when they export every symbol of the package's and
  the system has every member that the package carries; by rule 3 the side that defines what the files ask (the system's when both or neither
  do); the system's for `prefer_host`; the package's otherwise. A package that lacks a member that the files need is decided as before the
  family, without a mix. Where the package's win by rule 3 (neither has everything the
  other has), a GIO module of the system built for a newer GLib can stop the app at the first function the package's GLib lacks (a stop, not a
  widening). On an older system, and on one whose GLib lacks a member, the package's GLib is used as before the family; a GLib built for Debian
  finds no GIO module of a system that keeps them elsewhere (AlmaLinux 10, Fedora when the package's wins), as before. Where the system's wins,
  its security updates of GLib reach the app.
- **KL-37 The Enchant of a package is the system's whenever the system's defines what the files ask.** A package that carries
  `libenchant-2.so.2` takes the system's copy when it defines every symbol that the files ask of it (PANPAK-FORMAT.md §7.7), also when the
  package's is newer: the app then runs with the system's providers and dictionaries, and gets the system's security updates of Enchant, but may
  run with an older Enchant than the one it was tested with (only the symbols are checked). Where the package's copy wins, the isolated view hides
  the folders of the system's providers (an empty read-only tmpfs over each, a closed list in §9.2): it narrows what the app reads and never
  widens it. The decision is read from the farm of the app, which the runtime makes outside the view; a farm changed by the user can only make the
  view show the folders, which the app could read before the family. Without the isolated view nothing is hidden, and the package's copy loads
  the system's providers, as before (a crash where their interface differs, not a widening).
- **KL-38 The ranges that a download asks for show which files the store has.** `update` (also from the daily job, with nobody asked) and
  `install` from an address leave out every file whose blob is in the store, whichever app put it there (PANPAK-FORMAT.md §6.3). The server of a
  package therefore learns which of its files the store already has. A package that carries a file of another app, for example a library or a
  translation of that app, can tell from the ranges whether that app is installed, or was installed and not yet collected by `gc`. It learns
  nothing about files that its package does not name, and nothing of their contents. Before, the ranges depended only on the installed version of
  the same app. It is the price of not downloading a toolkit again for each app. Updates do it however the app was installed; no setting turns it
  off. Flatpak and OSTree do the same: a pull asks only for the objects that the local repository does not have. A setting can be added later if it
  is needed. The server also sees when a check is made: about once a day, and for an app in protected mode at its starts, at most every 10 minutes, so it can tell when that app is used. `background.updates = false` turns both off.
- **KL-39 The ranges show the languages of the person.** `install` from an address, `update`, `repair` and the daily job download only the
  translations of the languages of the person and of English (PANPAK-FORMAT.md §7.8). The server of a package therefore learns which languages
  the person uses, and when one is added (the job asks for the files of that language alone). The languages are read from the environment, the
  system and AccountsService, and are never passed to the app. A tree may lack the translations of other languages; it never has a file that the
  signed index does not name, and it does not change after it is complete: a language is added by making the tree again, under the same checks
  as `repair`. The daily job asks for a new language only when `background.updates` is on. `panpak config set translations.languages "*"` writes and downloads every language, so the ranges no longer depend on them.

**Platform**

- **KL-21 Kernel and distribution.** Landlock needs Linux 5.13 or later; network rules need
  6.7, scopes 6.12, socket paths 7.1 (§3 table). Without Landlock the stub refuses to run.
  Alpine and other musl hosts have no host libc: only packages that carry glibc, or static
  programs, run there. The isolated view is tested on Ubuntu (AppArmor profile for `bwrap`)
  and Fedora (SELinux enforcing); other combinations are not tested. See §4 and
  `distro-matrix.md`.
- **KL-22 Conversion of AppImages has gaps.** Libraries found
  through a directory that only `AppRun` adds to `LD_LIBRARY_PATH`, DwarFS images compressed with another algorithm than zstd, other
  images than squashfs 4 and DwarFS, a small image with more data after it in a form that is not the one of uruntime, an app that is one script (without
  `--entry AppRun`), and images whose main programs rely on system libraries that are absent are not handled or are reported
  late (a program that the entry does not run may lack them: install, doctor and inspect name it, PANPAK-FORMAT.md §7.2). In practice: some AppImages do not convert or do not start. The fast start of a recorded
  start script (PANPAK-FORMAT.md §7.5) uses the library path of the runtime, not the script's. When the script set
  `LD_LIBRARY_PATH`, the record is taken only if every library of the program resolves without it to the same file or to a
  file with the same bytes (looked up as the loader does, once per version, with the probe: about 40 ms for GIMP); otherwise the app starts through its script, as before, and
  `panpak doctor --details` names the library. Not checked: the `LD_PRELOAD` of the script, which is not used at
  those starts (a library that only the preload loads, and that nothing needs, is not loaded), and the paths that
  the loader takes from `$LIB`, `$PLATFORM` or the `glibc-hwcaps` folders, the libraries opened with `dlopen` by
  name and those of the other programs that the program starts (plug-ins: they get the runtime's path, with every
  library of the tree in the farm, after their own folder when the value starts with `/$ORIGIN`), and the folders of the script's value outside the tree. See
  `docs/COMPATIBILITY.md` (Defects). A symbolic link that points outside the AppImage is left out of the package and listed (it would point at the machine that
  made the AppImage, and the runtime refuses it).

- **KL-23 Input methods only through the portals of IBus and Fcitx.** The app reaches IBus and Fcitx only through
  `org.freedesktop.portal.IBus` (the runtime sets `IBUS_USE_PORTAL=1`) and `org.freedesktop.portal.Fcitx` (`PANPAK-FORMAT.md` §9.5); the buses
  of IBus and Fcitx themselves (`org.ibus`, `org.fcitx`, which see the keys of every app) stay closed. In practice an input method module that
  talks only to those buses, and not to the portals, does not work over the bus; a GTK or Qt app on Wayland can still use the input method
  through the compositor (`text-input`), which does not go through the bus. A converted app uses the modules its AppImage carries: those
  converted so far carry the IBus module and not the Fcitx one, so Fcitx does not engage for them (`docs/PRIVATE-BUS.md`). Tried on Ubuntu
  26.04 with GNOME on Wayland and IBus with Mozc (2026-12-10): Japanese typed through the IBus portal in GIMP (GTK 3) and in QOwnNotes (Qt 6),
  and in QOwnNotes through Wayland as well; Fcitx not tried yet. What an app outside Panpak can do to an input context: KL-43.
- **KL-43 Apps outside Panpak can reach the input contexts of Panpak apps.** The input method portals of IBus and Fcitx do not fully bind an input
  context to the app that made it. The router of a Panpak app does: an app reaches only the input contexts it made, and only on the portal that
  made them, whatever name it addresses the call to, and the node above the Fcitx contexts is closed (§9.5 list 1). An app that talks to the
  portals directly, such as an app of Flatpak (which gets both names whole) or a program outside any sandbox, is not bound in this way: it can
  make on the input contexts of other apps, those of Panpak apps included, the calls that the portals allow. Tried on Ubuntu 26.04 with IBus
  (2026-12-11): through the router, the calls of a connection to the input context of another are refused. Next: the fixes belong to the
  portals; reports are sent privately.
- **KL-24 The accessibility bus is filtered, not given.** The app reaches `org.a11y.Bus` only through a second proxy with the rules of Flatpak's
  `flatpak_run_add_a11y_dbus_env` minus `NotifyListenersSync` and `NotifyListenersAsync`: it registers and is read by a screen reader, and it cannot read or
  command other applications (test X: `GetChildren` on the root and `RegisterEvent` are refused). Orca on GNOME lists and reads a sandboxed Text Editor as it reads the Flatpak one (5 rounds each, same tree). Without `xdg-dbus-proxy` or without the accessibility bus the variable `AT_SPI_BUS_ADDRESS` is removed and the app is not visible to
  assistive tools.
- **KL-25 Tray icons are registered with the unique name.** The runtime owns no `StatusNotifierItem-<pid>-<n>` name
  (the pid is the one in the view, always 2, so two apps would compete for it). Chromium (Zulip 5.13.2) and Qt 6
  (qBittorrent 5.3.0), with every such name refused, register the icon with the unique name of their connection, and a
  test host read the item and activated it through the filter, with both apps running at once. Measured on a private bus
  with a fake watcher and host, not on GNOME Shell with the AppIndicator extension (which GNOME needs for any tray icon).
  An app or a host that insists on a well-known item name does not get an icon.
- **KL-26 Actions of the older notification service are not delivered.** `ActionInvoked` and `NotificationClosed` of
  `org.freedesktop.Notifications` are broadcasts in every released GNOME Shell (46.0, 48.0, 49.0 and 50.1:
  `js/ui/notificationDaemon.js` calls `this._dbusImpl.emit_signal('NotificationClosed', ...)` and
  `emit_signal('ActionInvoked', ...)` without a destination, around lines 296 to 306) and in KDE Plasma
  (`libnotificationmanager/server.cpp` lines 70, 83 and 94 emit the adaptor signals, which QtDBus sends without a
  destination). Only the development branch of GNOME Shell (after 50.1) sends them to the caller. A filter that forwarded
  these signals would forward every client's notification events, so they are not forwarded. In practice: notifications
  of apps that use `org.freedesktop.Notifications` directly (libnotify, so Electron and most Qt apps through
  KNotification) are shown, but a click or an action button does not reach the app. Apps that use the portal are not
  affected, and GTK apps use it because the layer sets `GTK_USE_PORTAL=1`. Which apps lose actions is derived from the
  toolkit, not measured with each app. The questions of Panpak itself are not affected: the process that asks runs outside the sandbox, on the user's own bus, and receives these broadcasts (measured on GNOME Shell 51 on 2026-11-25: `notify-send -w` got the button and the click on the body, from a terminal and from a process started by the menu). The button "Update now" of the notice of protected mode counts the same way as the questions: only a signal sent by the owner of the name of the service, for the number that `Notify` returned (a test sends the same signal from another client and nothing happens). The name of each button ends with a word drawn at random for that notification: KDE Plasma 6.8 lets any program write over a notification by its number (GNOME Shell 51 does not), and the button of that program is then no answer. An app with the permission can still show a notification that looks like one of Panpak; its buttons answer nothing. A program outside Panpak can still close or cover a question on such a desktop, and then nothing is answered.
- **KL-27 The single-instance name is the upstream id, on the app's own bus.** The app owns its `app.id` on its private bus
  (step 13p), as GTK and KDE applications do for single instance, so the copies of the app find each other through the router. A Flatpak or a
  distribution package of the same program on the host bus no longer competes for the name (before 13p it could, see KL-31). The portals know the
  app as `panpak.<app.id>`, which is not the upstream id.
- **KL-28 No Wayland activation token for a second start.** When the user starts an app that is already running, the
  second copy hands its request to the first one (for example through the single-instance socket of the toolkit) and
  exits. A compositor lets the first copy raise its window only with an activation token (`xdg_activation_v1`) from the
  second one; probably the token does not reach the first copy (not verified). Observed with qBittorrent 5.3.0 on GNOME
  (Wayland): no second copy opens, but the existing window does not come to the front. A fix needs the runtime to pass
  `XDG_ACTIVATION_TOKEN`/`DESKTOP_STARTUP_ID` from the launcher to the app and the app to use it; not done.
- **KL-44 Printing has no queue and no discovered printers.** An app with `printing` cannot see the print queue or cancel a job, its own
  included, and cannot print on a printer that libcups finds on the network but that is not set up (that needs CUPS-Create-Local-Printer, an
  administration operation); `panpak doctor` names those printers. On Ubuntu, the options of a printer that cups-browsed set up
  (`implicitclass://`) fail for the same reason, while printing on it works (tried with the prototype). `lpoptions -p <queue> -l` in the
  view cannot read the options of any queue ("No printer-uri found"; it works over TCP); the print window of Qt reads them with `GET` of the
  PPD, which passes. The print socket is part of the router of the private bus: without a
  private bus there is no print socket. A client that sends a request before it has read the answer to the previous one may lose that answer
  when the second request is refused (libcups waits for each answer). `docs/PRINTING.md`.
- **KL-45 An app with the whole network reaches cupsd over TCP.** `network = true` without ports shares the network of the computer, and cupsd
  listens on `localhost:631`: the app prints without the permission `printing` and without the filter. Over TCP cupsd believes the user name that the client claims, so
  the app can see and cancel the jobs of another user by claiming that user's name (tried on Ubuntu 24.04, 26.04 and Fedora 45). A known limit of the beta. `docs/PRINTING.md`.
- **KL-46 Through the print socket, a job carried the user name that the app wrote (closed on 2026-12-11).** The router does not authenticate
  to cupsd, and cupsd takes the owner of a job from the attribute `requesting-user-name`: an app with `printing` could make jobs in another
  user's name (tried on Ubuntu 24.04, also with the name in capitals, with a NUL byte after it, and only in the job group) and add a document to
  another user's open job (read in the source of CUPS 2.4.7, not tried). Now the router takes out
  every `requesting-user-name` and `job-originating-user-name` of the app, in any letter case, refuses an attribute name with a NUL byte, and puts
  the user's own name, from the stub (unit test of `printfilter`, scenario K of `tests/privbus.py`, tried on Ubuntu 24.04 with its cupsd). What remains: with
  no name for the user (an account missing from `/etc/passwd` and no `USER` or `LOGNAME`), the jobs belong to "anonymous". Any program of
  the computer, and an app of Flatpak with `--socket=cups`, can still claim any name. `docs/PRINTING.md`.
- **KL-47 What the rule on mount points does not cover** (§2.6). (1) The source of a mount is opened by bubblewrap by its path, and a link in it is
  followed: the stub refuses a source that is, or has above it, a link when it starts, but another program of the user, or another app that may write the
  folder that holds the source (an `rw` grant of a parent folder in another app, the folder of a file opened with `panpak open` when the grant lets the
  app rename it), can put a link there between that check and bubblewrap. Opening each source first and giving bubblewrap a descriptor (`--bind-fd`)
  would close it; that needs bubblewrap 0.10, and Ubuntu 24.04 has 0.9.0. (2) The library path and the arguments of the loader, and the arguments that a recorded start script puts before those of the app, name the store by its
  path in the home, which leads through the links of the private home: a running copy of the app can change them for a later copy of the same app, which then loads
  what the running copy chose. Both are copies of one app with the same permissions and the same private home; a later copy started with a file of
  `panpak open` has that file too, and the earlier copy can reach it this way. (3) A link whose mount a start does not make (a grant taken back, a file opened
  once) stays in the private home and leads to nothing: the app finds no file there. (4) An app can replace the link to a single file of the
  environment of the user (`kdeglobals`, `Trolltech.conf`) by a file of its own, which it sees until its next start; the user's file comes back then.
  (5) A mount nested in a folder of the user that the view mounts (the empty files over `gtk-3.0/bookmarks` and the like, a writable folder below a
  read-only grant, a file or socket opened inside a read-only grant) has its point in that folder: a program of the user, or another app with a writable
  grant of it, can put a link there between two starts, and bubblewrap follows it as on the older views. It needs a writer outside this app. (6) Inside
  the view a program of the store has its path below `/panpak/home` (`/proc/self/exe`, `realpath`); a program that compares its own path with
  `$HOME/.local/share/panpak/...` finds them different. (7) A session whose runtime folder (`XDG_RUNTIME_DIR`) is in the home, or below `/var/tmp`
  or `/dev/shm`, by its name or through a link: the view does not make it there (in the view the home is the private home, whose links the app
  makes), so no app starts in the view; the start ends with `PANPAK-E3003`, which says why and what to do, and `panpak doctor` names the case.
  systemd-logind puts the folder at `/run/user/<uid>`; a shell profile or a session script that sets it in the home makes this case. An app converted
  from an AppImage does not start there either, while its AppImage does. (8) The folder of an app in the runtime folder (its sockets, the lock of its
  copies, the router) is named by 128 bits of a SHA-256 of its id (PANPAK-FORMAT.md §9.2), so that its sockets fit whatever the length of the id.
  Two ids give the same name only by a collision: about 2^128 work to match the id of another author, about 2^64 for two ids that one author
  chooses. The first start of an app in the view writes its id in the folder, and a start of another id is refused, so two apps never share the
  router or the sockets of the folder (the router of one serving the other); the lock of the copies, taken before that check, and a start without
  the view, which does not write the id, can still be shared. A runtime folder so long that the sockets do not fit even then is refused with `PANPAK-E3004`.
- **KL-33 An app with `gvfs` can write the folder of the installer when a share of it is mounted.** The folder of the
  installer (`~/.local/share/panpak`: the store, the trees, the packages and the state) is not in the view of any app,
  and Landlock refuses it. But an app with the permission `gvfs` asks `gvfsd`, a process of the session that the sandbox
  does not confine, to read and write locations for it (spec §3.1.5, §4 of this file). The exact condition: a location
  that exports that folder is mounted in the session of the person, by GVfs (`smb://`, `sftp://` or another backend
  that reaches the same machine or the same home: for example an `sftp://` mount of the person's own computer, or a
  share of their home). Then the app can write files there through `gvfsd` (`smb://.../...`; `sftp://` not tried) and
  through the FUSE tree of GVfs (`$XDG_RUNTIME_DIR/gvfs/...`): proved for a test folder in the folder of the installer.
  Whether it can also change a tree (read-only on the disk) depends on what the server allows, not tried; a package or
  the state of an app (`update-state` too) are files that the user can write. A plain path, `file://`, `admin://`
  and `trash://` stay refused. Without such a mount the folder cannot be
  reached this way. It is the same in Flatpak: an app with `--talk-name=org.gtk.vfs.*` wrote Flatpak's
  `~/.local/share/flatpak` through the same two routes under the same condition. Proof, both formats on the same
  machine: `docs/COMPATIBILITY.md`, "Writing through GVfs into the folder of the installer". This is the "any file of
  the user" of the sentence that the screen of the permissions shows for `gvfs` (high risk, the weight of the whole
  home folder); the runtime cannot narrow it without removing the permission, since GVfs does the work outside the
  sandbox. A change of a tree made this way is not seen at a start, which does not hash the tree (§2); the daily
  verification of the installed files (`background.verify_mb`) finds it and repairs it only when its turn comes, and
  the same route can also write its state (`update-state`).
- **KL-48 An app with full access is a program of the person** (`PANPAK-FORMAT.md` §3.1.14, decision 0012). After a yes of the person (the question at the first start, or `panpak allow`) an app that asks for it runs with no view, no
  filter and no filtered bus: it can do all that the person can, the store of Panpak, the answers in it and the other apps included. The protection is before that: the
  signature is checked at every start, the answer starts as No, only the chosen word is a yes (docs/DIALOGS.md; on X11 another X11 app can press a button of the window, as of any window), `--yes` does not give it, it ends with another key, another file or a version that does not ask, and protected mode wins over it.
  *The roads from a protected app to one with full access*, which could make it run a command or open a file with no gesture of the person: (1) an app opens
  addresses only through the opener of Panpak (the portal `OpenURI` is never given, §2.6), and the desktop chooses among the apps that declare types or schemes: such an app cannot have
  full access, or, with `"on-request"`, stops declaring them with the yes; and for every app the runtime drops, at a start outside the view, what the desktop added to the command of the menu entry (also of one that the person once chose for a type of file); (2) Panpak writes no D-Bus service and no
  `DBusActivatable` for any app, and the filtered bus does not reach the names of the others; (3) the menu entry, the launcher, `panpak` and `apps/<id>/full-access` are not in the
  view of a protected app; one that may write in the whole home, or that has the bus of the desktop, can change or use them, and is "Limited" for that (KL-14); (4) `panpak start`
  and `panpak open` are commands of the person, outside the view. Tested by `tests/full_access.py`, except the portal and the bus, which are deduced.
  *What stays open:* **X11.** An app with `x11`, as nearly every converted one, can type in the windows of the other X11 programs (KL-1), a terminal with full access included, when that
  one has its window on X11 or Xwayland; the same holds for a terminal of the system. Copies that run already, and what the app wrote while it had full access (an entry that starts
  at login, for example), stay as they are after `panpak deny` and in protected mode, which hold for the next start through Panpak. A copy that detached itself is not seen as open
  (§3.1.14). An app that took a file or an address by itself, without declaring it (a desktop file that another program, or an editor of the menu, wrote for it without the mark of Panpak's own), is not seen by Panpak. The programs
  of a converted app get the variables that its own start script sets, `LD_LIBRARY_PATH` included, as from the AppImage; Panpak adds none.
  *A terminal made with web pages* (Electron) can have full access where the system lets its pages be protected outside the view. Panpak tries that before the start, with a process of its own: it says what the system allows, not what the app
  does, and a rule of the system for the path of one program could answer differently for the other. Some of these apps turn the protection off for their own window; then a hostile text shown in the terminal that uses a defect of that
  page reaches all that the person can, as with the AppImage. `panpak inspect` says it while the app is open (not of a copy that an update has replaced). On Ubuntu 24.04 and later the namespaces are refused to the programs of the
  person, so where the view works these apps stay in it, without the shell of the person and without `sudo`, until Panpak is installed there by a package of the system that can bring the helper of Chromium; where it does not, the rule of §7.9 holds. A browser that `convert` recognises, or that
  declares `inner_sandbox`, stays in the view. A package that does not say that it is a browser is treated as any other app: its signer gets no more than the full access that the person gives.
- **KL-49 The window of Panpak is known by the key inside the program** (`PANPAK-FORMAT.md` §9.11). After a recovery of that key, a `panpak` that is not updated yet still
  takes a window signed with the key of before, a thief's too, so a new `panpak` goes out together with the recovery. Who changes the program itself, or
  builds it with another key, decides which window it trusts.
- **KL-50 What a window of Panpak that was taken over can do** (`PANPAK-FORMAT.md` §9.11). It shows names and pictures that other packages chose, so it is taken for hostile. It can read the list of the installed apps, what each may do, how much room it takes and which has a serious problem; open them (ten in a
  minute), make Panpak look for the new version of any installed app and download it, also with the automatic updates off (`check`, one at a time and once in a minute for each app, ten seconds after one that had no answer or did not begin; an app whose published version is broken can be downloaded again each time), and enter a version that Panpak has
  downloaded and checked, when that asks for nothing more: the newest one of the author of the app, never one that the window chooses. So it can put in an update that nobody asked for, with no click of the person; with the automatic updates off too, where the person had decided that no version enters without them. This is accepted: a question outside the window for each update would be the only way to prevent it. A version that asks for more, one below the floor of the author and one of another key never enter this way. It can also undo the choice of a person who went back to an earlier version, never below the floor of the author. It can show what is not true
  in its own window. It has no internet, and it can open no address of its own choice: only the page of Panpak that says how to update it (`link`), once in three seconds. In the same limit it can have the file manager of the desktop open the private home of an app that is not installed and not open (one that was removed, or that was only opened from its file), when it has files that look like the person's (`show-documents`). It names the app and not the folder, and does not learn where it is; but with no click of the person a program outside the sandbox then reads names and files that an app chose, as when the person opens a folder of downloads. So it cannot send the list out by itself; the time of a `check` is seen by the server of that app, and by the domain of its author when the key changed. Its channel has no operation that installs, goes back, gives a permission or answers a question, and the one for a removal only has the person asked (KL-51).
  It can be a nuisance: by using up the ten starts it stops "Open" in every window of Panpak, never in the menu; it can start again and again an app that asks something at its start; and it can keep eight `panpak` commands that only read running. This
  ends within a minute after the window is closed, but a download that began goes on to its end. The rest rests on the package of the window: `pack` refuses it full access and the internet, not folders or names of the bus, so whoever signs it leaves them out. In an X11 session any X11 app can press the buttons of the window (KL-1).
- **KL-51 The question of a removal, when the main window was taken over** (`PANPAK-FORMAT.md` §9.11). The main window can have the question asked, for any app but itself, one at a time, with a pause after two noes in a row. The answer never goes through the
  channel of the main window, and that channel has no operation that answers (`tests/window_channel.py`); it is told when the question appears and how it ended, so also what the person chose. The question is another start of the app, which reads no folder and no variable of the main window, as long as the package of the window asks for no folder (KL-50) (`tests/window_question.py`; on GNOME and KDE the picture is the same with and without a hostile `gtk.css`). Limits:
  - on X11 it can press the buttons of the question, as any X11 app can those of another, and shares the System V IPC of the computer with it;
  - it can draw a question of its own that looks the same. A yes there goes nowhere;
  - it can cover the question with a transparent window that lets the click through. With the usual settings of the desktop such a click only brings the question to the front, and "Remove" can be pressed from a second later
    (tried on GNOME and KDE). Where a window can be active without being raised (focus that follows the mouse, no raise on click), a later click can press "Remove" under the cover; the data need a second one, on their own choice;
  - where the compositor gives virtual input to any client and Panpak has no security context there (KL-29), it can press the buttons as on X11.
  An app that filled its home with a very large number of files makes its own question slow to appear, and no other is asked meanwhile.
