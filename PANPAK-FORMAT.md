# Panpak Format v1 (normative)

Status: version 1 (draft). This specification defines the format of
`.panpak` packages. Sections marked **[NORMATIVE]** bind every
implementation; **[INFORMATIVE]** sections describe the reference
implementation or the rationale and are not binding.

## 0. Conventions and terminology [NORMATIVE]

The key words "MUST", "MUST NOT", "REQUIRED", "SHALL", "SHALL NOT",
"SHOULD", "SHOULD NOT", "RECOMMENDED", "MAY", and "OPTIONAL" in this
document are to be interpreted as described in RFC 2119. All numbers
are little-endian. Hash = BLAKE3 (32 bytes). Signature = Ed25519.
All byte comparisons are exact (no normalization).

- **Writer**: produces a package (`panpak pack`, `panpak convert`).
- **Reader**: reads and verifies a package before using it
  (`panpak install/run/update/doctor`, `panpak-stub`, independent verifier).
- **Package**: a single `.panpak` file (stub + chunks + index + manifest + signature + footer).
- **Stub**: the initial executable bytes of the package (static ELF).
- **Runtime**: the stub installed under `runtimes/` that runs packages.
- **Store**: local data directory (`~/.local/share/panpak`, see §6).
- **TOFU pin**: public key saved at first `install`, see §3.2.
- **Previous format**: package without `[runtime].stub_hash`
  (pre-v1): a conforming Reader MUST reject it.

### 0.1 What a reviewer should look at first [INFORMATIVE]

Three things carry the trust of the whole system. If they are right, the rest (the sandbox, the store, the update flow) can fail without a package being accepted that its
author did not sign; if one is wrong, nothing else helps. Read these before anything else, in this order. For each: where it is written, where it is done, how it is tested
without the code that does it, and what to try to break.

1. **The signed message** (§3.0; `package_message` in `panpak-core/src/lib.rs`). What is signed is `"panpak/package/v1\0" || version || flags || root_hash || manifest`: the
   manifest (which holds the permissions, the stub hash and the list of critical fields) and the root of the index (which holds every file by hash). *Look for:* anything that
   is read before the signature is checked (the order in `verify`: layout, signature, then the fields); anything outside the message that changes what runs (the signature
   block is outside by construction: §3.0 says nothing may depend on it unless a signed datum requires it); two readings of the same bytes (the root comes before the manifest
   because it has a fixed length); the stub, which is outside the index (`[runtime].stub_hash`, checked at every start). *Test without the code:* Appendix A (a complete package
   as bytes, with the message spelled out), the fixtures of `conformance/` and `conformance/verify.py`, a second reader written in Python from this text only.
2. **The signature block** (§3.0, §2.1). A list of typed entries that fill the block exactly, with a critical bit. *Look for:* an entry that a reader may skip and should not
   (the rule: unknown and critical is a refusal), a block that is read differently by two readers (exact fill, one signature entry, at most 64 KiB), and what is reserved but
   not defined (types 2, 3 and 4: a reader of this generation implements none, and must say "update panpak" for a critical one). *Test:* the `invalid-sig-*` fixtures.
3. **The chain of keys, with recovery** (§3.2; `panpak-core/src/trust.rs`: `follow`, `succession_message`). The root signs the packages; the commitment to a recovery key is in
   every package from the first one; a succession (at most 8 steps) is signed by the key that was and bound to the app id; a succession by the root cannot change the
   commitment, and one by the recovery key wins over any by the root. *Look for:* a way for the holder of the root alone to change the commitment, or to make a step that
   another app, another step or the other kind of key can reuse (the labeled message of §3.0 binds the app, the kind and the keys); a chain that ends somewhere other than the
   root and commitment that the package names; a pin that moves before the version is complete; what a thief of the root can still do (move the pin until the author
   recovers: `THREAT-MODEL.md` §1.1 says it is not covered, on purpose); and the first trust (§3.2 rule 1 and §3.2.1: the domain confirmation is only a confirmation, never a
   substitute for the checks above). *Test:* `tests/trust_update.py` (the whole story over HTTP), `tests/domain_confirm.py` (the domain, with a real TLS server), the conformance
   fixtures `valid-trust-chain` and `invalid-trust-*`.

What is **not** covered, and is said so in `THREAT-MODEL.md` §1.1 and §5: a malicious or coerced author, the author's server at the first install, look-alike domains, a freeze
with one source, the window between a theft and its discovery, mother and recovery keys lost together, the local store (KL-18), human review of apps, and any third-party
review before this one.

## 1. File layout [NORMATIVE]

```
+---------------------------+  offset 0
| static executable stub    |  ELF; the kernel runs it, ignores the rest
+---------------------------+
| chunk 0 | chunk 1 | ...   |  zstd, each independent
+---------------------------+  <- index_off
| index (zstd)              |
+---------------------------+  <- manifest_off
| manifest.toml             |
+---------------------------+
| signature block           |  (§3.0)
+---------------------------+
| footer (80 bytes)         |  last 80 bytes of the file
+---------------------------+
```

An HTTP client reads the footer first (Range over the last 80 bytes),
then manifest and index, then only the chunks it is missing
(`panpak update` does exactly this; chunks already in the store are
never transferred).

*Informative note on file names.* The official file extension is `.panpak` and
`.pan` is an accepted alias. A reader identifies a package by its magic and
its signature only, never by its extension. The provisional MIME type is
`application/x-panpak`; a registration with IANA as `application/vnd.panpak`
is planned.

## 2. Footer (80 bytes) [NORMATIVE]

| off | type     | field         |
|-----|----------|---------------|
| 0   | [u8;8]   | magic `PANP\0\1\0\0` |
| 8   | u32      | version (=1)  |
| 12  | u32      | flags (0)     |
| 16  | u64      | index_off     |
| 24  | u64      | index_len     |
| 32  | u64      | manifest_off  |
| 40  | u64      | manifest_len  |
| 48  | [u8;32]  | root_hash = BLAKE3(raw index) |

## 2.1 Versioning and compatibility [NORMATIVE]

- `version` (u32) is the format **generation**. 1 = this specification.
  Readers MUST reject any other value (fail-closed, never interpret
  unknown layouts); the error message reports the value found.
- `flags` (u32): all bits reserved, MUST be 0. Readers MUST
  reject other values, so future flags take effect instead of
  going unnoticed.
- `version` and `flags` are covered by the package signature (§3.0): a
  footer that says anything else than the signer saw does not verify.
- Without a major bump, only what old Readers already handle is
  allowed: new **optional** TOML keys/sections (Readers ignore unknown
  ones; `panpak pack` rejects them on *input* instead, so it never
  unknowingly produces packages different from the intended ones), new
  runtime policies (Landlock/ABI), new CLI subcommands.
- A major bump is required for: footer/index layout, signed message,
  chunk encoding, stricter caps, new REQUIRED sections, changed
  semantics of existing fields, new chunks beyond the v1 caps.
- Normative v1 caps (part of the format, anti-DoS): a Reader MUST
  reject TOML manifests > 1 MiB, compressed or decompressed index
  > 256 MiB, raw chunks > 1 MiB, compressed chunks > 2 MiB, paths and
  symlink targets > 4096 bytes. Values beyond = non-v1 file, rejected
  (a future format may raise them with a major bump).
- The format version (footer) is INDEPENDENT of the runtime ABI version
  (`[runtime].min_runtime`): the former describes bytes, the latter
  the behaviors required of the runner.
- v1 canonicity notes (not negotiable in the future without a major
  bump, a Reader MUST apply all of them):
  little-endian everywhere; UTF-8 paths compared byte for byte with
  no Unicode normalization; empty files = zero chunks (never 0-byte
  chunks; a manifest missing the REQUIRED fields of §3.1 is invalid);
  `mode` only permission bits (0o777) (setuid/setgid rejected in pack,
  masked on read); absolute symlinks recorded but always rejected at
  runtime; no timestamps/owners in metadata (reproducible builds by
  construction).

## 3. Manifest [NORMATIVE]

`manifest_len` is the length of the **TOML alone**. Immediately after,
at `manifest_off + manifest_len`, comes the **signature block**, which
ends where the footer starts.

### 3.0 The signed message and the signature block [NORMATIVE]

Every signed object of Panpak starts with an ASCII label that ends in a
NUL, so that a signature made for one kind of object can never be read as
another one (the same key signs packages and successions; the archive of a release of
Panpak itself has a label too, RELEASE.md). The signature
of a package covers:

```
"panpak/package/v1\0" || u32 version || u32 flags || root_hash || manifest_toml
```

`version` and `flags` are the footer fields (little-endian, as in the
footer), `root_hash` the 32 raw footer bytes (not hex), `manifest_toml`
the exact stored bytes. The fixed-length root comes before the manifest,
so the message has one reading only.

The signature block is a list of entries that fill the block exactly:

```
u16 type | u16 flags | u32 length | data[length]       (little-endian)
```

- bit 0 of `flags` is **critical**; the other bits are not defined and a
  Reader MUST reject an entry that sets one.
- Type 1 is the package signature: exactly one entry per block, critical,
  `length` = 64 (Ed25519, `verify_strict`).
- A Reader MUST ignore an entry of a type it does not know when it is
  not critical, and MUST reject the package when it is critical (the
  message says to update panpak). Types 2 (transparency proof), 3 (a
  signature with another algorithm) and 4 (countersignature of a third
  party) are reserved; no Reader of this generation implements them.
- The block is at least 72 bytes (one signature) and at most 64 KiB.
- The block is not covered by the package signature (it cannot be).
  Rule of design: nothing relevant to security may depend on the presence
  of an entry unless a signed datum says it is required.

A succession (a step of `[trust].chain`, §3.2) covers a message of its own:

```
"panpak/succession/v2\0" || u16 len(app id) || app id || u8 who || signing public key || new root public key || new recovery commitment
```

(the keys and the commitment are the 32 raw bytes; `who` is 0 when the root signs and 1 when the recovery key signs). The signature belongs to one app and
one step: the same bytes do not rotate another app, and a step of the root cannot be read as a step of the recovery key.

Mandatory layout consistency checks (reject on mismatch):

```
index_off + index_len == manifest_off
72 <= file_size - 80 - (manifest_off + manifest_len) <= 65536
```

No holes or extra data between index, manifest, signature block and
footer: offsets MUST NOT point at arbitrary file regions.

### 3.1 Schema (`panpak.toml`) [NORMATIVE]

Fields marked "REQUIRED" MUST be present, otherwise the manifest is
invalid. Readers MUST ignore unknown keys and sections (read tolerance
for future extensions), with two exceptions: the `[format]` table is closed
(an unknown key in it refuses the package) and a field that `[format].critical`
names MUST be known (§3.1.9). It is `panpak pack` that rejects unknown keys on
*input*, so it never unknowingly produces packages different from the
intended ones.

```toml
[app]
id = "org.example.editor"      # REQUIRED, D-Bus style name (§3.1.1)
name = "Editor"                # REQUIRED
version = "1.4.2"              # REQUIRED
entry = "bin/editor"           # REQUIRED, relative path inside the tree

[format]                       # REQUIRED, written by `panpak pack` (§3.1.9)
min_panpak = 1
critical = ["permissions.network", "runtime.stub_hash"]
compression = "zstd"
chunking = "fastcdc:16384:65536:262144"
packed_by = "panpak 0.1.0 zstd 1.5.7"

[release]                      # REQUIRED, written by `panpak pack` (§3.1.10)
revision = 4
floor = 3
security = 2
channel = "stable"
history = "<64 hex>"           # BLAKE3 of .panpak/history, from the second release of a channel on

[abi]                          # generated by `panpak pack`
needs = ["libgtk-3.so.0"]
prefer_host = ["libGL*", "libOpenGL*", "libEGL*", "libvulkan*"]
modules = "<64 hex>"           # BLAKE3 of .panpak/modules (§7.2)

[host]                         # what the package needs of the system (§3.1.11); `arch`, `glibc` and `glibc_carried` are written by `panpak pack`
arch = "x86_64"
glibc = "2.28"
glibc_carried = "2.43"         # only when the tree carries the glibc family (§7.7)
kernel = "5.15"                # the rest is given by the author: optional
landlock = 3
display = ["x11", "wayland"]   # one of them is enough
portals = ["document"]
bus = "private"                # "none" or "private" (the filtered session bus)

[sbom]                         # written by `panpak pack` (§3.1.12); not critical
hash = "<64 hex>"              # BLAKE3 of .panpak/sbom.cdx.json (§7.3)
coverage = "best-effort"       # "build" or "best-effort"

[permissions]                  # static, applied by Landlock
x11 = false                    # opt-in: X11 access, default false; "fallback": only in a session without Wayland (§9)
audio = false                  # opt-in: the PulseAudio socket of the session (playing and recording), default false; §9.2
network = false                # master switch; false+ABI>=4 => TCP denied; true with no port below => the whole network, no filter
network_allow_tcp = [80, 443]  # outbound ports (connect); only with network=true; with any port the filter stays
network_bind_tcp = []          # listen ports (bind); only with network=true; with any port the filter stays
sockets_allow = ["$XDG_RUNTIME_DIR/bus"]  # path Unix sockets (requires ABI V9);
                               # leading $XDG_RUNTIME_DIR and $HOME expanded
notifications = false           # opt-in, §3.1.5: desktop notifications
tray = false                   # opt-in, §3.1.5: a tray icon
dbus_own = []                  # §3.1.5: names of the app on its private bus (no effect since step 13p; kept for old packages)
mpris = false                  # §3.1.5: a media player: one alias org.mpris.MediaPlayer2.panpak.<id> on the host bus
devices = ["gamepad"]          # §3.1.5: categories of devices: "gamepad" (hot-plug notices), "camera" (the camera of the computer)
exec_written = false           # §3.1.8: the app may run programs that it wrote itself (downloaded, unpacked, built)
gvfs = false                   # §3.1.5: the file services of the system (GVfs): network locations, shared folders, drives; weighs as the whole home
printing = false               # §3.1.5: print on the printers set up on this computer, through the print filter of the router
remote_desktop = false         # §3.1.5: control the keyboard and mouse of the computer through the remote desktop portal
inner_sandbox = "chromium"     # §3.1.13: the app keeps its own sandbox inside the view; a closed list of values
host = "never"                 # §3.1.14: "never" (the default), "always": the app asks to run with full access to the computer, or "on-request": it can have it, and nobody is asked
home = "ro"                    # §3.1.14: the whole home folder, "ro" or "rw", with start-up places read-only and places of keys hidden
processes = false              # §3.1.14: see the programs of the person, with their command lines, and end them
host_files = "ro"              # §3.1.14: read the disks the person connects and the shared folders of the system
ssh_agent = false              # §3.1.14: use the SSH agent of the person, without reading the keys

[[permissions.home_paths]]     # last resort, §3.1.2: a fixed path in the home folder
path = ".config/editor"        # relative to the home, no ".."
access = "rw"                  # "ro" or "rw"

[[permissions.xdg_dirs]]       # §3.1.4: a folder of user-dirs.dirs, found at install
name = "music"                 # music, documents, pictures, videos or download
access = "ro"                  # "ro" or "rw"

[desktop]                      # §3.1.4
schemes = ["myapp"]            # URL schemes the app opens (x-scheme-handler/<scheme>)
mime_types = ["text/plain"]   # file types the app opens (MimeType of the menu entry)
wm_class = "Editor"            # §3.1.5: the window class the app sets (StartupWMClass)

[launch]                       # §3.1.2
args = ["--profile", "${XDG_CONFIG_HOME}/editor"]   # put before the user's arguments
[launch.env]
EDITOR_DIR = "${XDG_DATA_HOME}/editor"              # added to the environment

[update]
url = "https://example.org/editor/index.panpak"   # optional

[trust]                            # written by `panpak pack` from the signing key (the author gives only `domain`); critical (§3.1.9)
root = ["ed25519:<64 lowercase hex>"]             # REQUIRED: the key that signs the package; a list, exactly one for now
threshold = 1                                     # REQUIRED: 1; a larger number is reserved
recovery = "blake3:<64 hex>"                      # REQUIRED: the commitment to the recovery key, from the first package on
domain = "example.org"                            # optional: the domain of the author; read backwards, the beginning of the app id (two labels at least)
[[trust.chain]]                                   # optional: the successions from an older root to `root[0]`, oldest first, at most 8
by = "root"                                       # "root" (signed by the root that was) or "recovery" (signed by the recovery key, revealed in `from`)
from = "ed25519:<...>"                            # the key that signs: the old root, or the public key of the recovery key
to = "ed25519:<...>"                              # the new root
recovery = "blake3:<...>"                         # the commitment after this step
sig = "<128 hex>"                                 # signature of `from` over the succession message (§3.0)

[runtime]                          # minimum runtime version (stub)
min_runtime = 1                    # optional, default 1; `pack` writes 2 for a tree whose programs name `/t/.farm/loader` (§6.1)
stub_hash = "<64 hex>"            # REQUIRED: BLAKE3 of the stub bytes
                                   # ([0..first chunk]); binds the stub to the signature.
                                   # Packages without it (previous format)
                                   # are rejected: reinstall from a recent .panpak.

[origin]                           # ONLY for converted packages (e.g. AppImage)
converted_from = "Foo-1.0-x86_64.AppImage"
version = "1.0"                    # version declared at conversion time
sha256 = "<64 hex>"                # SHA-256 of the original converted file
signed_by_upstream = false         # always false: the upstream author did not sign
update_info = "zsync|https://example.org/Foo-x86_64.AppImage.zsync"  # optional: where the original is updated, §3.1.15
```

### 3.1.1 Field rules [NORMATIVE]

A valid signature only says who wrote the manifest. A Reader MUST reject a
manifest whose fields do not follow the rules below even when the signature
is valid, and a Writer MUST NOT produce one. These fields become file names,
paths, shell words, `.desktop` lines and terminal text, so a Reader MUST NOT
use any of them before this check passes.

`app.id` MUST match this grammar (RFC 5234), in at most 128 bytes. It is
a D-Bus and Flatpak style name, because the XDG portals identify an app by it:

```
app-id  = segment 1*( "." segment )
segment = ( ALPHA / "_" ) *62( ALPHA / DIGIT / "_" / "-" )   ; 1 to 63 bytes
```

So an id is ASCII, has at least two non-empty segments, no segment starts with
a digit or a hyphen (a launcher is named after the id, and a name starting
with `-` would be read as an option), it does not start or end with a dot, and it contains no `/`, no `..`,
no control character and no NUL.

| Field | Rule |
|---|---|
| `app.name` | 1 to 256 bytes of UTF-8. MUST NOT contain a control character (U+0000..U+001F, U+007F..U+009F), U+2028, U+2029, U+200E, U+200F, U+202A..U+202E or U+2066..U+2069 |
| `app.version` | `alnum *63( alnum / "." / "_" / "+" / "~" / "-" )` |
| `app.entry` | A relative path: no empty, `.` or `..` segment, no leading `/`, no control character, at most 4096 bytes |
| `[abi]` `needs`, `prefer_host` | Each item: 1 to 255 bytes of printable ASCII (%x21-7E), without `/`, and not `.` or `..` |
| `origin.converted_from` | Like `app.name`, and without `/` |
| `origin.version` | Like `app.name`, at most 64 bytes |
| `origin.sha256` | 64 lowercase hexadecimal digits |
| `origin.update_info` | See §3.1.15 |
| `update.url` | At most 2048 bytes, no byte %x00-20 or %x7F |
| `permissions.sockets_allow` | Each item: 1 to 256 bytes of printable ASCII without spaces (%x21-7E) |
| `permissions.home_paths` | At most 32 items, see §3.1.2 |
| `permissions.xdg_dirs` | At most 5 items, each `name` once, see §3.1.4 |
| `desktop.schemes` | At most 8 items, see §3.1.4 |
| `desktop.mime_types` | At most 128 items, see §3.1.4 |
| `launch.args`, `launch.env` | At most 64 items each, see §3.1.2 |

Paths and symlink targets in the index MUST NOT contain a control character
(U+0000..U+001F, U+007F..U+009F) either.

*Informative note.* `panpak` reports a bad `app.id` as `PANPAK-E0006` and any
other bad field as `PANPAK-E0007` (docs/ERRORS.md).

### 3.1.2 Launch fields and home paths [NORMATIVE]

**`[launch]`.** `args` is a list of strings put before the arguments the user
gives; `env` is a table of variable names and string values added to the
environment of the app. The runtime passes `args` to the executable as a vector:
there is no shell and no word splitting. In every `args` item and every `env`
value, the text `${NAME}` is replaced by the private folder of the app
(§9.1) when `NAME` is one of:

```
XDG_CONFIG_HOME  XDG_DATA_HOME  XDG_STATE_HOME  XDG_CACHE_HOME  TMPDIR
```

Any other `${...}`, and an unterminated `${`, make the manifest invalid; a `$` not
followed by `{` is plain text. A value has at most 4096 bytes and no control
character. A variable name matches `[A-Z_][A-Z0-9_]*` (at most 128 bytes). These
names MUST NOT be set, because they change how code is loaded or what the
sandbox protects, or because the runtime sets them itself:

```
LD_*  PANPAK_*
PATH  HOME  XDG_RUNTIME_DIR  PYTHONPATH  PYTHONHOME  PERL5LIB  NODE_OPTIONS
ELECTRON_RUN_AS_NODE  GIO_MODULE_DIR  GTK_MODULES  GTK_PATH  QT_PLUGIN_PATH
XDG_CONFIG_HOME  XDG_DATA_HOME  XDG_STATE_HOME  XDG_CACHE_HOME
XDG_CONFIG_DIRS  XDG_DATA_DIRS  TMPDIR  SQLITE_TMPDIR
```

**`permissions.home_paths`.** An app that insists on a fixed place in the home
folder can ask for it: a list of tables with `path` and `access`. This is the last
resort: prefer `launch.args` or `launch.env` to point the app at its private
folders. `path` is relative to the home folder: printable ASCII (%x20-7E), no
leading or trailing `/`, no empty, `.` or `..` segment, at most 4096 bytes. `access`
is `ro` or `rw`. A path appears once. These are refused:

- the home folder itself (`.` or an empty path), `.config`, `.local`,
  `.local/share` and `.cache` (the broad folders);
- any path equal to, below, or containing one of these protected paths:

```
.config/autostart  .config/systemd  .config/environment.d  .local/bin
.local/share/applications  .local/share/nautilus  .local/share/nemo
.local/share/kio  .config/panpak  .local/share/panpak  .cache/panpak
.config/mimeapps.list  .config/git  .gitconfig  .config/fish  .config/nvim
.vimrc  .vim  .emacs  .emacs.d  .config/i3  .config/sway  .config/hypr
.config/openbox  .config/kitty  .config/alacritty  .xinitrc  .xsession
.xsessionrc  .xprofile  .Xresources  .bashrc  .bash_profile  .bash_login
.profile  .zshrc  .zprofile  .zshenv  .pam_environment  .ssh  .gnupg  .pki
.password-store  .local/share/keyrings  .mozilla  .config/google-chrome
.config/chromium  .netrc  .git-credentials  .config/gh  .docker  .kube
.aws  .cargo  .npmrc
```

The protected list is incomplete by nature: it names places that run code at
login or hold credentials, and a Writer SHOULD NOT ask for any other place of that kind.
At start, the runtime MUST refuse to run if the path, or any folder above it
inside the home, exists and is a symbolic link. For `rw`, a missing folder is created
and an existing file is an error; for `ro`, a missing path is skipped. The access
is granted by Landlock to the folder opened at start (§9.1).

### 3.1.4 User folders and URL schemes [NORMATIVE]

**`permissions.xdg_dirs`.** A list of tables with `name` (`music`, `documents`, `pictures`,
`videos` or `download`) and `access` (`ro` or `rw`), each `name` at most once. It grants the
folder the user has chosen for that purpose, which the app cannot know (it is not in `HOME`
under a fixed name). It does not change `home_paths`.

*Finding the folder.* `panpak install` and `panpak update` MUST find the folder outside the
sandbox, in `$XDG_CONFIG_HOME/user-dirs.dirs` (`~/.config/user-dirs.dirs`). The parser is strict about
each line and tolerant about the file: it skips what it does not understand, one line at a time. The file is at most 16 KiB (a larger one is not
read). A blank line and a line that starts with `#` are ignored. A line `XDG_<KEY>_DIR="<value>"` with `<KEY>` one of `DESKTOP`, `DOWNLOAD`,
`TEMPLATES`, `PUBLICSHARE`, `DOCUMENTS`, `MUSIC`, `PICTURES`, `VIDEOS` names that folder (at most 600 bytes per line, no control character). A line with another
key (`PROJECTS`, written by xdg-user-dirs 0.19, or one that a later version adds) is ignored and its folder is never granted; a line that is not understood, or a known key
with a bad value, gives that one folder no value (`install` and `update` say why) and does not touch the others; a key written twice is dropped
(which of the two is meant is not guessed). `<value>` is
`$HOME`, `$HOME/<path>`, or the absolute path of the home folder followed by `/<path>`; it
contains no quote, backslash, backquote or other `$`. A trailing `/` is dropped. If the file
does not exist, the folder is `Music`, `Documents`, `Pictures`, `Videos` or `Downloads` in
the home folder. If the file exists and does not name the folder, or names the home folder
itself, the folder is not granted. The path found is relative to the home folder and MUST
pass the rules of `home_paths` (§3.1.2: not broad, not protected, no `..`, printable ASCII) and be at
most 400 bytes; no part of it may be a symbolic link and every existing part must be a folder.
A folder that is refused is not granted and `install` and `update` MUST print a warning that
says why.

*Pin.* `install` and `update` MUST print each folder found (`music: ~/Music (rw)`) before
asking for confirmation, and store `name=path` lines next to the pinned key (`apps/<id>/xdg-dirs`).
At every start the runtime MUST find the folder again in the same way and grant it only if the
result equals the pin and no part is a symbolic link; otherwise it MUST NOT grant it and MUST print a
warning that says to reinstall. An app that is run without being installed gets no user folder.
An `rw` folder is granted for reading and writing, an `ro` folder for reading; the folder is
not created.

*Folders seen by the app.* When the runtime writes `$XDG_CONFIG_HOME/user-dirs.dirs` for the app
(whenever the manifest has `xdg_dirs`) the file has a first line with `X-Panpak-Generated`, the granted folders at
their real path, and every other key at `$HOME/`, which GLib, Qt and `xdg-user-dir` read as "not
available". A file without that line is the user's and is left alone. In the isolated view
(§9.2) the home folder is the private home of the app: it holds the app's own files, the links of the runtime to what is
mounted for it (the granted folders among them, §9.2, "Mount points"); without the view the listing right is never given.

**`desktop.schemes`.** URL schemes the app registers. Each is 1 to 32 bytes, starts with a
lowercase letter and has only lowercase letters, digits, `+`, `.` and `-`. These are refused:
`http`, `https`, `file`, `ftp`, `ftps`, `sftp`, `ssh`, `mailto`, `javascript`, `data`,
`about`, `blob`, `ws`, `wss`, `chrome`, `view-source`, `vbscript`, `ms-msdt`,
`search-ms`, `x-scheme-handler`. `install` MUST show the schemes, and writes them into the
desktop entry as `MimeType=x-scheme-handler/<scheme>;` with `Exec=` the launcher, `--panpak-from-desktop` (§3.1.14) and `%U` (the
address arrives as an argument of the launcher). It then runs `update-desktop-database` on the
folder of the entry, when the tool exists at `/usr/bin` or `/bin`; a failure is only a note.

**`desktop.mime_types`.** The file types the app opens, written into the same `MimeType=` line after the
schemes, so that the desktop offers the app in "Open with" for those files. At most 128 items, each
`type/subtype` of lowercase letters, digits, `+`, `.`, `_` and `-` (at most 100 bytes), each at most once.
These are refused: `x-scheme-handler/*` (use `desktop.schemes`), `inode/*`, `application/x-panpak`,
`application/x-desktop`, `application/x-executable`, `application/x-sharedlib`,
`application/x-pie-executable` and `application/x-shellscript`. The field only makes the app a candidate:
it does not give the app access to any file (the file dialog and `panpak open` do). The package does not choose the
default app, but a desktop that has no default for a type for the user may take the first entry it finds, and an entry in
the user's own folder comes first (seen on GNOME: `text/plain` went to the panpak Text Editor): the user changes it in the
settings of the desktop. `convert` and `build` copy the types of the original
`.desktop` file (the types that are refused are listed in a note, and the schemes are not copied).

### 3.1.5 Bus permissions and the window class [NORMATIVE]

These fields are used only when the filtered session bus (§9.5) is active.

**`permissions.notifications`** (boolean). Lets the app show desktop notifications: the notification
portal (`org.freedesktop.portal.Notification`) and the methods `Notify`, `CloseNotification`,
`GetCapabilities` and `GetServerInformation` of `org.freedesktop.Notifications`. The signals of that
older service (`ActionInvoked`, `NotificationClosed`) are broadcasts that every client on the bus
can see; the runtime MUST NOT forward them (measured on GNOME Shell: `NotificationClosed` is sent with no destination). Of the notifications of that service the app reaches only its own (§9.5). Actions
are delivered only by the portal.

**`permissions.tray`** (boolean). Lets the app put an icon in the notification area: it may talk to
`org.kde.StatusNotifierWatcher`. The runtime MUST NOT let the app own any `StatusNotifierItem` name for this
permission, and MUST NOT use a wildcard. An app that cannot own such a name registers the icon with the unique name of
its connection (measured with Chromium and Qt 6), which the host can read and activate through the filter.

**`permissions.mpris`** (boolean). The app is a media player: the runtime owns the one name
`org.mpris.MediaPlayer2.panpak.<id>` (the id with each `.` and `-` written `_`) on the host bus for it, and the media keys and the shell's media
widget reach the player through it (§9.5). The app never owns a name on the host bus.

**`permissions.gvfs`** (boolean, default false; a critical field). The app may use the file services of the system (GVfs): network locations (`sftp://`, `smb://`, `https://` through GIO), shared folders and
connected drives. The runtime lets the app's calls to the names `org.gtk.vfs` and `org.gtk.vfs.*` through to the session bus of the host, as `--talk-name=org.gtk.vfs.*` does for Flatpak (calls, replies and
signals; the app owns none of those names), and opens the folder of the sockets that the daemon makes for the mounts (`$XDG_RUNTIME_DIR/gvfsd`) for reading and writing, after making it (mode 0700, owned by the user) when it is not there yet: the daemon starts on request, and an app that is the first to use GVfs in the session would otherwise find no folder to open, and the mounts with sockets of their own (`sftp://`, `smb://`) would fail (the daemon accepts a folder that exists; a link, a file or a folder of another user in that place is not opened); the FUSE tree `$XDG_RUNTIME_DIR/gvfs` (the mounts of the session as paths of files, made by `gvfsd-fuse`) is opened too, for reading and writing, as Flatpak does with `--filesystem=xdg-run/gvfs`: it is put in the isolated view (§9.2) as a bind mount and gets a Landlock rule. The runtime MUST NOT make it. It MUST open it only when it is the mount point of a FUSE file system that the user mounted, read from `/proc/self/mountinfo` (the fields `user_id=` and the type `fuse*`; the last line for the path counts), and MUST NOT `stat` or resolve (`canonicalize`) it in the process that starts the app (an open with `O_PATH`, which the rule of Landlock needs, does not wait and is allowed; measured in `docs/COMPATIBILITY.md`), because the stat of the root of a stuck FUSE mount waits for its daemon and cannot be ended (this includes the folders that are resolved to share the files given on the command line: the root of a FUSE mount is not among them). It MUST find out that the mount answers with a `stat` made by a child process that it does not wait for longer than half a second; a mount that does not answer (a stuck daemon, or a dead one whose mount was left behind and says "Transport endpoint is not connected") is left out, the app starts without it, and the runtime says so on standard error; a link, a file, a plain folder or a mount of another user in that place is not opened. The tree is opened at the start of the app: **an app that starts when `gvfsd-fuse` has not mounted it has no FUSE paths until its next start**. A daemon that stops answering **between** that check and the `stat` that bubblewrap makes for the bind (a window of a few milliseconds) can still delay the start of the app (the same limit as Flatpak's `xdg-run/gvfs`; `docs/COMPATIBILITY.md`). Without the permission those names, the folder of the sockets and the FUSE tree stay closed (§9.5). It weighs as the whole home folder: through GVfs the app can read and change any file that the user can, also
outside its sandbox (`file://`), so `install` and `update` MUST show it as a high risk, with the sentence "It can reach network locations, shared folders and connected drives, and through them read and change
all your files. This way it might start programs outside the protection.", MUST count it as a new permission when an update adds it, and MUST NOT tell the person that the app cannot see their personal files. A system without GVfs gives the app nothing
more and nothing less than before; `panpak doctor` says whether GVfs is installed. An app without the permission (and without a session bus of its own in `sockets_allow`, which is not filtered) cannot reach GVfs, so in the view the runtime MUST set `GIO_USE_VFS=local` for it (§9.1), unless `[launch]` `env` sets the name: GIO then uses the local files only and its GVfs module does not open the session bus in every process of the app for a conversation that the proxy refuses (measured in `docs/COMPATIBILITY.md`). Local files and the trash of the private data folder (`g_file_trash`) work with it, and so do the answers of the file chooser of the portal; an app with the permission does not get the variable.

**`permissions.printing`** (boolean, default false; a critical field). The app may print on the printers that are set up on this computer (the queues of
the cupsd of the system) and read them and their options. The runtime MUST put a socket of the router of the private bus (§9.5) at `/run/cups/cups.sock` in the
view, where libcups looks first, and MUST NOT give the app the socket of cupsd itself. The router MUST read every request on it as untrusted data and MUST pass on to
cupsd only these: a `POST` to `/`, `/printers/<name>` or `/classes/<name>` whose IPP operation is Print-Job, Validate-Job, Create-Job, Send-Document,
Get-Printer-Attributes, CUPS-Get-Default, CUPS-Get-Printers or CUPS-Get-Classes, and a `GET` of `/printers/<name>.ppd` or `/classes/<name>.ppd`. Nothing of a request
MUST reach cupsd before the operation and the attributes are read (the request line, the headers, the first 8 bytes of the body and its attributes up to the
end-of-attributes tag, at most 1 MiB, else HTTP 413). The attributes MUST be read as libcups reads them: the end-of-attributes tag counts only outside a
collection, and a tag or a group inside a collection, a member with a name, a `memberAttrName` outside a collection, an `endCollection` with a name or a value or outside a
collection, a `begCollection` with a value, more than 8 levels of collections, an extended value tag (`0x7f`) and an attribute name with a NUL byte (libcups would read the name only up to it) MUST be refused. The attributes MUST begin with the operation group, and the router MUST refuse any group other than operation, job
and document attributes, a subscription group included (with one, cupsd would send notices of the job to an address chosen by the app, over the network for
`rss://`). cupsd takes the owner of a job from the first attribute `requesting-user-name` of a request that has no authentication, in whatever group:
the router MUST take out every attribute outside a collection named `requesting-user-name` or `job-originating-user-name`, names compared ignoring ASCII
case as libcups compares them (with all its values), and MUST put one, `requesting-user-name` with the name of the user, at the end of the operation attributes. The name is the stub's: the entry of its uid in the user database, else `USER` or `LOGNAME`, 1 to 255 bytes
without control characters; with none, the router puts no name (cupsd then says "anonymous"). The headers that reach cupsd MUST be the router's own
(`Host`, `Content-Type`, `Content-Length` or `Transfer-Encoding: chunked`), so `Authorization` and every other header of the app stay in the router, and the router answers
`Expect: 100-continue` itself. A refused request MUST be answered before the connection is closed, because libcups 2.4.7 reports a closed connection as a success (2.4.16 and 2.4.19 say "Broken pipe"): an
operation that is not in the list with the IPP status `client-error-forbidden`, a request that is not well formed with HTTP 400, a method or a path that is not in
the list with HTTP 403, a refused attribute group with `client-error-forbidden`. The router MUST refuse a lone CR or LF, a line longer than 1024 bytes, more than 32 headers, a header that matters given twice, both
`Content-Length` and `Transfer-Encoding`, a transfer coding other than `chunked`, a chunk with extensions or larger than 16 MiB, trailers, and a `Content-Encoding`
other than `identity`. A request that has started and from which nothing comes for 30 seconds, or whose request line, headers and attributes have not all come 30 seconds
after their first byte, MUST be answered with HTTP 408 and closed; when cupsd cannot be reached
the app MUST be answered at once with HTTP 503. The cupsd is the socket named by `CUPS_SERVER` in the environment of the stub when it is a path, else
`/run/cups/cups.sock`; when `CUPS_SERVER` is a path, the app gets `CUPS_SERVER=/run/cups/cups.sock`. A manifest that lists the socket of cupsd in `sockets_allow`
gets that socket and no filter. The app cannot see the print queue, cancel a job (its own included), or add, change or remove a printer; a printer that libcups finds on
the network but that is not set up is not one it can use (`panpak doctor` names them). `install` shows the permission as normal, with the sentence "Print on the printers
set up on this computer", and asks nothing for it; an update that adds it counts it as a new permission. `convert` declares it among the default permissions of a conversion (§7.9); before 2026-12-18 it declared it when a file of the tree is libcups or an
ELF file of the tree needs it. The reasons and the comparison with Flatpak are in `docs/PRINTING.md`.

**`permissions.remote_desktop`** (boolean, default false; a critical field). The app may control the keyboard and the mouse (pointer and
touch) of the computer, in every app, through the remote desktop portal (`org.freedesktop.portal.RemoteDesktop`, §9.5). It is for apps that
let this computer be controlled: remote assistance (RustDesk, for example) and automation. A client that connects to another computer does
not need it. The first time, the system shows its own window and the person allows the session; the person may let the system remember the
choice, and then the app can start a session with no one at the computer. The runtime does not refuse that request (as Flatpak does not):
without it, control of a computer with no one in front of it would not exist. Only the portal is opened: no device file (`/dev/uinput`), no
socket and no other interface. `install` and `update` MUST show it as a high risk with the sentence "Can control the keyboard and mouse of
the computer. The first time, the system asks you; if you choose to remember it, the app can connect even when you are not at the
computer.", and MUST count it as a new permission when an update adds it. *Not implemented yet:* a Reader of today does not know the key and
refuses a package that has it with "update panpak" (§3.1.9).

**`permissions.devices`** (list of one to four different strings; absent means none). The categories of devices that the app is for. The boolean of the test versions is gone: a
Reader MUST refuse a package whose `devices` is not a list, an empty list and a repeat (a malformed field), and MUST refuse with "update panpak" a name that it does not
implement, which includes the names `input` and `usb`, which are reserved for categories that will give access to device files and do nothing now. The categories defined are
`gamepad` and `camera`. Each of them lets the app open the uevent socket of netlink (`socket(AF_NETLINK, ..., NETLINK_KOBJECT_UEVENT)`),
the way libudev, SDL and Chromium hear of a game pad, a camera or another device that is plugged in or removed (§9.8). Without any category the call returns `EPROTONOSUPPORT` and
the app starts all the same, without hot-plug notices. The notices carry the names and the numbers of every device of the machine that comes or goes (disks and network
cards too), whatever the category, so they are shown at the level Attention, with the categories named in the sentence.

`gamepad` gives nothing more: no device file of a game pad is in the view.

`camera` means **the camera of the computer**. In this version it gives two ways to it more:
- the camera portal, `org.freedesktop.portal.Camera` (§9.5);
- the video capture devices of the host, as programs that use V4L2 open them (Chromium does by default). At each start the runtime asks
  every `/dev/video*` character device for its capabilities (`VIDIOC_QUERYCAP`, the device capabilities when the driver gives them) and puts
  in the isolated view only the nodes that capture video and do nothing else: `V4L2_CAP_VIDEO_CAPTURE` or `V4L2_CAP_VIDEO_CAPTURE_MPLANE`,
  and none of the bits of a side that sends out: `V4L2_CAP_VIDEO_OUTPUT`, `V4L2_CAP_VIDEO_OUTPUT_MPLANE`, `V4L2_CAP_VIDEO_M2M`,
  `V4L2_CAP_VIDEO_M2M_MPLANE`, `V4L2_CAP_VBI_OUTPUT`, `V4L2_CAP_SLICED_VBI_OUTPUT`, `V4L2_CAP_VIDEO_OUTPUT_OVERLAY`, `V4L2_CAP_RDS_OUTPUT`,
  `V4L2_CAP_MODULATOR`, `V4L2_CAP_SDR_OUTPUT` and `V4L2_CAP_META_OUTPUT`; they get the
  Landlock rights to read and write them and, from Landlock V5, the device ioctl right (§9). Nodes that output video (also those that both
  capture and output, through which the app could become the source of a camera that other apps read), the encoders and decoders, the
  `/dev/media*` nodes, a link, and a node that cannot be opened or asked are left out. A virtual camera that shows only its capture side (as
  v4l2loopback with `exclusive_caps=1` while its producer is attached) is given as a camera; one that shows both sides is not. **Known limit:**
  such a node shows what it is at the moment of the start; if its producer detaches while the app runs, the node shows its output side again,
  and the app, which keeps the node, can become the producer of the virtual camera that other apps read (THREAT-MODEL.md, KL-40). A Flatpak
  app with `--device=all` has the same node, and every other node of `/dev`. A camera
  plugged in after the start is not in the view until the next start. With such nodes the `/dev` of the view (its own minimal one, §9) can be
  listed: programs find the cameras by listing it.

`audio` does not give the cameras: it gives only the socket of the PulseAudio protocol, which carries sound and no video (§9.2). The native
socket of PipeWire does give them, without this category; an app gets it only by naming it in `sockets_allow`, with a permission of its own
at the level High risk (§9.2, THREAT-MODEL.md KL-30).

The person is not always asked before the camera is used: a program that opens the device is never asked, and xdg-desktop-portal before 1.21
gives the camera to an app outside Flatpak and Snap without a question. So the permission is the consent (the native socket of PipeWire,
which also gives the cameras, is a permission of its own, §9.2): `install` and `update` MUST show it
as its own permission, at the level Attention (the level of the microphone of `audio`), with the sentence "It can use the camera
without asking each time." under the name "Camera", and MUST count it as new when an update adds it. The microphone stays with
`audio`. A way to reach the camera that is added later (another kind of device file, another service) belongs to this category and is a new
runtime policy, not a new meaning (§2.1). Access to the device files of another kind is added only with a category of its own and an app of
the harness that uses it (`input` and `usb` are reserved for that).

**`permissions.dbus_own`** (list of strings, at most 8, each at most once). Before step 13p: names the app may own
on the session bus besides its own `app.id`. Since 13p every name the app takes is on its private bus (§9.5) and none is on the host bus, so the
field has no effect; it is still validated, but it is not a permission any more: `install` and `update` do not show it and do not ask about it. Each is a D-Bus well-known name of at least three
elements (`[A-Za-z_][A-Za-z0-9_]*` separated by `.`, at most 255 bytes), with no `*`. A name is refused
by `pack`, `install`, `update` and the verifier when it is, or is below, one of these: `org.freedesktop`,
`org.gtk`, `org.gnome.Shell`, `org.gnome.SessionManager`, `org.gnome.Mutter`, `org.gnome.SettingsDaemon`,
`org.gnome.keyring`, `org.gnome.evolution`, `org.gnome.OnlineAccounts`, `org.gnome.ScreenSaver`, `org.a11y`,
`ca.desrt.dconf`, `com.canonical`, `com.ubuntu`, `org.ayatana`, `org.ibus`, `org.fcitx`, `org.mpris`,
`org.xfce`, `org.mate`, `org.cinnamon`, `org.pantheon`, `org.lxqt`, `org.bluez`, `net.hadess`, `org.pulseaudio`,
`org.PulseAudio1`, `org.pipewire`, `fi.w1`, `com.system76`, `com.redhat`, `org.fedoraproject`, `org.opensuse`,
`org.cups`. Names that start with `org.kde.` are accepted only as `org.kde.<word>` with `<word>` in lower
case letters and digits that equals the last element of `app.id`, `app.name` or the file name of `app.entry`, with
letters and digits only and lower case (KDE applications register that name for single instance). The same list applies to the
app's own id: an id below a listed family is not owned on the bus. `install` and `update` MUST show each name and
count a name that the installed version did not have as a new permission.

**`desktop.wm_class`** (string, 1 to 100 bytes of `A-Z a-z 0-9 . _ + -` and inner spaces, none at either end). The class the app sets on its windows
(Wayland `app_id` or X11 `WM_CLASS`). `install` and `update` write it as `StartupWMClass=` in the desktop entry,
which is how the desktop groups the windows under the entry. Without it the entry has no `StartupWMClass`.

**`desktop.icons`** (array of at most 6 strings, each a relative path to a `.png` file, no duplicates). The icons of the app in the
menu. In the `panpak.toml` that `pack` reads they are the *sources*: regular files of the tree (same path rules as `app.entry`; a path that goes
through a link is not a regular file of the tree and is refused). `pack` reads them, cleans them (below) and adds the result to the package as
generated entries `.panpak/icons/<side>.png`, where `<side>` is the side of the image; of two sources with the same side the first one stays, and
at most 6 sizes are kept, the largest first. The manifest that `pack` signs lists those generated paths, not the sources, so in an installed
package `desktop.icons` always points below `.panpak/icons/`. **The icon that a package gets** is chosen when the package is made, by one rule for
`pack` and `convert`: (1) a PNG of the author of at least 256 pixels, as it is; (2) else an SVG of the author (`.svg`, `.svgz`), or a PNG that a package cannot hold (for example of 16 bits, or not square),
drawn into a PNG of 512 pixels, centred on a transparent ground and never stretched; (3) else a smaller PNG of the author; (4) else none. So in the `panpak.toml` that `pack` reads, `desktop.icons` may also name
`.svg` and `.svgz` files; in the signed manifest every path ends in `.png`. The tool says which icon the package got. A picture that cannot be used does not stop the package; a path with no file, or a file of more than 4 MiB, does. `panpak build` draws the `icon_svg` of a recipe
in its build image, with the tool pinned there, and gives `pack` the PNG files. What draws is the image library
of the system where the package is made, so **the bytes of a drawn icon, and with them the package, can differ between systems**; on one system the same input gives the same package. `pack` also takes icons from its caller in memory (`panpak convert` does this) and
never writes them to the tree. `install` and `update` check each file again before anything is written, and refuse the package if one fails.
A file in a package MUST be a PNG of at most 256 KiB whose chunks are all in this list: `IHDR` (first, 13 bytes), `PLTE`,
`tRNS` (each at most once, before the image data), `IDAT` (together) and `IEND` (last, nothing after it); every chunk
checksum MUST be right. Real PNG files carry other chunks (text, colour profile, gamma, resolution, time, background, animation),
so `pack` and `convert` clean the icons first with one deterministic function: the signature, then `IHDR`, `PLTE`, `tRNS`, every
`IDAT` and `IEND` copied byte for byte in the order of the file, and no other chunk; the image data and the pixels are not
touched, and `tRNS` is kept so that the transparency stays. Each chunk of the input, also a dropped one, MUST have a right
checksum. The tool prints which chunks it removed from which icon. The file in the tree is not changed by `pack`; the package holds
the cleaned file. A reader (`install`) does not clean: it accepts only a file that is already in this form. The image is square, 16 to 1024 pixels on a side, 8 bits per channel, colour type 0, 2, 3, 4 or 6, not interlaced,
and the inflated image data is exactly `height * (1 + width * channels)` bytes, each row starting with a filter type from 0 to 4,
with nothing after the end of the zlib stream. SVG and every other format are refused in a package. The file stays as it is in the tree (never
re-encoded), and nothing is copied: the entry says `Icon=<store>/apps/<id>/icon.png`, a link that the runtime keeps pointing (relative to its folder, replaced by one rename) at one PNG file of the installed tree
(`<store>/trees/<root>/...`), so that the entry is the same for every version: of the files
named by `[desktop] icons`, the one with the largest side, and of two with the same side the first in the list; only a regular file reached without a link, of
at most 256 KiB, whose header says a square PNG of 16 to 1024 pixels, counts; an SVG is never chosen. An app with no usable icon gets
`<store>/apps/<id>/icon.svg`, a coloured square with the initial of its name that `install` writes: only a letter of a fixed table and a colour taken from the id go into it, and
it is never in a package. `install`, `update`, `rollback` and `repair` point the link and write the entry atomically after `current` names the version. This is behaviour of the
program, not of the package. **Earlier copies:** panpak versions before this one copied the icons to
`~/.local/share/icons/hicolor/<S>x<S>/apps/panpak.<app.id>.png`; at the first `update`, `repair` or `remove` the files with that name whose bytes are an icon of
a version that the store still names are taken away, and nothing else in that folder is touched.

The desktop entry is `panpak.<app.id>.desktop` (not `<app.id>.desktop`): the portals know the app as `panpak.<app.id>` (§9.5)
and look for the entry of that name, and the prefix keeps the entry apart from the Flatpak or distribution entry of an
app that has the same upstream id. `install` and `update` MUST remove `<app.id>.desktop` when panpak wrote it
(it has the `X-Panpak-App-Id` marker or the `Exec` line panpak writes) and MUST leave it when it did not.

*Content of the entry.* The entry is made from a fixed template, never from a `.desktop` file of the package. The package
contributes `Name` (`app.name`, escaped as a Desktop Entry string), `StartupWMClass` (`desktop.wm_class`) and the
`x-scheme-handler/<scheme>` items of `MimeType` (`desktop.schemes`) and the other items of `MimeType` (`desktop.mime_types`); everything else is fixed or derived from the store:
`Type`, `Exec` (the launcher, with `--panpak-from-desktop %U`), `Icon`, `Terminal`, `Categories`, `Actions` and the group `Uninstall`
(`Exec` is `<store>/bin/panpak remove --ask <app.id>`, §9.6), and the two keys `X-Panpak-Desktop-Version` and
`X-Panpak-App-Id`. No other key is ever written (`TryExec`, `Path`, `DBusActivatable`, `X-GNOME-Autostart-*`, `Hidden`,
`NoDisplay`, `OnlyShowIn`, extra actions or any other `MimeType`).

*Version of the entry.* `X-Panpak-Desktop-Version=<n>` is the second line of the entry; the launcher carries the same number in
`# X-Panpak-Desktop-Version: <n>`. A runtime that starts an installed app reads the first 128 bytes of its entry. If the version
is there and is not lower than its own, it does nothing. Otherwise (lower, or not inside the 128 bytes) it reads the whole file,
and only if the file is a regular file that panpak wrote for this app (same marker as above) it rewrites the launcher and then the
entry, each through a temporary file, `fsync` and `rename`. It never creates a missing entry, never touches a link or a file that
is not its own, and a failure never stops the start.

### 3.1.6 Environment of the tree [NORMATIVE]

**`[env]`** (table of strings, at most 16). Variables that point the app at files of its own tree. Without it a program that needs `GSETTINGS_SCHEMA_DIR`
or `QT_PLUGIN_PATH` needs a shell script as its entry, which works the path out from where it is: code that nobody reviews. Here a value is data.

- A name MUST be one of the table below; any other name is refused (`PANPAK-E0007`), and in particular `LD_*`, `PANPAK_*`, `PATH`, `HOME`,
  `XDG_RUNTIME_DIR` and the private folders of §9.1, which change how code is loaded or what the sandbox protects, or which the runtime sets itself.
- A value is one of three kinds. *Path*: `${PANPAK_ROOT}/` and a relative path. *Path list*: up to 8 paths of that kind separated by `:`.
  *Word*: one of the words listed for the name. `${PANPAK_ROOT}` is the folder of the package tree. The relative path MUST NOT be empty, MUST NOT have an
  empty, `.` or `..` segment, a control character, `:` or `$`, and is at most 512 bytes. An absolute path, any other variable and a value that leaves the tree are refused.
- `pack` also refuses a path that is not in the tree. `install`, `update` and the runtime check the table again.
- The runtime sets each variable in the environment of the app, with `${PANPAK_ROOT}` replaced by the tree. A path list for `XDG_DATA_DIRS` goes in front of what
  the runtime would have set; the other variables replace it.

| Name | Kind | Why it is allowed |
|---|---|---|
| `XDG_DATA_DIRS` | path list | icon themes, MIME data, schemas and data folders of the toolkits and the app |
| `GSETTINGS_SCHEMA_DIR` | path list | the compiled GSettings schemas |
| `GDK_PIXBUF_MODULE_FILE` | path | the cache of the image loaders (the modules are named by file name in it and found through the library path; list them in `abi.needs`) |
| `GDK_PIXBUF_MODULEDIR` | path | the folder of the image loaders |
| `GIO_EXTRA_MODULES` | path list | GIO modules the app ships |
| `GTK_PATH`, `GTK_IM_MODULE_FILE` | path list, path | GTK modules and input methods the app ships |
| `QT_PLUGIN_PATH`, `QML_IMPORT_PATH`, `QML2_IMPORT_PATH` | path list | Qt plugins and QML modules |
| `GST_PLUGIN_PATH` | path list | GStreamer plugins the app ships |
| `TERMINFO_DIRS` | path list | the terminfo entry of a terminal emulator |
| `XCURSOR_PATH` | path list | cursor themes the app ships |
| `GSETTINGS_BACKEND` | `keyfile`, `memory` | settings in a file of the private config folder, because dconf is not reachable from the sandbox |
| `GDK_BACKEND` | `wayland`, `x11`, `wayland,x11`, `x11,wayland` | the display protocol of GTK |
| `SDL_VIDEODRIVER` | `wayland`, `x11`, `wayland,x11`, `x11,wayland` | the display protocol of SDL |
| `QT_QPA_PLATFORM` | `wayland`, `xcb`, `wayland;xcb`, `xcb;wayland` | the display protocol of Qt |
| `GTK_A11Y` | `none` | no accessibility bus (the filtered bus does not carry it) |
| `ELECTRON_OZONE_PLATFORM_HINT` | `auto`, `wayland`, `x11` | the display protocol of Electron |

Every path stays inside the tree, so what is loaded is what the signed package contains and nothing else. A package with an `[env]` table that is run by an older runtime
is run without it (readers ignore what they do not know): a package that cannot work without it SHOULD carry `[runtime] min_runtime` of a runtime that reads it (see the open point in docs/SOURCE-BUILD.md).

### 3.1.7 Provenance of a build from source [NORMATIVE]

**`[provenance]`** is written by `panpak build` and refused by `pack` in an input file written by hand. It says how the package was made, and `install` shows it:
`source` (`git <url> @ <commit>` or `url <url> sha256 <hex>`), `image` (the name of the build image, the digest of its manifest and the date of the package snapshot) and `image_deps`: the
dependencies that were taken from the build image instead of being built from the source that the author pinned (`name`, the image `package`, and the `version` found), and `deps`: the libraries that the recipe built from a pinned archive (`[[build.deps]]`), each as `<name> url <url> sha256 <hex>`. A reader MUST ignore a
`[provenance]` it cannot use. It carries no measurement that changes from one build to the next (the peak memory of a build is not in it): the same inputs give the same bytes.

### 3.1.8 Programs the app writes [NORMATIVE]

**`permissions.exec_written`** (boolean, default false). By default the runtime grants no right to execute on anything the app can write: its private home (§9.1), its cache, `/tmp`, `/var/tmp`, its `/dev/shm`, the folders granted by `xdg_dirs` and `home_paths`, and the parent folder of a file opened with write and rename. A program that the app wrote there (a downloaded updater, a plugin binary, a unpacked helper, a build result) is refused by `execve` with `EACCES`, whatever its mode bits say. The tree of the app, the system folders and the read-only places keep their right to execute. With `exec_written = true` the rights of those folders include execute. Install shows it, at the level Attention, as "Downloaded programs": "It can run programs that it downloads."

Limits, stated here so that nobody reads more in the rule than it gives:

- It is a rule of Landlock, which has no right for `mmap(PROT_EXEC)`: an app can still map a file it wrote as executable code (a plug-in loaded with `dlopen`, a JIT cache on disk), and it can run code from memory. The rule stops a program being started from a written file; it does not stop code from being loaded from one. The seccomp filter does not police `mmap` either.
- The loader of the system is a program of the system: `/lib64/ld-linux-x86-64.so.2 ./program` loads a written program that uses shared libraries, and it runs. A program that runs past the rule in one of these ways has the same limits as the app: the rule is not a boundary.
- An interpreter is not a program written by the app: `sh script`, `python file.py` and `node app.js` read the written file as data and run. The rule is about the file that `execve` opens.
- Landlock tells nobody when it refuses an `execve`. When the app ends with an error after it wrote a program file in its private folders, the outer stub writes one line in the log that names the file and who can allow it: the author (`exec_written`), or for a converted app the person, with the command (a hint, not a proof; the outer stub exists only when the app runs in the isolated view). `panpak trace` (step 13t) is to name the refusal itself.
- Without the isolated view (no bubblewrap) the rule is the same: it is a Landlock rule. What changes is which folders the app can write: there is no private `/tmp`, so `/tmp` of the machine is writable and is covered by the same rule, and the hint of the outer stub is not given.

**The choice of the person, for a converted package** (`[origin]`). Its author did not write the manifest, so the person MAY allow the same right for that app: `panpak allow-own-programs <id>` asks (no is the default) and `--undo` takes it back. The
choice is the regular file `apps/<id>/own-programs` in the store, outside what the app can write (except for KL-33 of THREAT-MODEL.md). The runtime reads it only for a start of the installed app, and then reads the manifest as `exec_written = true`; the signed manifest does not change. It
is off after an install, whatever its options; it holds from the next start; an update keeps it, also another conversion signed with the same key, and `panpak remove` takes it away with the folder. In protected mode (§3.1.10) it has no effect. For a package that is not converted the command refuses:
only its author can ask.

### 3.1.9 The `[format]` table [NORMATIVE]

`[format]` says what a reader must understand to read the package. It is REQUIRED, written by `panpak pack` (an author does not write
it; `pack` refuses an input that has one), and closed: a key not listed here refuses the package, and a key added later comes with a
higher `min_panpak`. A package without it was made before the table existed (a test version of panpak); a Reader refuses it with
`PANPAK-E0011` ("make it again") before it checks the signature, so that it is not told that its signature is wrong.

| key | type | meaning |
|---|---|---|
| `min_panpak` | integer ≥ 1 | the level of the manifest that a reader needs. This format is level 1. It goes up only when the **meaning** of something that exists changes; a new field that changes what is safe does not need it, it is named in `critical`. A Reader with a lower level refuses (`PANPAK-E0002`, "update panpak"). It is a separate number from `[runtime].min_runtime`, which is about the behaviours the runner must have |
| `critical` | list of strings | the fields of the manifest that change what is safe and that the package uses, as `section.key` (`permissions.network`, `launch.env`) or `env`. Every key used in a critical section is listed, `runtime.stub_hash` among them. The list is **derived**: whoever signs a manifest makes it again from the manifest and the table of sections below (`pack`, `convert`, `build`, and every tool that edits a manifest and signs it again), and nobody writes it by hand; a list that was there before is replaced. A Reader that does not know one of the paths refuses (`PANPAK-E0002`, "update panpak"): it would otherwise run the app with less confinement than the author declared. A Reader also checks that the list is **complete** for the fields it knows: a manifest that uses a field of a critical section that the list does not name is malformed and is refused (`PANPAK-E0012`), so a restricting field added after `pack` and signed with the old list cannot hide from an older Reader. At most 256 entries of at most 64 characters of `a-z 0-9 _ .` |
| `compression` | `"zstd"` | how the chunks and the index are compressed. Critical by definition: a Reader that does not know the value refuses |
| `chunking` | text | how the files were cut (`fastcdc:<min>:<avg>:<max>`). Informative and signed. A Reader accepts any cut within the caps; the value is for the tools of the author (to cut the next version alike so that the delta stays small, to make the same bytes again) |
| `packed_by` | text | the tool that made the package. Informative |

The critical sections are `abi`, `release`, `trust`, `permissions`, `launch`, `runtime`, `host` and `env`; `app`, `format`, `desktop`, `origin`, `sbom`,
`update` and `provenance` are not. A new section MUST be classified before a Reader can read it. A critical field MAY have a closed list of values
(`permissions.devices`, `permissions.inner_sandbox`, `permissions.inner_sandbox_else`, `permissions.host`): a Reader MUST refuse a value of the right form that it does not
implement with "update panpak" (`PANPAK-E0002`), not as a malformed field, so that a value added later is never read as an old one. A value
reserved for a later version (`permissions.host_files = "rw"`, §3.1.14) is refused in the same way. Both the client (`install`, `update`, `doctor`) and
the runtime that starts the app (`panpak-stub`) apply this check, so an old runtime used by a launcher does not skip a restricting field that
only a newer client understands.

### 3.1.10 The `[release]` table and the history [NORMATIVE]

`[release]` says where the package stands in the sequence of releases of its app. It is REQUIRED (a package without it is refused with
`PANPAK-E0011`, like one without `[format]`), closed (an unknown key refuses the package), and a critical section (§3.1.9). The author gives
the numbers in `panpak.toml` (all optional there; `history` may not be given) and `panpak pack` writes the table.

| key | type | meaning |
|---|---|---|
| `revision` | integer ≥ 1 | the number of the release in its channel. It grows with every release and it is **the only thing a client compares** to tell old from new: the version text is for people, a date depends on the clock, and a version has no order across apps. `pack --previous <package>` (and `convert` and `build`, from the installed version when it is of the same app and key) gives the revision after the earlier package; without an earlier package it is the number the input says, or 1 |
| `floor` | integer, 0 to `revision` | a revision below which nothing enters: not an install, not an update, not a rollback. It only grows from one release to the next (`pack` keeps the highest of the input and the earlier package), and a client keeps the highest floor it has seen for the app, also after a removal (§6.11) |
| `security` | integer, 0 to `revision` | the number of the latest revision that fixed a vulnerability. A version whose `security` is above the installed revision fixes something that the installed one still has: a number and not a yes or no, so that a user who skipped a version does not lose it. It never skips the question about new permissions |
| `channel` | `a-z 0-9 -`, 1 to 32 | the line of releases (`stable`, `beta`). Fixed at install: a package of another channel is refused over an installed app unless the person says so (`--switch-channel`), and then it may have a lower revision and no common history with the installed one: the floor is the only check that stays. Revisions are per channel |
| `history` | 64 lowercase hex | the BLAKE3 hash of the file `.panpak/history` of the tree, when the package has one |

**What a client does when a package enters over an installed version** (`install` of a file, `update`, `apply`; the staging and the apply
check again, because the floor may have risen):

1. A channel that differs is refused (`PANPAK-E4005`).
2. A revision below the highest floor seen for the app is refused (`PANPAK-E4003`), and no option allows it.
3. A revision below the installed one is a downgrade (`PANPAK-E4001`), allowed only by `--allow-downgrade`.
4. The same revision: if the signed message is the installed one, there is nothing to do; if it differs, two publications carry one number, which is a fork or a replay, and the package is refused (`PANPAK-E4004`).
5. A later revision enters, and its history is checked.
6. **A rollback** (`panpak rollback`) to a version whose revision is below the floor is refused (`PANPAK-E4003`).

`install` of a package over another installed version is an update: when its checks have passed and the person accepted the new permissions, the package is staged and applied as §6.6 says.
So the version before stays in `previous`, and while a copy of the app runs the installed version MUST stay: the new one enters at the next start with no copy open. The same package again
leaves `previous` as it is. `--allow-downgrade` and `--switch-channel` are a choice of that moment: with a copy open such a package MUST be refused (`PANPAK-E2002`) and nothing stays staged. When the
record of the installed version is damaged or missing, the package takes its place at once, with no copy open: that is a repair, where the floor holds, every permission is asked as new, and a
package of another version, or with other files, and with a revision below the latest one seen for the app is refused as a downgrade (`PANPAK-E4001`, allowed by `--allow-downgrade`). When that record was made with a newer Panpak
(`PANPAK-E0002`), or the system does not give it, nobody knows here what is installed: every package MUST be refused and nothing changed. The same holds when `current` is there and `trust` is not whole (missing, no text, no end of line at the end, a root that is missing or is not a key, no recovery commitment or one that is not a commitment, no floor or seen revision or more than one, more than one `waived_floor` or one that is not a number), unless it is of a newer Panpak (`PANPAK-E0002`, §3.2):
that is not a first install (`PANPAK-E1004`), and the way to a new pin is to remove the app and to install it again; a client that says so MUST say too that the data stays on the computer, and that it asks before it gives the data to an app that it cannot confirm (§6.11). When the system does not give
`trust`, every package is refused too, but it may be whole: a client MUST NOT ask for a removal then, nor when the installed version was made with a newer Panpak (a client that is already the latest may say that the record is then damaged). When the files of the installed version are missing, `install` puts them back; the
history of that version is then checked by the hash in its signed manifest, which must be the hash of the part of the new history that comes before it.

**The history.** `.panpak/history` is a file of the tree (so the signed index covers it and `[release].history` names its hash), written by
`pack --previous`. It is text: the line `panpak-history 1`, then one line `<revision> <hash>` for each earlier release of the channel, in rising
revisions from 1, the hash being the BLAKE3 of the message that the signature of that release covers (§3.0), in lowercase hex, and a newline
at the end; at most 4096 lines and 1 MiB. `pack` builds it from the earlier package: its history, then the earlier release itself.
It is read only when a package enters, never when an app starts. The client requires that:

- the installed release is in the history of the new one, with the same hash;
- the history that the installed release had is the beginning of the new one's;
- the revisions in the history are all below the revision of the new package;
- a release whose installed predecessor had a history has one too (a history cannot be dropped); when neither has one nothing is claimed and the update passes.

Otherwise the package is not a continuation of the installed version (a fork or a forgery) and is refused (`PANPAK-E4006`); at an update the
downloaded record is taken away. Stable and beta are legitimate branches: each channel has its own history.

**Protected mode.** A version that is installed and whose revision is below the floor that a client has seen for the app (from a package that
entered, or was refused, or was staged) is not blocked: the person keeps the app and the data. The client MUST run it in protected mode, however
it is started (the launcher, `panpak open`, the record of the store or the package file by its own path): the app is the one of the signed id and of the pinned key, not of the path:

- **no network but the loopback of the app itself.** Not only TCP (Landlock covers nothing else): UDP, QUIC, name lookups and every other protocol
  too. In the isolated view this is the network namespace that an app with no network permission already has (only the loopback of the view); the
  manifest is read, in memory at each start, as `network = false` with no TCP port, and the signed manifest is not changed. Without a view there is no
  namespace to take the network away with, so the client MUST make every IPv4 and IPv6 socket fail (a seccomp filter on `socket` and `socketpair`);
  the loopback of the app goes too, and that is the only case where it does;
- a program file that the app wrote is not started directly: the manifest is read as `exec_written = false` (§3.1.8 says what still runs, so no text promises more);
- **no address is opened** (`xdg-open`, `OpenURI`): an address in the browser of the person (`https://host/?data=...`) is a way for data to leave. The
  app is told that it failed, and **the person is told too, in the way that fits the app** (a notification for a program with windows, one line on the
  standard error for the other; at most once in 20 seconds, whatever the number of links): "<App> is in protected mode: links do not open until you
  update." The addresses of every kind are refused (the ones that are ever allowed are `http`, `https` and `mailto`; §9.3). Without an isolated view the
  app can run the `xdg-open` of the system itself, and with the whole session bus it can call the opener of the session, so the addresses are not
  stopped in those cases;
- the person is told at every start, in the way that fits how the app was started, and never has to type a command to answer:
  - a program with windows (its package has a window class or icons, or asks for X11), started from the menu or from a terminal: a desktop
    notification with the text and, **only when an update that fixes the problem is ready**, one button "Update now"; the press counts only when the signal
    is sent by the owner of the name `org.freedesktop.Notifications` and carries the number of that notification (§6.10): the signals are broadcasts, and
    another client of the bus must not be able to start the window of the update; in a terminal the most that is
    written is one line that says what is happening (no instruction);
  - a program of the terminal started with an interactive terminal (standard input and error are terminals): the text, and the questions are asked
    there with one key: the update when one is ready (with the new permissions it asks for, if any), then the internet; one key each, `Enter` is the
    default;
  - a start with nobody to ask (a script, a pipe): no question, one line on the standard error, and the app goes on in protected mode;
- "Update now" opens the window of the system (`zenity` or `kdialog`, the one of the menu action "Uninstall") with the new permissions, when the update asks
  for any; "No" changes nothing; "Yes" updates. Without a window tool the question is a notification with two buttons (§6.10); with no notification service and no portal either, nothing is accepted and the person is told;
- the menu of the app has, while the mode lasts, the action "Turn the internet back on…" (and "Turn the internet off again…" when it is on), with a
  window that explains the risk;
- **the texts say only what the mode keeps away from that app on this system.** An app that runs without isolation can reach other programs of the
  computer, which have the internet and the files (THREAT-MODEL.md KL-4): a package converted from an AppImage without the isolated view (§7.9), and,
  in the view, an app with a permission of the level Very high risk (§3.1.14; the whole session bus is one). The client still takes away what is listed
  above, but for such an app no text says that it is kept off the internet: the texts say that it runs without
  isolation and that protected mode cannot keep the problem away from the files or from the internet, also next to "The internet is off again"; the
  window of the risk says the same. In the view, the texts say that the app is kept off the internet
  only when every permission row of the app (§3.1.14) is on a list that keeps it in: the addresses the app
  is opened with, notices of devices, a sandbox of its own, and the network and the direct start of the programs it writes, which the mode takes away. Any other row, a
  new one too, counts as a way to programs on this computer that can reach the internet (the files chosen and the files given at the start, which every
  app has where the document portal runs, so that there no app is told that it runs without internet, and the portal counts as running when the runtime
  folder is not set or not absolute or its folder cannot be looked at; a folder of the person or a path of the home, also read-only, X11, the file services, a local
  service, sound and video, the camera, printing, the notifications, the tray, the media keys, and the rows whose rule the runtime does not give yet): the texts do not say that the app is kept off the internet, they say that it can reach
  other programs on this computer that can reach the internet. A start that opens a file that the app may change is told the same, without the
  document portal too: the file, and with a rename the right to write in its folder, are given to the app directly (the runtime takes only a
  regular file for the file it opens directly, `--panpak-open`, as `panpak open` does). A start while another copy of the app runs is told the
  same: one router serves all the copies, and a copy that runs may not be kept in (with such a file, or with the internet back on); the start
  tests the lock that the copies hold while they run, without waiting, and a lock that cannot be looked at counts as a copy, a missing lock file
  as none. A copy counts from when it holds the lock, after its own notice and questions (THREAT-MODEL.md lists the copies the test does not see). A row joins the list that keeps the app in only with a measure; the present list is deduced from the code (THREAT-MODEL.md). With the internet turned back
  on, no text says that the app runs without it. For an app that does not start on this system (no view, and not a package that starts without it) the texts say
  only that the author reported a serious problem. No text of protected mode says that the files of the person are safe: the app keeps the folders it
  was given. `panpak protected --json` gives this as `reach` (`kept`, `partial`, `not-isolated`, `does-not-start`). A converted package gets a floor as any other:
  from a package of the app, signed with the key of the app, that the client sees (above), and `convert` carries the floor of the package it
  continues (`--previous`, or else the installed package of the app signed with the same key);
- the state is shown in `panpak list`, `panpak doctor` and as JSON by `panpak protected --json [<app-id>]` (the state, whether an update is ready and the
  permissions it asks for, the actions the person has, and the texts in the language of the person); the actions are `panpak protected-action <update |
  internet-on | internet-off>`. The commands `panpak update` and `panpak allow-internet` stay for scripts and are not what a message tells a person to
  type. Another front end (the Panpak app) takes the place of the notification, the windows and the questions without changing any rule;
- turning the internet back on is the person's choice, kept in the state of the client, for that app only, taking effect at the next start (at once
  when it is made from the question of a terminal); it gives back the network the app asked for and the addresses, never the direct start of the programs the app wrote; it
  can be cancelled; it ends with the mode;
- when a version at or above the floor is put in place, the mode ends: the choice is cleared and the person is told. What enters below the floor
  stays refused (rule 2 above). An update that asks for permissions that the person accepted while a copy of the app was running is applied at the
  next start without asking again.

A catalog or a distribution MAY in the future put an app in protected mode (never block it) with a required `reason` field (one sentence and a
link); only the name is reserved here.

### 3.1.11 The `[host]` table [NORMATIVE]

`[host]` says what the package needs of the system. It is a critical section (§3.1.9): its keys are in `[format].critical`, and a Reader that does not know one
refuses the package. Every key is optional. `panpak pack` writes `arch`, `glibc` and `glibc_carried`; the author gives the rest in `panpak.toml`, and `pack` refuses an
`arch` or a `glibc_carried` that the author gives and checks the forms.

| Key | Value | Written by | Met when |
|---|---|---|---|
| `arch` | `x86_64` or `aarch64`: the machine that packed (the runtime in the package is built for it). Only `x86_64` is built and tested today (docs/REQUIREMENTS.md) | `pack` | the machine has this architecture |
| `glibc` | a version of two to four numbers of at most four digits (`2.39`): the highest symbol version of the files, which an author may raise (§7) | `pack` | the glibc of the system is this or newer; or `glibc_carried` is this or newer and the glibc of the system is at least the floor of the runtime (§7.7); a system whose glibc cannot be read (musl, a `libc.so.6` that cannot be read) is not refused |
| `glibc_carried` | a version like `glibc`: the highest `GLIBC_x.y` version that the `libc.so.6` of the glibc family of the tree defines (§7.7). Present exactly when the tree has `.panpak/glibc/`; never lower than `glibc` | `pack` | always: it is what the package brings, and it meets `glibc` on a system whose glibc is at least the floor of the runtime (§7.7). The side is chosen by `glibc` (§7.7) |
| `kernel` | a version like `glibc` (`5.15`) | the author | the Linux kernel is this or newer (the digits of `uname -r` before the first other character) |
| `landlock` | a number from 1 to 9 | the author | the Landlock ABI of the kernel is this or higher |
| `display` | a list of one to eight different names of `x11` and `wayland`; one is enough | the author | (at the start) the session has one of them (`DISPLAY` is set for `x11`; `WAYLAND_DISPLAY` leads to a socket for `wayland`) |
| `portals` | a list of one to eight different names; only `document` is defined | the author | (at the start) the session has the portal (for `document`, `$XDG_RUNTIME_DIR/doc/by-app`) |
| `bus` | `none` or `private` | the author | (at the start, a note and not a refusal) `none` asks nothing; `private` asks for a session bus and `xdg-dbus-proxy`; without them the app starts with no bridge to the session |

A Reader MUST refuse a value that is not of the form (a malformed field), and MUST refuse with "update panpak" an `arch`, a display, a portal or a bus that it does not
know: it cannot check it. An unknown key in the table is refused too. A Reader MUST also refuse (`PANPAK-E0007`) a package whose `glibc_carried` is given while the signed index has no entry under
`.panpak/glibc/`, is missing while the index has one, or is lower than `glibc`. `install`, `update` and `doctor <package>` check it on the signed index; a start does not check it. The name `host_contract` is reserved for a numbered promise by Panpak about what the view gives
(the layout, the environment, the portals relayed); it has no meaning yet and a Reader that finds it refuses the package like any unknown key.

The keys are of two kinds. `arch`, `glibc`, `kernel` and `landlock` are properties of the **machine** (`glibc_carried` is a property of the package, which
the check of `glibc` reads); `display`, `portals` and `bus` are properties of the **session** that
runs the command. An install over ssh, from a script or in the build of an image has no display, no portal and often no bus, and must work.

- `install` and `update` (before anything is downloaded or written, also for a version that is only staged) and `doctor <package>` compare the keys of the machine with the
  system and MUST refuse a package that the system cannot run, with every requirement that is not met, each with what is needed, what is there and what to do
  (`PANPAK-E2009`; `PANPAK-E2005` for the glibc). They MUST NOT refuse for a key of the session. The option `--force-host` of `install` and `update` goes on; it says what is
  missing, and the client keeps the choice (`forced_host=1` in the state of the app, §3.2): `doctor` reports the requirements of the machine that are still not met, an
  update of the app does not need the option again, and a version that the system can run clears the choice; a rollback to a version that needs it sets it again, because that version was installed already.
- The start of an app (installed, or run from a file) checks `display`, `portals` and `landlock` in the session that starts it, and MUST refuse with the same three
  parts when one is not met. `bus = "private"` is not a refusal: where there is no session bus, or no `xdg-dbus-proxy`, the app starts without any bridge to the
  session, and the client MUST say, at the start and in `doctor`, what that costs (what goes through the bus: the portals and the notifications). A key of the session is not forced: `--force-host` is for the machine. An app that was installed with `--force-host` is not refused for
  `landlock`. A package that names none of these keys costs the start nothing.
- `doctor` says, as a note and not as a failure, what the session that runs it lacks of what an installed app or a package needs.

The messages for the person are in the catalog (English and Italian), like the other messages of the client; the names (`glibc`, `Linux`, `Landlock`, the display servers) are
not translated.

### 3.1.12 The `[sbom]` table [NORMATIVE]

`[sbom]` names the software bill of materials of the package (§7.3): `hash` is the BLAKE3 hash of `.panpak/sbom.cdx.json`, in 64 lowercase hex characters, and
`coverage` says how much of the package the document covers. `panpak pack` writes both; `pack` refuses a `[sbom]` in `panpak.toml` (`PANPAK-E0008`). The table is **not
critical**: a Reader that does not read SBOMs loses nothing that matters for safety, and no key of it is in `[format].critical`. An unknown key is ignored, like the keys of
the other tables that are not critical.

| Key | Value |
|---|---|
| `hash` | 64 lowercase hex characters |
| `coverage` | 1 to 16 characters, lowercase ASCII letters and `-`. Defined: `build`, `best-effort`. A Reader MUST accept a value that it does not know and show it as it is |

A Reader MUST refuse a `hash` or a `coverage` that is not of the form, a `[sbom]` that lacks one of the two, and a document whose BLAKE3 hash is not `hash`. A package
made before the table existed has none, and is not refused for that.

### 3.1.13 The app's own sandbox [NORMATIVE]

**`permissions.inner_sandbox`** (string; absent means none; a critical field). The app keeps a sandbox of its own inside the isolated view,
and the runtime opens for it the exact system calls that this sandbox needs, and nothing else (§9.10). The values are a closed, public list;
this version defines one:

- `"chromium"`: the namespace sandbox and the seccomp sandbox of Chromium, in browsers and in Electron apps.

A Reader MUST refuse a package whose `inner_sandbox` is not a string of 1 to 32 characters of `a-z 0-9 -` (a malformed field), and MUST
refuse with "update panpak" a value that it does not implement. A new value comes only with a version of this specification that lists its
shapes (§9.10) and a test for each shape; a value never opens more than its shapes.

`install` and `update` MUST show it at the level Attention with the sentence "To protect the pages it opens, it uses parts of the system that Panpak
keeps closed to other apps: a flaw in them would be easier to exploit." under the name "Web pages", `inspect` with the detail "To do this, the app needs to create separate spaces for users, processes and
network connections, and keep its processes confined to a limited part of the system. To allow this, Panpak enables certain system features
that it normally keeps disabled.", and MUST count it as new when an update adds it or changes its value. For a converted package, §7.9.

**`permissions.inner_sandbox_else`** (string; a critical field). What a converted app does where its own sandbox does not come on. It is valid
only with `[origin]` and `inner_sandbox`; a Reader MUST refuse it elsewhere as a malformed field. Its values are a closed list, of the form of `inner_sandbox`, and an unknown one is refused with "update panpak".

- `"ask"`: a browser. It is closed and the person is asked (§9.10), also when the app itself turned its sandbox off.
- `"as-it-is"`: the app starts, and stays open, as without `inner_sandbox`.
- `"no-sandbox"`: the same, and the start gets back the `--no-sandbox` that its author had put there and `convert` took away.

It has no row of its own. An update from an app that is closed when its sandbox does not come on to one that stays open MUST count as a new `inner_sandbox`. Without it (a package built from source, or converted before the field) §9.10 holds as it is written for every app.

### 3.1.14 Outside the isolation [NORMATIVE]

Five critical fields of `[permissions]` for programs that need more of the computer than an isolated app: a file manager, a system
monitor, a shell, a terminal, a development environment. Each is shown by `install` and `update` with the level and the sentence below, and an
update that adds one, or raises one, counts it as a new permission. `host = "on-request"` is of the level Attention: "Can have full access to the computer, only if you give it." A package that declares them still has what its other permissions give whenever it
runs in the isolated view. `convert` writes only `host`, and only for a terminal and for an editor (§7.9).

**`permissions.host`** (string; absent means `"never"`; a critical field). `"never"`: the app runs isolated. `"always"`: the app asks to run
with full access to the computer, like a program installed by the system. The person decides; without an answer, and with No, the app still starts, isolated, in the wide view
(below). `"on-request"`: the app can have the same full access, but
nobody is asked: it starts isolated until the person gives it by `panpak allow <id>`. It is for an app that works well isolated and that some want outside, as an editor with a terminal in it.
All that this section says of a yes and of a no holds for it too. The values are a closed list; this version defines these three. A Reader MUST
refuse a value that is not a string of 1 to 32 characters of `a-z 0-9 -` (a malformed field), and MUST refuse with "update panpak" a value of
that form that it does not implement, so that a new value never runs as an old one (§3.1.9). `"never"` written out is the same as no key.

*The question.* The first start of an app that asks, and that can have it (below), asks the person and waits: in the terminal where the start has one, else in a window. It says what full
access means, who signed the app as far as it is known (a domain that confirmed the key at the first install, nobody, or that the package is a conversion), and what a no means. The
default is No. A closed window, the end of the input and a question that could not be shown are no answer: the app starts in the view and the question comes back at the next start; where
nobody could be asked a notification SHOULD say how to answer (`panpak allow <id>`). Nothing typed before the question may count as an answer. One question at a time: another start of
the app meanwhile is in the view. In protected mode, and without the isolated view, nothing is asked. The answer is for the version that was installed when the question was asked: when
another one was installed or staged meanwhile, or the app came into protected mode, a yes is not kept, that is said, and the question comes back. The question has no time limit, and an update waits for the start as for an open app.
Ctrl-C at the question ends the start. The domain is named only when it is the one that the installed package names. `panpak allow <id>` and `panpak deny <id>` answer at any time. `deny` MUST take a yes away before it
checks anything else: also when a change of the key is half done, and when the installed version cannot be read.

*The answer.* It is the client's state, never the package's (`apps/<id>/full-access`, one line: `no`, or `yes <seconds since 1970> <key>`), in a place that an app in the view
cannot write. Only an act of the person writes a yes, and `--yes` of `install` does not. A yes holds for the installed app and for the key that signed it: with another key, also by a
regular succession, it is no yes; and it MUST end when the person installs another file over the app, and when a version that does not ask becomes the installed one, by an update or by going back: a later version
that asks again is a new request. An update from the source of the app keeps it. A no stays until the person
changes it, and all goes with the removal of the app. A file that cannot be read, or that says anything else, is no answer. The consent of §7.9, for a system without the isolated
view, is another one and MUST NOT count as this.

*Who can have it.* An app stays in the view, whatever the answer, and `allow` refuses it (`PANPAK-E2011`), when it is a browser (a conversion with `inner_sandbox_else = "ask"`) or another package with `inner_sandbox` (§3.1.13) that does not go on without it (one that is not converted cannot say whether it is a browser);
when it carries the engine of Chromium (also in Electron, CEF or Qt), or has `inner_sandbox`, and the system does not let a process outside the view make the namespaces that protect its pages, which MUST be tried before each such start and before the question (the package may still
turn that protection off, as in the view; the runtime never does); when one of its programs names its
interpreter under `/t` (§7.4), which only the view has; when it has variables of its own (`[env]`, or `[launch.env]` of a package that is not converted), which would reach every program that the person starts from it; and when it declares
`desktop.schemes` or `desktop.mime_types`: another app, isolated, could ask the desktop to open a file or an address of its choice in it, with no gesture of the person. An app with `"on-request"` may
declare them: with a yes its menu entry has no `MimeType`, and `panpak allow` says that a double click no longer opens files in it. The guard does not depend on what the entry declares, since a desktop also uses an entry that the
person once chose for a type: every menu entry marks what the desktop adds to its command (`Exec` is the launcher with `--panpak-from-desktop %U`; the launcher takes the flag off and gives it to the runtime as `PANPAK_FROM_DESKTOP=1`, which the runtime takes out of the environment
before it starts anything), and a start outside the view, of any app, MUST drop the files and addresses that come with that mark, and SHOULD say so. An entry written before this rule has no mark until `panpak allow` or the next start
rewrites it, and a runtime before this rule ignores the mark. After a no the entry has its `MimeType` again. An app in
protected mode (§3.1.10) MUST start in the view too.

*The start outside.* An app that has a yes and stays in the view because of the way it is made, or because its web pages cannot be protected outside on this system, says so on the standard error, and, when that is not a terminal, once for each answer in a notification: one that could not be shown is tried again at the next start. In protected mode, and while a change of the key is not finished, nothing is said of it. For an app that has a yes and can have full access the runtime verifies the installed version as for any start, and then runs the entry with the arguments of `[launch]`, where the
placeholders are the real folders of the person. The `[launch.env]` of a conversion is of `convert`, not of the AppImage, and is left out. It adds no variable of its own, `LD_LIBRARY_PATH` included, no filter, no Landlock and no filtered bus: a shell in the app is the
shell of the person, and the app keeps its settings where a program of the system does, not in its private folders. The programs of the package must find their libraries by
themselves or in the system. While a change of the key is not finished (two roots in `trust`, §3.2) the app
MUST start in the view. Only `apps/<id>/current` starts so: a record or a package started by its own path does not. The runtime stays above the app and holds the lock of the
copies (§6.4) until the app ends; the app does not inherit it, so what the person left in the background of a terminal goes on and does not hold back an update. So does a copy that
detached itself from the program that was started: Panpak sees it as closed, and a new version may start beside it. Without the isolated view only a converted package starts, with a
yes too (§9.2).

`install` and `update` MUST show `"always"` at the level Very high risk, the highest, with the sentence "Asks to run with full access to the
computer, like a normally installed program.", followed on the command line, at the end of the first install and in `inspect` of an installed app, for an app that can have it, by "Panpak will ask you at the first start.", or by how to give it: after a no, in protected mode, and for a conversion where the isolated view does not work. (An app with programs that name their loader under `/t` cannot have it, which is known when its files are there: before the yes of `install`, and in `inspect` of a package that is not installed, nothing is said of the question.) No sentence says what the app cannot do. The request does not
change the line of the protection, since the app opens in the view until the person gives it; after a yes that line MUST be "Off, by your choice", with the date. The bus of the
whole desktop in `sockets_allow` (§9.2) is at the same level and makes the first line "Protection: Limited", because through it an app can start programs outside its view. A package converted from an AppImage on a system without the isolated view is
shown at the same level, with a sentence of its own (§7.9).

**The wide view.** The whole home folder of the person at its real path, with the places that run code at login or at the start of a shell
read-only, and the places of passwords and keys hidden. The list of these places belongs to the runtime and starts from the places that
`home_paths` refuses (§3.1.2); a runtime MAY add places to it and MUST NOT take any away.

**`permissions.home`** (`"ro"` or `"rw"`; absent means none; a critical field). The app sees the wide view: with `"rw"` it reads, changes and
deletes the files of the home folder, with `"ro"` it reads them. Any other value is a malformed field. `install` and `update` MUST show
`"rw"` at the level High risk with the sentence "Read, change and delete the files of your home folder, except keys and startup files", and
`"ro"` at the level High risk with "Read the files of your home folder, except keys". Going from `"rw"` to `"ro"` is not new.

**`permissions.processes`** (boolean, default false; a critical field). The app sees the programs of the person, with their command lines,
and can end them, as a system monitor does; it still cannot trace them or read their memory (§9.8). `install` and `update` MUST show it at the
level High risk with the sentence "See the programs you run, with their commands, and end them".

**`permissions.host_files`** (`"ro"`; absent means none; a critical field). The app reads the disks that the person connects and the shared
folders of the system: `/mnt`, `/media`, `/run/media` and `/srv`, read-only. `"rw"` is reserved for a later version: a Reader MUST refuse it
with "update panpak". Any other value is a malformed field. `install` and `update` MUST show it at the level Attention with the sentence "Read
the disks you connect and the shared folders of the system".

**`permissions.ssh_agent`** (boolean, default false; a critical field). The app may use the SSH agent of the person (`SSH_AUTH_SOCK`): it
connects to servers with the keys of the person without reading them. `install` and `update` MUST show it at the level High risk with the
sentence "Use your SSH keys to connect to servers, without reading them".

*Implementation.* This version of the runtime gives `host` as above. The other four fields it reads, checks and shows, and does not give yet: a package that declares them
starts as one that does not, isolated and with less access, never with more. So with No, or without an answer, an app with `"always"` starts in the ordinary view, not yet in the
wide one. The wide view comes with a next version (decision 0012).

### 3.1.15 Where the original file is updated [NORMATIVE]

`origin.update_info` (optional) says where the author of the original AppImage publishes its updates, in the form of the AppImage
specification for the `.upd_info` section of its runtime: a type, then its fields, separated by `|`. `panpak convert` writes it from that
section, or from `--update-info` when the person who converts gives it (it then takes the place of the section), and leaves it out, with a
note, when the text of the section does not follow the rules below. Only a converted package has it (§7.9).

- The text is 1 to 1024 bytes of printable ASCII without a space (%x21-7E), and has at least two fields. The type, the first field, is 1 to
  32 of `a-z`, `0-9` and `-`.
- `zsync|<address>`: exactly two fields; the address starts with `https://`, and its host (up to the first `/`, `?` or `#`) is a name of
  two or more labels of 1 to 63 of `A-Z`, `a-z`, `0-9` and `-`, separated by `.`, and the last label starts with a letter. So there is no
  user, no port, no final dot (it leaves an empty label) and no IP address, in any of its forms (`127.0.0.1`, `127.0x1`, `[::1]`).
- `gh-releases-zsync|<owner>|<repository>|<tag>|<file>`: exactly five fields. The owner, the repository and the tag are 1 to 100 of `A-Z`,
  `a-z`, `0-9`, `.`, `_` and `-` (the tag `latest` names the newest release); the file is 1 to 200 of the same and `+` and `*` (`*` stands
  for any text) and ends with `.zsync`; none of the four starts with `.`.
- `electron-builder|github|<owner>|<repository>`: exactly four fields; the owner and the repository follow the rule of
  `gh-releases-zsync`. `electron-builder|generic|<address>`: exactly three fields; the address follows the rule of `zsync`. Another
  provider is a break of the rules. These name where an Electron app built with electron-builder looks for its updates
  (`resources/app-update.yml` in its tree: the provider, and the owner and repository or the address); its AppImage has no `.upd_info`
  (Super Productivity 20.4.0 and tldraw, 2026-12-19). `convert` does not read that file yet: the type is named now, before the format is frozen, so that
  a later version can write it without a new type, and `--update-info` gives it today.
- A Writer (`convert`, `pack`, `resign`) MUST NOT sign a manifest whose `origin.update_info` breaks a rule above (`PANPAK-E0007`).
- A Reader MUST NOT reject a package because its `origin.update_info` breaks a rule above: it ignores the field, and `inspect` and
  `doctor` say that it was ignored and which rule it breaks, without showing the text. So a later version can widen the rules of a type
  without old Readers refusing its packages. A text of a type that is not named above is kept and not used, so that a later version can
  name more types; `[origin]` is not a critical section, and a Reader that does not know this key ignores it.

This version of the format gives the field no effect beyond `inspect`, which shows it: nothing follows it, nothing is downloaded from it,
and it gives no trust. The signature of the package says only that the converter wrote it.

### 3.2 Keys, trust on first use, and successions [NORMATIVE]

Strict parsing of a key (`[trust].root`, a succession): exact prefix `ed25519:`
(lowercase), then exactly 64 characters of `0-9a-f` only — no
uppercase, spaces, or `0x`, so every key has a single representation.
At parse time use `VerifyingKey::from_bytes` and for the signature
`verify_strict`, which rejects malleable keys and signatures. A commitment is
`blake3:` and 64 lowercase hex characters: the BLAKE3 hash of the 32 bytes of a public key.

**Three keys.** The **root** (the "mother key") signs the packages; it is `[trust].root[0]`. The **recovery key** is made with it (`panpak key new`) and never
appears in a package: the package carries only its commitment, from the first release on. It is shown once as 24 words (the 256 bits of its secret and the 8 bits of check of BIP-39, with the English word list of BIP-39), to be kept on paper away from the
machine. A reader MUST refuse a package without `[trust]`, with more than one root, with a threshold other than 1, or with a step whose `by` it does not know
("update panpak": these are reserved), and MUST refuse a `domain` that does not fit the app id (the domain, read backwards, is the beginning of the id, with
at least two labels: `example.org` for `org.example.app`). `[update].key` is not part of a package: a package that has it is refused. The domain in a package is ASCII, in lowercase,
with every label that has other characters in its Punycode form (`xn--...`); a Reader refuses any other form. A Writer that takes the domain from a person MUST bring it to that form
first: Unicode normalization form C, lowercase, normalization form C again (not a compatibility form: a fullwidth letter stays a different character, and is shown as `xn--`),
then Punycode (RFC 3492) for each label with characters outside ASCII.

**Trust on first use.** The key lives in the self-signed manifest and alone proves nothing about the author's identity:

1. At the first installation the client MUST NOT go on unless someone has said whom to trust, and it asks the domain of the author first when the package names
   one (§3.2.1). That someone is the domain (it **confirms** the key), or the person: the key they were told (`--expect-key`; a package of another key is refused and
   nothing is pinned or made ready, whatever else was said), or that they trust the first key they see (`--trust-first-key`), or an answer at a terminal. A bare
   `--yes` is not that, unless the domain confirms the key. A domain that **contradicts** the key stops the installation whatever else was said, unless the person
   gave the explicit option for it (and still says whom they trust). The client MUST show the full key and its fingerprint (the first 16 hex characters) whenever the
   domain does not confirm it; when it does, the name of the domain is the main text and the key MAY be left to the details.
2. The client keeps the confirmed root and the recovery commitment in `apps/<id>/trust` (§6), with where updates come from (`source`, `author`: the
   `[update].url` the author named; other values are reserved for a catalog or a distribution) and the floor and the highest revision seen.
   - **The format of the file** is the number of its line `format=` (`1` now), the first line after the comment; a file without the line is of format 1. A client looks at it before the other lines, also in a
     file that is not whole, and the highest number counts. The number grows only when a client of the format before would be wrong about the file; an unknown line MUST be kept and needs no new number.
   - **A higher number, or a key or a commitment of a type that the client does not know**, is of a newer Panpak (`PANPAK-E0002`), not damaged. A type is unknown when the text is well written, `<type>:<value>`: the
     type is a lowercase letter and up to 31 more lowercase letters, digits or `-`, the value is visible ASCII and not empty. A key that starts with `ed25519:` and is not 64 lowercase hex characters is damaged. The
     client MUST say to update Panpak, MUST NOT change the file and MUST NOT ask for a removal. A key of an unknown type in the `[trust]` of a package is refused in the same way, before its signature is checked (it cannot be), and so is a commitment. Nothing
     vouches for such a package, so it is an ordinary refusal: the background job does not take it for an update that needs a newer Panpak (§6.7).
   - **A start** reads the file once, whole, before anything of the app is prepared. When it is missing, damaged or of a newer Panpak the app MUST NOT start and the reason MUST be said: it may hold a rule of safety that
     the client cannot read, and its floor (§3.1.10) MUST NOT count as 0.
   - `list` and `doctor` say when the file names another key than the one that signed the installed version. The commitment is not compared: after a rollback to a version from before the author changed it, the file rightly holds the later one.
3. Updates MUST have the pinned root and the pinned commitment, or a chain that leads to them (rule 4). The client shows where updates come from
   (the host of `[update].url`, or that the app does not update itself) when it installs, and in `list` and `doctor`.
4. **The chain.** A package signed by a new root carries `[trust].chain`. The client takes the steps that start from its pin (the ones before are history and are
   ignored) and checks each: a step `by = "root"` starts from the root that was, is signed by it, and keeps the commitment (**a succession signed by the root
   cannot change the recovery commitment**); a step `by = "recovery"` reveals in `from` a key whose BLAKE3 hash is the commitment that was, is signed by it, and sets
   the next commitment. A recovery step is valid from any pin that has that commitment, so it wins over a succession of the root that a thief made. The chain MUST end at the root and the
   commitment that the package names. No delay: a valid succession is accepted at once, and the client says so in one line. The pin changes atomically with the
   verified update (the record holds two `root` lines for the moment between the two links, and a start accepts either).
   A Writer that adds a step MUST keep the steps before it that lead to it, the newest ones up to the limit of 8: with two recoveries, one after the other, the first stays also
   when the second keeps the root. A step made again (the same kind, from the same key) takes the place of the one directly before it. The steps of the root before a recovery MUST NOT be kept:
   the recovery does not need them, and one made by a thief could stop an app. Steps that come from an earlier package MUST be checked (the signature, and that each leads to the next):
   the package may be of the thief.
   A new root (a succession) is asked of the domain of the author too, before any of the new version is downloaded (§3.2.1).
   *Where the author's tool takes the steps from* (INFORMATIVE; `panpak pack`): the file beside the signing key (`<key>.chain`), and the package given with `--previous` (for `build` and `convert`, the installed version). A package counts only when the key that signs now signed it, or, for a
   change of key made now, when it is the one before it: signed by the key that signs the step, or with the commitment of the recovery key that does. Anybody can sign a step of their own that leads to the author's key. Its steps enter only when every
   one holds and they end at the commitment of the file, or at the one that the author gives: a commitment never comes from a package alone. The file wins, unless the package has all of its steps and more. `pack` says when an app that has that
   package would refuse the new one, and does not make a change of the signing key whose commitment is neither the one of the steps beside the old key nor the one of the package that the old key signed, or that the author did not give when there is neither.
5. Without a valid chain a key change means that the person removes the app and installs it again. The data that stayed are then of the earlier key, and are given to the new one
   only when the person says so (§6.11).

### 3.2.1 Confirmation of the domain [NORMATIVE]

An author who names a `[trust].domain` (the domain, read backwards, is the beginning of the app id, §3.2) can make the first trust something other than a leap of faith by
publishing, at `https://<domain>/.well-known/panpak.toml`, the keys that may sign the apps of that domain. This is a confirmation and nothing more: it never makes a
package acceptable that would not be without it (the signature, the pin and the chain are checked as always), and it never reaches the start of an app.

```toml
[[app]]
id = "org.example.editor"       # an app id, or "org.example.*": every id that is "org.example." and at least one more label
root = ["ed25519:<64 hex>"]     # the keys that may sign it now: 1 to 8, different
replaces = ["ed25519:<64 hex>"] # the keys that no longer may: 0 to 16, different, none of them also a root
```

One file serves a whole domain. A Reader MUST read it as UTF-8 TOML of at most 65,536 bytes with at most 256 `[[app]]` entries, and MUST ignore a key or a table that it
does not know. It MUST refuse the whole file if an entry's `id` (or the prefix before `.*`) is not an app id, or is not under the domain that the file was asked of (a
domain speaks for its own apps only), if a key is not of the form of §3.2, if a list is out of the limits, or if a key repeats or is at once a root and replaced.

**The request.** HTTPS only, the certificate checked against the trust of the system (or the authorities of the settings), one address, at most 3 redirects and **only
inside the same host** (same scheme and authority: a redirect to another host, another port or plain HTTP ends the check as "not confirmed"), a body of at most 65,536
bytes, and 5 seconds for all of it. Nothing but the request line and the usual headers is sent: no identifier of the person, the app or the version, other than the
domain. The client MUST say what the server learns (that an address asks for the file of this domain, which says that someone is installing an app of it) before the first
request it ever makes, and MAY say it only once.

**The three outcomes.** Let *K* be `[trust].root[0]` of the package and *A* its app id. Among the entries that cover *A* (the id is the same, or the entry is `prefix.*`):

- **Confirmed**: *K* is a `root` of at least one of them, and is the `replaces` of none.
- **Contradicted**: there is such an entry, and *K* is a `root` of none of them, or *K* is in the `replaces` of one of them.
- **Not confirmed**: everything else. The package names no domain; the check is off (a setting) or was not asked for (`--offline`); the network, the certificate or the
  time failed; the status is not 200; the file is too big, not valid or redirects elsewhere; no entry covers *A*. The client MUST say why.

A Reader MUST NOT treat "not confirmed" as a refusal or as a contradiction: a domain that is down, or an author with no file, leaves the trust as it was before this
section. A contradiction is the only outcome with a consequence of its own:

- **First install.** *Confirmed*: the client MAY take `--yes` as enough (no `--trust-first-key`, no `--expect-key`); without `--yes` it asks. *Not confirmed*: as in §3.2
  rule 1. *Contradicted*: the client MUST refuse, with `PANPAK-E1006`, whatever else was said (`--yes`, `--trust-first-key` and `--expect-key` included), before
  anything is made ready or pinned; it MAY have one explicit option (`--despite-domain-mismatch`) that goes on to the question of rule 1, and says so.
- **Succession.** When the new package carries a root that the pin does not have (a chain that the pin signs, rule 4), the client asks about the new root, after the chain
  and the signature are checked and before anything of the new version is downloaded. *Contradicted* refuses the update with `PANPAK-E1006` (the version that is
  installed stays), unless the same option; *confirmed* and *not confirmed* are said in one line.
- Not at an ordinary update (the key is the pin), not at `apply`, not at the start.

What a confirmation is worth: it shows that, now, whoever controls the web server of the domain (and the certificate for it) lists this key for this app. It is no better than
that: a look-alike domain is another domain (the client shows the domain that the package names, on a line of its own as the main text, and a name with characters outside ASCII in its Punycode form `xn--...`, as a browser does, so that a look-alike in another script does not read as the name it imitates); a domain whose server is taken over can
confirm a key that the thief chose, which is the same loss as the author's; and an offline machine, or one with the check turned off, has nothing. What it adds is that a
first key supplied by a hostile channel (a mirror, a forum, an e-mail) is no longer enough on its own where the author published the domain file, and that a succession that
the pin signs is still stopped when the domain of the author says that it is not theirs. A domain can also stop an installation by contradicting (a denial by whoever controls it);
that is why the option exists.

The client keeps the check off and on in its settings (`trust.confirm_domain`) and for one command (`--offline`); in both cases the outcome is "not confirmed", and the
message says which. The names of the options and of the setting are a client interface matter. The messages for the person are in the catalog (English and Italian).

How the confirmation is requested (prompt text, accepted answers,
non-interactive mode) is a client interface matter, not part of the format;
see QUICKSTART.md for the `panpak` client.

### 3.3 Update protocol [NORMATIVE]

A client updating a package MUST:
- verify the remote manifest signature against the pin (NOT against
  the key in the remote manifest: an attacker could self-sign);
- tell old from new by `[release].revision` (§3.1.10), not by the version text: refuse a lower revision unless explicit `--allow-downgrade`, a
  revision below the floor in any case, another channel unless explicit `--switch-channel`, two different publications of one revision,
  and a package whose history does not continue the installed one. A package of another channel that the person chose with `--switch-channel` is the exception: the counters of two
  channels are separate, so it may carry a lower revision (no `--allow-downgrade`) or the same revision with other bytes, and the history of the old channel is not asked
  of it; only the floor still holds (the history of the new channel is the one the new package carries);
- fetch only the chunks that the installed version does not have, and none of a file whose blob is in the store already (of any app; §6.3) (Range; for a file that has a patch (§4.1) whose starting file is installed, the patch instead of the
  chunks that only that file needs;
  the others are read from the files of its tree, and every blob that is
  reused is checked against the signed index, §6.3), make the new tree,
  verify as in §5, and only then move `current` (the previous version stays
  in `previous`; `panpak rollback` swaps them). Installed launchers use
  the runtime through `bin/panpak-stub` (§6) and the stub verifies its pin at every
  start; direct execution of a `.panpak` only shows the fingerprint.

A client MUST NOT publish a new version that asks for permissions the
installed version did not have (§3.1, §3.1.2: a feature turned on, a port,
a socket, a home path, `ro` raised to `rw`) unless the user accepted them.
The same holds for installing a package over an installed app. The client
MUST show the new permissions and then either ask at a terminal or take an
explicit option (`--accept-new-permissions` in `panpak`). A generic
"yes" option (`--yes`, meant for trusting the key of a new app) MUST NOT
accept them: with `--yes` and new permissions the client stops with an
error that names the explicit option.

What counts is what the app can do more after the change, not only the permissions that were added. A client MUST ask in the same
way, also when no permission is new, when the new version:

- no longer has `inner_sandbox` and the installed one has it: a hostile page that breaks into the app then reaches all that the app
  reaches ("Turn off the protection of its web pages.");
- lists in `sockets_allow` a socket of the message bus, of PipeWire or with the name of the one of sound (`native`) that the installed
  one does not list, although both have the same row (the bus of the system and the one of the session, `pipewire-0` and
  `pipewire-0-manager`, `pulse/native` and another `native`, which may be of another service). The one exception is `$XDG_RUNTIME_DIR/pulse/native` when both
  versions have `audio = true`: it gives nothing beyond that;
- has `x11` and `network` and carries a copy of libxcb for which the abstract sockets stay open on this system (§9), while they are
  closed for the installed one ("Reach some services of your session too."). This is read from the files, so it MAY be asked
  after the download. A client MUST compare again when it applies a staged version: the installed one may be another since then.

`install` and `update` MUST also say, in the isolated view, when the app is not isolated from local
sockets: the row of the bus when the manifest lists a D-Bus socket, and a warning when it asks for X11
or the kernel is below Landlock V6 (abstract sockets stay open). Without the isolated view they print
no warning about sockets: there the level of the app says it (§9.2).

### 3.4 Update HTTP transport [NORMATIVE]

The transport MUST use HTTPS only (HTTP only toward localhost/test
with an explicit flag, never following redirects); max 3 redirects,
never with an https->http downgrade; global per-request timeout; caps
BEFORE allocating (manifest 1 MiB, index 256 MiB, file 8 GiB); reads
limited to `expected+1` bytes. Incoherent Content-Range, non-206
responses, or bodies whose length differs from the agreed one MUST be
treated as errors; no writes outside the staging dir.

## 4. Index (after zstd decompression) [NORMATIVE]

```
u32  n_chunks
n_chunks x { [u8;32] hash, u64 offset, u32 comp_len, u32 raw_len }
u32  n_entries
n_entries x {
  u16 path_len, path (UTF-8, relative, canonical form: no "//",
    empty segments, "." or "..", no leading or trailing "/")
  u8  kind        // 0=file 1=dir 2=symlink
  u32 mode        // permission bits only (0o777); setuid/setgid rejected by `panpak pack`
  kind=file:    u64 size, u32 n, u32 chunk_id[n]
                // size MUST equal the sum of the raw_len of the
                // indicated chunks (mandatory coherence check)
                u8  flags       // bit 0 ELF file, bit 1 script that sets LD_LIBRARY_PATH itself,
                                // bit 2 the SONAME follows, bit 3 a patch follows; bits 4-7 are 0
                [u16 len, soname]   // only when bit 2 is set: 1 to 255 bytes of UTF-8, no control character, no "/"
                [[u8;32] base, u64 patch_off, u32 patch_len, [u8;32] patch_hash]
                                // only when bit 3 is set: a patch (§4.1)
                u16 ext_len, ext    // the extension area, at most 1024 bytes
  kind=symlink: u16 len, target
}
```

The flags, the SONAME, the patch and the extension area are what `panpak pack` read from or made of the file; they are signed with the index, so a reader that has the index does not
open the tree to know what a file is. A Reader MUST refuse an entry that sets a flag bit it does not know ("update panpak"), a SONAME with no ELF flag, and a
file that is both an ELF file and a script. Bit 0 is set for a little-endian ELF64 file (`ET_EXEC` or `ET_DYN`) whose first 64 bytes are readable; bit 1 for an
executable of at most 64 KiB, whose name has no `.so`, that starts with `#!` and has a line that assigns `LD_LIBRARY_PATH` (not a comment, not `unset`, not another
name that ends in it).

The extension area is a list of entries `u16 type, u16 length, data`, so that fields about a file can be added after the format is frozen (an fs-verity digest is one
that is studied) without a new format. The top bit of the type makes an entry critical: a Reader that does not know a critical entry MUST refuse the package ("update
panpak"); any other unknown entry is ignored. No entry is defined yet. An entry that is longer than the area, or a cut-short entry, makes the index malformed.

Chunk offsets are relative to the start of the file. Chunks are
produced with FastCDC (min 16K, avg 64K, max 256K) — the exact split
parameters are NOT part of the format: a Reader MUST accept any split
that respects the §2.1 caps. `chunk_id` indexes the chunk table:
identical chunks SHOULD be stored once (a Reader also accepts
duplicates, but still verifies them one by one). A Reader MUST NOT presume
any order of the chunks in the file: the index says where each one is. Overlapping chunk
ranges are structurally allowed, but every chunk MUST be verified
independently (§5 point 5).

**Caches that the writer makes.** `panpak pack` writes the file `icon-theme.cache` into every icon theme folder (`share/icons/<theme>/`) that has icons and none, in the format that
GTK 3 and Qt read (the bytes `gtk-update-icon-cache -f -t -i` writes: no image data, the index of the theme ignored). The file is data of the package like any other (it is in the index, chunked and hashed), and
the reader gives it the time of §6.9 so that GTK and Qt keep it. A Reader does not need to know of it.

**The compression level is not part of the identity of the content.** The hash of a chunk is the BLAKE3 of its raw bytes (§5 point 5), and the name of a file in the store
is made of those hashes (§6), so the same file compressed at another level has the same chunks and the same name in the store: an update between a package made at one level and a package
made at another fetches only the chunks that really differ, and a store never holds a file twice because of the level. Only the bytes of the package (the index, with the sizes and offsets of the compressed
chunks, and so the root hash and the signature) change with the level. A Writer MAY use any level (the reference `panpak pack` uses 19 since 2026-11-23, before it 3, and `panpak convert` uses 3; both take `--level`); a Reader MUST accept
any level. A Writer SHOULD make frames whose window is at most 8 MiB (the window of level 19), and a Reader MAY refuse a frame that asks for a window of more than 128 MiB.
Two publications of the same release at two levels are two different packages with two different root hashes, and a release is published once (the rule of the same revision, in the release checks of §3): the level is chosen when the release is made, never changed for a release that exists.

### 4.1 Patches [NORMATIVE]

A file of a new release MAY carry a *patch*: the file written as one zstd frame that uses the same file of the immediately previous release as its dictionary (a
reference prefix, as `zstd --patch-from`). It exists so that a client that has the previous release downloads the difference of a file whose chunks all changed (a program that was
built again, a database) and not its chunks. It is an optimisation and nothing depends on it: a client that does not use a patch downloads the chunks, as always.

*The entry.* Bit 3 of `flags` says that four fields follow the SONAME: `base` (BLAKE3 of the whole file of the previous release that the patch starts from), `patch_off` and
`patch_len` (where the patch is in the patches file, below), and `patch_hash` (BLAKE3 of the `patch_len` bytes of the patch, as they are in that file). They are signed with
the index. A Reader MUST refuse a `patch_len` of 0 or above 2^30 and an offset that with the length passes 2^64. The field belongs to the format; it is not an extension, and
a Reader that does not know bit 3 refuses the package like any other flag it does not know.

*Whole or not at all.* A Writer SHOULD give a package its name only when it is complete and on the disk, so that a stop never leaves a part of one under that name, nor in the place of an earlier package. `pack`, `convert` and `build` write to a file with no name
(`O_TMPFILE`) and link it at the end; where the file system has none, to `.<name>.panpak-partial-XXXXXX` beside the result, locked while it is written: the next run for the same result removes the ones that nobody holds. Only where the result is not a regular file (a pipe), belongs to another user, is a link that leads to nothing yet, or can be written but its folder takes no new file, is it written in place. On a network folder the partial file is `.<name>.panpak-part-XXXXXX` and no run removes it: a lock tells only of this computer.

*The patches file.* A Writer that makes patches writes them one after the other, with nothing between them, in the file that has the name of the package and `.patches`
(`app-1.2.panpak` has `app-1.2.panpak.patches`), beside the package. A client asks for it at the address of the package and `.patches` (an address with a query or a fragment has none) with the
range requests of §3.4. The file has no index, no footer and no signature of its own: each patch is identified, and checked, by the hash in the signed index. A server that
does not have the file, or does not answer, costs the client nothing but the chunks.

*Making.* A Writer MAY make a patch only from the file at the same path in the immediately previous release, or, for a shared library that a new version renamed (`libQt6Core.so.6.12.0` and `libQt6Core.so.6.12.1`), from the one library of the same folder that has the same name without its version, in both releases (no guess between two); never from an older release, and only for a file of at least 64 KiB whose
previous file and new file together are at most 2^28 bytes (the window of the frame is 2^28 at most; the Writer sets the window log to what the two files need, with long-distance matching).
A Writer MUST NOT publish a patch that weighs as much as or more than the compressed chunks of the file that a client that has the previous release would download (the chunks the previous release does
not have). The patch is made when the package is made, so it is signed with it.

*Using.* A Reader that uses a patch MUST, in this order: (1) have the file of the previous release in the installed tree, at the same path or found by the name without version as above, and check that its BLAKE3 is `base` (a file found wrongly costs only the patch: the hash does not match and the chunks are downloaded); (2)
have enough free memory (twice the two files together, and a margin); (3) download the patch and check that its BLAKE3 is `patch_hash` **before** it gives a byte of it to the
decompressor; (4) decompress with the file of (1) as the dictionary, a window limit of 2^28 and an output limit of the size that the index gives for the file, and refuse a frame that
ends before or after that size or has bytes after it; (5) check the result against the chunks of the index like any file (§5 point 5). A Reader that finds any of this wrong MUST fall
back to the chunks of the file. So only bytes with a signed hash reach the decompressor, and a patch cannot make a file that the index does not describe.
## 5. Verification rules (mandatory) [NORMATIVE]

A Reader MUST run these checks, in this order, and MUST reject the
package at the first failure:

1. Read the footer, check magic and version.
2. Read the signature block (§3.0) and verify the manifest signature over the labeled message, then check `[format]` (§3.1.9), `[release]` (§3.1.10) and the field rules of §3.1.1.
3. Verify that the stub bytes (`[0..first chunk)`) match
   `[runtime].stub_hash` (REQUIRED; absent = previous format, rejected).
   No path ever runs or installs a stub different from the signed one:
   `install`/`update`/`doctor` never run any stub, `run` runs only
   the installed runtime.
4. Decompress the index, verify `BLAKE3(index) == root_hash`.
5. Every chunk MUST be verified (`BLAKE3(raw) == hash`) **before** being written to the store.
6. Reject paths with `..`, absolute paths, paths or symlink targets with
   control characters, or symlinks whose target —
   resolved against the directory containing the link — escapes the
   root. Absolute symlinks are always rejected; `..` staying inside
   the root is legal (e.g. `usr/translations/x -> ../share/...`,
   which means `usr/share/...`). A target is resolved as the kernel
   follows it: a link on the way is followed before a `..` after it,
   so two links that each stay inside can lead out together
   (`x/b -> ..` and `x/a -> b/../y`: `x/a` leads to the parent of the
   root), and such a package MUST be rejected; a loop of links, or a
   chain of more than 40, MUST be rejected too. A link that leads to a
   name that does not exist is legal, unless the Reader adds a name on
   its way to the tree: the reference runtime adds `.farm` to the root
   (a link out of the tree) and checks the links after it, `pack`
   rejects a link whose way goes through `.farm`, and a package that
   has `.farm` or `.complete` at its root is rejected. A Reader MUST read the files of
   an installed tree outside the sandbox in a way that cannot leave the
   tree whatever its links are (the reference runtime opens every path
   below the root of the tree with `openat2(2)` and `RESOLVE_BENEATH`,
   or looks at each name without following a link, and `pack` checks
   the links by the same rules on the list of the names).
7. A client MUST NOT run app code before point 4. (Note: on direct
   execution it is the kernel that launches the stub before any
   verification; trust comes from the §5.3 check, which precedes any
   use of the contents.)

A Writer decides much from the content of the files (their kind, the libraries that they need, the lowest glibc). The reference `pack` remembers the hash of what it read, and stops when a file holds something else when it is written: what is signed holds for
the bytes of the package.

## 6. Local store [INFORMATIVE, except §6.1]

*Times in the tree.* A package carries no times. The runtime gives every link and mark of a tree the modification time 2000-01-01T00:00:00Z (`946684800`). A file has the time of its content: `946684800` plus a number of seconds from 0 to 2^25 - 1 (a little more than a year) that is the first four bytes of the name of its blob (the BLAKE3 of the mode and the chunk hashes of the file, §6) as a number, modulo 2^25. A folder has the time of its list, made the same way from the BLAKE3 of `panpak-folder-v1` and, for each entry of the folder in the order of its name as bytes, the length and the bytes of the name and the length and the bytes of `f:` and the name of the blob of a file, `l:` and the target of a link, or `d:` for a folder. A cache file named `icon-theme.cache` has the latest time of its folder and of the folders below it. The same content has the same time in every tree and every version (a file that is shared between trees has one inode, so one time), another content has another time but for a chance of one in 33 million, and the same list has the same time. Three reasons. Qt ignores an icon cache that is older than its folder or than a folder below it, and GTK one older than its folder: the cache takes the latest of them (measured before: 49,000 failed lookups, 0.2 s at the start of qBittorrent, when the time at which each entry happened to be created made the cache older than the folders that sort after it). A program that keeps what it learned about a file or a folder by its time and compares it for equality asks again for what changed and for nothing else: GIMP keeps the time of each plug-in it has queried in `pluginrc`, and with one time for every file it would not see that 43 of the 132 plug-ins of 3.2.8 are not those of 3.2.6 (counted in the signed indexes of the two conversions; measured on the update of 2026-11-24, GIMP 3.2.6 to 3.2.8: 46 plug-ins are queried again at the first start, the 43 that changed and 3 that GIMP always queries, and 3 at every later start); fontconfig keeps the time of each font folder and the number of its entries in its cache; Python (`.pyc` with a time), QML (`.qmlc`), GStreamer (its registry) and the MIME database compare the time of a file or a folder for equality. A program that looks only for files newer than its cache (KDE's ksycoca, which keeps the latest time that it saw) cannot be served by times, since the time of a file is not ordered by version: for them the cache of the app is emptied (§6.9). A Reader of the store MAY give other times (nothing is signed over them); the guarantees above are those of the reference runtime.

Reference-implementation layout (paths under
`~/.local/share/panpak/`):

```
~/.local/share/panpak/
  chunks/<hash>          # (reserved: verified raw-chunk cache)
  blobs/<name>-<mode>      # whole verified files, shared via hardlink across trees; <name> is the BLAKE3 of the mode and the chunk hashes of the file
  trees/<root_hash>/     # materialized tree (hardlinks from identical blobs)
  trees/<root_hash>.langs  # the groups of translations that the tree has (§7.8)
  farms/<root_hash>/     # ABI symlink farm: one link per SONAME (host or bundle, §7)
  runtimes/<abi>/panpak-stub  # installed runtimes (`panpak install-runtime`)
  runtimes/release        # the version of the last release that `install-runtime` put in, written before its files (RELEASE.md)
  bin/panpak-stub -> ../runtimes/<abi>/panpak-stub  # the best installed ABI; launchers use this path
  bin/panpak              # the CLI, for the menu action "Uninstall"; written by `install-runtime`
  packages/<id>@<ver>@<root>.rec  # the record of an installed version (§6.3); `@` is in no app id, the version is escaped (`%XX`), the whole root is in the name; a record with other bytes for the same three (the same files published again with another manifest) gets `@<first 16 hex of the BLAKE3 of the record>` before `.rec`, and a record is never replaced by another one; the store keeps no copy of the package
  abi-cache/             # the cached resolutions (§7)
  captured/<root_hash>.toml  # the environment of the start script of that tree, or why there is none, or the faults of its probes (§7.5); 0600, folder 0700
  pyc/<root_hash>/            # the compiled Python files of that tree, and the mark .complete or .stopped (§7.6); read-only for the app
  pyc/<root_hash>.first       # the list of its first Python files, written when the tree is made; pyc/<root_hash>.lock, pyc/<root_hash>.fails
  staging/<id>/<root>/   # the chunks of an update that is being downloaded, one file per chunk
  apps/<id>/current -> ../../packages/<record>
  apps/<id>/previous -> ...   # a record again, for rollback
  apps/<id>/unfinished        # a first install that is not done, or did not end (§6.8)
  apps/<id>/own-programs      # the person allowed this converted app to start the programs that it wrote (§3.1.8)
  apps/<id>/pending -> ...    # a staged update (§6.6), with apps/<id>/pending-state
  apps/<id>/update-state      # the background job's schedule and findings (§6.7)
  apps/<id>/trust           # `key=value` lines: format, root (two while a key is replaced), recovery, source, floor, seen_revision, switch_note, forced_host, floor_version, waived_floor, confirmed (the domain that confirmed the key at the first install; none after a change of the key), key_changed (when the author last changed the key, in seconds since 1970) and host_changed (the last time that the address of the updates changed host: when, the old host, the new one) and installed (when the app was first installed here, in seconds since 1970; missing when an earlier panpak did it), which are only shown, space (§6.11; with another one than the first, the format is 2), and reserved hold (§3.2)
  apps/<id>/full-access     # what the person answered to an app that asks for full access to the computer (§3.1.14)
  apps/<id>/full-access-told  # a notification that was shown said that the app stays protected in spite of a yes; goes with a new answer
  apps/<id>/update.url      # a copy of the update URL of the installed version, or of the one that `install` left waiting for an open app (empty or missing: none)
  apps/<id>/xdg-dirs        # user folders fixed at install (§3.1.4)
  removing/<id>.<n>/        # a removal in progress or interrupted (§9.6)
  userdata/                 # the private homes of the apps, and whose they are (§6.11)
```

Every link that the store writes is relative to its own folder: `current`, `previous` and `pending` (`../../packages/<record>`), `trees/<root>/.farm`, `bin/panpak-stub`, and the links of a farm to a library of the bundle (`../../trees/<root>/<path>`). The one exception is a link of a farm to a file of the system (a library, or the entries `loader` and `gconv` of §7 and §7.7), which is the absolute path of that file. A store therefore works after it is copied or moved to another path (`tests/store_move.py`). A link that is absolute is not read: it is a store of an earlier version, and the command says to reinstall the app. What cannot be relative, because it must be absolute where it is used, lies outside the store: the launcher in `~/.local/bin` (a shell script, not a link) and the menu entry. Every command that opens the store (`list`, `doctor`, `update`, `apply`, `rollback`, `repair`, `remove`, `install`, ...) reads the launcher of each installed app, and when it names another place for the store it writes the launcher and the entry again (only files that panpak wrote). The cache of the resolution is checked against the files and made again when they are not where it says.

Several starts can overlap on a store that does not have the tree yet. The runtime therefore takes an
exclusive `flock` on `trees/<root_hash>.lock` before it builds the tree, checks again whether the tree is
complete once it has the lock (a start that waited then just uses it), builds in `trees/<root_hash>.partial`
(a folder left by a start that was killed is removed first) and publishes it with one rename. The lock goes
with the process, so a builder that dies never blocks the others. Temporary blob files carry the process
number, since two trees can write the same blob at the same time.

Outside the store: launcher `~/.local/bin/<id>` (`exec <store>/bin/panpak-stub run
<store>/apps/<id>/current "$@"`) and `~/.local/share/applications/panpak.<id>.desktop`, whose `Icon=` names a file of the tree (§3.1.3; earlier versions also wrote icons to the user's `hicolor`).

`install-runtime` installs the stub of the runtime, switches `bin/panpak-stub` to the best ABI with one `rename` of a new link, and,
from a release tarball, which MUST NOT be older than the installed version without `--allow-downgrade` (`PANPAK-E4001`, RELEASE.md), replaces `bin/panpak` with the `panpak` of the release; every file is written through a temporary file and
`rename`, so an app that is running keeps its old file and the next start uses the new one. From a single stub it only moves the
link. `install`, `apply` and the rewrite of a launcher copy the running `panpak` to `bin/panpak` when there is none; they, and the check
at every command that changes the installation below, replace one that is older (a higher version, or the same version with a later date of its code); a newer one, a link and a copy that does not say
its version stay. `bin/panpak.version` says the version and the date of the copy (`<version> <date>`), so that the commands that change the installation
(`install`, `update`, `apply`, `rollback`, `repair`, `remove`, `hide`, `show`, `open`, `install-runtime`, `desktop-integration`, `keep-previous`, `allow-internet`, `allow-unsafe-versions`, `allow-own-programs`, `protected-action`, `background`, `doctor --fix`, `gc` without `--dry-run`, `data clear`, `data unlock` and `config set`) compare themselves with the copy by reading one small file: a newer `panpak` (a new build
from the sources, a package of the system) replaces the copy and installs its own runtime at its first such command, with the code and the
lock of `install`, and the background jobs (§6.7) run it from then on; an older one touches nothing, and `panpak doctor` says so. The same build only puts back a sandbox helper that the copy lost (§9.10). A runtime goes in by this way, and at every `install`, only when there is none that answers, or the installed one has a lower ABI, or the same ABI, did not come from a release, and is not of a later build, by the version and the date that each says (`panpak-stub --build-version`). When one of the same ABI stays, the client says why and how to replace it. Every other command (those
that only read, those of an author such as `pack`, `convert`, `build`, `resign`, `release`, `init`, `key` and `keygen`, and a command that is not known) MUST NOT
replace the copy or install a runtime, also when it writes a launcher again (it makes the copy only when there is none): a build run from a test folder against
the person's installation must not change them. With the environment variable `PANPAK_REFRESH_STORE=1` it does: `build.sh` runs `config` with it after a build
from the sources, except with `--no-install`. `build` without `--stub` embeds the runtime that comes with the running `panpak` (the file `panpak-stub` next to it), read where it is: it
does not install it; without that file it stops and says to give one with `--stub`. Run from the copy in the store, the file next to it is the link to the
installed runtime (and so for any `panpak` whose `panpak-stub` leads into the store): `build` takes it only when it comes from the same build (`panpak-stub --build-version` prints `<version> <date of the code>`, the
form of `panpak --version` and `--build-epoch`), else it stops the same way. Nothing in a launcher or an entry names the folder from which `panpak` was
run. The folders `runtimes/<abi>` stay: launchers written before the link existed point into them.

### 6.1 Launcher/runtime contract [NORMATIVE]

The stub MUST refuse packages with `min_runtime` above its own
(`RUNTIME_ABI`; `panpak-stub --abi-version` prints it). Level 1 is the runtime of v1. Level 2 adds the families of a built package (§7.7):
the entry `loader` of the farm, the interpreter `/t/.farm/loader` (§7.4), the choice of the side of the glibc and Wayland families and
`[host].glibc_carried`. `panpak pack` MUST write `min_runtime = 2` (or the higher value given) for a tree with at least one program whose
interpreter is `/t/.farm/loader`: a runtime of level 1 does not make the entry `loader`. Today these are the trees that have `.panpak/glibc/`,
because `panpak build` rewrites the interpreters where it copies the family (§7.4). The
launcher MUST run the package only through the installed runtime;
direct execution of the `.panpak` file is allowed but MUST be limited
to showing the key fingerprint (no trust assumed).

### 6.2 Making the store durable [NORMATIVE for the order; the mechanism is INFORMATIVE]

One rule: **a link is made only after everything it leads to is written back to the disk.** The links are `trees/<root>` (published by a rename of
`trees/<root>.partial`), `apps/<id>/current` and `previous`, and the record in `packages/`. The runtime makes a version durable in this order:

1. the blobs that the tree needs and `blobs/` does not have are written into a work folder of this start (`blobs/.work-<pid>-<time>/`), the kernel is asked
   to write each back as it is written, and when all are written they are synced (one `syncfs` of their file system, or an `fsync` of each: see below),
   then renamed into `blobs/`, then `blobs/` is synced.
   **A blob is visible in `blobs/` only when it is on disk**: whoever finds a blob there, at any time, may link it without syncing it again. A start
   that is killed leaves its work folder, which the next start removes when its process is gone. Every file goes this way, whatever its size: a large file
   is written into the work folder by several threads, each a part of it, and the memory of a start is a chunk for each thread, never a file;
   **A blob that is already in `blobs/` is checked before it is linked**, by `install`, `update` and `repair` alike: every chunk of it, read from the
   blob, MUST have the hash that the signed index gives, and a blob that does not is taken out of the store and made again from the chunks. The file of the
   tree is that very file (a hard link), so a tree that took a damaged or altered blob on trust would inherit it. The cost is one read of the file and
   BLAKE3 over it (see `docs/BENCHMARKS.md`). Before it writes anything, the runtime adds up the size of the blobs that the tree needs and `blobs/` does not have
   (the index gives it) and stops when the free space of the store (what a user that is not root can use) is below that and a reserve of 16 MiB, with a message that says
   so and that nothing was written; a file system that does not say how much is free is trusted;
2. the tree: its folders (their entries are the hard links and links of the tree), the mark `.complete`, and the copies of files that could not be
   linked (one `syncfs` of its file system, or an `fsync` of the mark and of each folder; a copy is synced by an `fsync` as soon as it is written); then `blobs/` is synced on its own, in case it is on another
   file system;
3. the rename of `<root>.partial` to `<root>`, then `fsync` of `trees/`;
4. the record: written to a temporary file, `fsync`, rename, `fsync` of `packages/`;
5. only then the link `current` (written as a temporary link and renamed, then `fsync` of the folder).

The many files and folders of a new version are synced together, twice (before the blobs are named, before the tree is named): by one `syncfs` of
their file system where that is known to write back and commit everything and to report an error of either (ext4, btrfs, xfs and f2fs, on Linux
5.17 or later; before 5.17 `syncfs` drops the error of the commit; a file system of type 0xEF53 counts only when the ext4 driver mounts it, as the
old ext2 driver does not flush the cache of the disk on `syncfs`), else by an `fsync` of each file and folder (FUSE, NFS, SMB, eCryptfs, overlay,
tmpfs, any other file system, an older kernel). The folder is opened before anything is written in it, so the `syncfs` reports every write error
since then, even one that another program was told of first. The few other names (`trees/`, the record, `current`, `previous`) keep their `fsync`.
`syncfs` also writes, and waits for, what other programs have not written back yet on that file system: if one has gigabytes to write at that moment,
the install, the update, or a start that has to make the tree waits for them. That is accepted for what it saves on btrfs, where each `fsync` writes
its own part of the log. The update of Kdenlive 26.08.2 to 26.08.3 (2,354 new blobs), five rounds each, medians (`docs/bench-data/one-sync-2026-12-05/`):

| | `fsync` calls | time | system CPU | bytes written |
|---|---|---|---|---|
| btrfs (a VM, caches dropped), an `fsync` per file and folder | 3,297 | 6.4 s | 4.95 s | 670 MB |
| btrfs, `syncfs` | 23 (and 2 `syncfs`) | 4.7 s | 3.98 s | 619 MB |
| ext4 (the host, warm caches), an `fsync` per file and folder | 3,297 | 5.6 s | 4.74 s | 586 MB |
| ext4, `syncfs` | 23 (and 2 `syncfs`) | 5.8 s | 4.67 s | 586 MB |

On ext4 the `fsync`s cost little once the writeback of each file has been started; there the update was 0.2 s slower (the cause was not measured). The writeback of each file is still started as
it is written (`sync_file_range`): a prototype without it was slower on ext4 (its data is not published). A tree written this way survived 30 kills of
a virtual machine on btrfs and 30 on ext4, in the middle of installs, updates and rollbacks (`tests/power_loss_vm.py`, docs/POWER-LOSS.md).
Blobs that are already in `blobs/` are not synced again, and no rule depends on the clock. A tree that a crash left half made is `<root>.partial`, never `<root>`, and the
next start that needs it removes it (also when it was already read-only) and makes it again.

### 6.3 The record of an installed version [NORMATIVE]

The store keeps one copy of the content of an app: its tree. What stays of the package is the part that a start needs, in a file with its own
magic: the compressed index, the manifest, the signature and a footer, in this order,

```
+---------------------------+
| index (zstd)              |  index_off = 0
+---------------------------+
| manifest.toml | sig (64)  |
+---------------------------+
| footer (80 bytes)         |  magic `PANR\0\1\0\0`, the fields of §2 with index_off = 0
+---------------------------+
```

The signed message is the one of §3.0 (label, `version`, `flags`, `root`, manifest), where `root` is the hash of the raw index, so the signature of the package is the signature of the record and
`verify` reads a record as it reads a package. The record keeps the signature block whole, between the manifest and its footer. A record has no stub and no chunks.

- A reader of **packages** (`install`, `update`, `doctor <package>`, `licenses`, every other use of the footer of §2) MUST refuse a record with
  `PANPAK-E0010`: the magic differs from §2 in its third byte, so no other reader takes one for the other.
- `panpak-stub run` runs a record only when the path resolves to a file directly inside `<store>/packages/`; anywhere else it is `PANPAK-E0010`. A
  record cannot leave the store and be used as a package, and a package cannot be put in the store and run as a record.
- A start with a record needs `trees/<root>/.complete`; without it the start stops with `PANPAK-E2007` (the record holds no chunks to make the tree
  again). `panpak repair <app id>` makes the files right again: the tree is compared with the signed index, the chunks that intact files hold are
  kept, and the others come from the update URL of the app (refused if it now serves another version) or from a package given with `--from`.
- `install` makes the app ready: `panpak-stub prepare` verifies, makes the tree and the resolution (the farm and its cache entry) with the code and
  the stub identity of a start, so that the first start is a cache hit. `update` downloads only the chunks that the installed version does not
  have into `staging/<id>/<root>/`, makes the new tree from the files of the old one and those chunks, checking every reused blob against the signed
  index (`install` does it too, see 6.2), and only then moves `previous` and `current`.
- A file whose blob is in `blobs/` already (the name is computed from the index: two files with the same chunks and mode are one blob, whichever app
  put it there) is not downloaded: `update` and `install` from an address leave its chunks out, and the stub reads the blob against the signed index
  before it links it. A blob that does not match is taken out of `blobs/`; then the chunks that were left out for the store are downloaded and the
  tree is made again, once. So a second app of one build image does not download its toolkit again. The server learns from the ranges which files
  of its package the store has (THREAT-MODEL.md, KL-38).
- `install <https URL>` reads a package by ranges with the code of `update`: the footer, the manifest, the signature block and the index (the same
  checks as a file, `verify_parts`), then the questions of a first install, then only the chunks of the files that the store does not have. The
  tree is made from the record under a work name in `packages/` (`<record>.tmp<pid>`, taken out by `gc` if the process dies); the icons and the
  history of the release are read from the tree, as in `update`, and only then the record gets its name (it may be the record that `current` names:
  the same version installed again). The program at the start of the package is not downloaded: an app runs with the runtime of the
  store, never with the stub of its package. The server must answer ranges (`206`); one that does not is refused and nothing is installed. The chunks are asked for by ranges [INFORMATIVE]: neighbours with at most
  16 KiB between them in one request (the bytes between are dropped), at most 4 MiB for each response, 6 requests at once; a server that answers 429 or 503 is waited for
  as it asks (`Retry-After`) and the rest goes one request at a time; a request that a kept connection lost before any byte of its answer is made once more, on a new connection. Nothing that comes is trusted: each chunk is checked by its hash when it is used.

### 6.4 Locks [NORMATIVE for the order; the mechanism is INFORMATIVE]

- **One lock per app** for the commands that change what is installed: `<store>/locks/<id>.lock`, `flock(LOCK_EX)`, taken by `install`, `update`,
  `rollback`, `repair` and `remove` of that app, waited for up to 60 seconds, 5 for an operation of a front end (then `PANPAK-E2008`). It goes with the process: a command that is killed never
  leaves it held. It is outside `apps/<id>/` because `remove` deletes that folder, and a lock file that is deleted while another process waits for it locks nothing. `<store>/locks/<id>.ask` is another lock, held while the question of §3.1.14 is open.
  `update` lets it go while the chunks come and takes it again before it publishes, and checks that `current` is still what it started from.
- **The copies of the app** hold a shared lock in the runtime folder while they run (`PANPAK-E2002`); `remove`, `repair`, `rollback`, the change of version of an update and an `install` that repairs a damaged app take it exclusively and
  do not wait for it: a command that finds a copy running stops. A start does not take the lock of the app, only the lock of the tree it builds.
- **The tree** has its own lock, `trees/<root>.lock`, taken while a tree is made (several starts or installs that need the same tree wait, and the
  second finds it done).
- **Order**: the lock of the app first, then the lock of the copies (which is only tried), then the lock of a tree; so none of them waits for one that waits for it.

### 6.5 Test points [INFORMATIVE]

A test build (the feature `failpoints` of `panpak-core`, `panpak` and `panpak-stub`) has named points, one at each step of `install`, `update`, `rollback`,
`repair` and of the making of a tree (`install.record_written`, `prepare.blobs_named`, `update.previous_linked`, ...). When `PANPAK_FAILPOINT=<name>`
(or `<name>:<n>` for the n-th hit) is set, the process stops there with `abort`, as a kill does. `tests/failpoints.py` stops every command at every point that the sources name and
checks that the store is whole and that the command run again finishes. A release build has none of this: the macro is empty, and CI
(`scripts/check-no-failpoints.sh`) fails if a release binary holds a name of a point, the message or the name of the variable.

### 6.6 A staged update and its application [NORMATIVE for the order and the checks; the mechanism is INFORMATIVE]

`panpak update --stage <app id>` does everything of an update except the last step: it checks the remote version as `update` does (the signature against the
pin or a succession that the pin signed, the id, the runtime, the glibc, a version that is not older), downloads the chunks the installed version does not have into
`staging/<id>/<root>/`, writes the record, makes the tree and the resolution (`panpak-stub prepare`), and then names the record with the link
`apps/<id>/pending` (after `pending-state`, which holds `needs_accept=1` when the version asks for permissions that the installed one does not have or can do more than it, §3.3; `by_hand=1` says that the person looked for it with `background.updates` off, and while that setting is off neither a start nor the end of the last copy applies it, no notice says that it will, and `panpak list` says how to put it in place: only the person does. When they ask for it while a copy is open it becomes one like any other). `current` is
not changed, so a running copy and a start see the installed version until the staged one is applied. A version that is already staged is not downloaded again.

`panpak update --all [--stage]` runs the update (or with `--stage`, the staging) of every installed app in turn, and an error on one app MUST NOT stop the
others. It MUST NOT accept new permissions: a version that asks for permissions that the installed one does not have is staged (with `needs_accept=1`) and
not applied, and `--all` with `--accept-new-permissions` is refused. The other choices of trust are made for one app at a time as well: `--all` with
`--allow-downgrade`, `--switch-channel`, `--force-host` or `--despite-domain-mismatch` is refused. The exit status is 1 when the update of any app failed and 0 otherwise; an app that
needs a newer Panpak (a signed package that says so, `PANPAK-E0002`) or waits for the user is not a failure. The texts are in `docs/UPDATES.md`.

`panpak apply <app id>` (and the update that `panpak update` makes when the user is there) moves `current` to the staged version, in this order, under the lock of the app (6.4):

1. the staged record is opened and verified again (signature, root of the index); its tree must be complete; if it is the installed version, or damaged, or its files are gone, the link is taken away and nothing else is done; one that was made with a newer Panpak, or that the system does not give, stays staged;
2. the key of the staged version is the pin or a chain that leads from the pin to it (§3.2, checked again here, not trusted from the staging); a key that replaces the pin is written to `trust` as two `root` lines (the old key, the new) so that a stop between the next steps leaves a start that works (the stub accepts either line). The two lines MUST NOT stay after a change that was stopped: `apply`, `update`, `rollback`, `install` and `remove`, before they read the pin and with the lock of the app, look at the installed version (and so does a command that a start of the app launches beside it). When it is signed by the new key and carries a succession from the old one, the change is completed (the new key, its recovery commitment, and the floor as after a complete change); when it is signed by the old key and nothing is staged, the new key is taken out; when the installed version cannot be read, all of them but `remove` stop and say why, and `remove` is the way out when it is damaged (`PANPAK-E1004`; the data stay); in any other case nothing is changed. A change that is completed beside a start is told in a notification;
3. **new permissions**: when the staged version asks for permissions that the installed one does not have, or can do more than it (§3.3, compared again here), it is applied only when the user accepts them (`--accept-new-permissions`, or an answer at a terminal); the stub never applies such a version, unless the person accepted it already while a copy of the app was running. That yes is `accepted=<hash>:<hash>` in `pending-state`, the BLAKE3 of the staged record and of the installed one, written after the link `pending`: it holds for those two records only, so after another staging, a rollback or a stop between two writes the question MUST be asked again;
4. the exclusive lock of the copies of the app is tried: **no copy of the app may be running** (two versions of one app never run at once); if one is, the update stays staged. A version that enters only by `--allow-downgrade` or `--switch-channel` is refused instead (`PANPAK-E2002`) and its staging is taken away, because the next start has no such option; for the same reason `update --stage` refuses the two (`PANPAK-E5001`);
5. `previous` is made to name the installed record, then `current` the staged one (each link written as a temporary link and renamed, then synced), the pin is written with the new key alone, `pending` and its state are removed, then the launcher, the entry, the icons and the pinned user folders of the new version are written.

At the start of an installed app the stub looks for `apps/<id>/pending` (one `lstat`) and, when it is there and does not wait for the user, runs `panpak apply --at-start <id>`: it takes the locks without
waiting, applies and says so on standard error, or leaves the update for later (a copy runs, another command is working on the app, new permissions) and the start goes on with the installed version.
`panpak list` shows a staged update: `update <v> is ready: applied at the next start`, `update <v> is ready: panpak update <id>` for one with `by_hand` while `background.updates` is off, or `update <v> waits for you: ...`.

### 6.7 The background job and its state [NORMATIVE for what it must not do; the rest is INFORMATIVE]

`panpak background [--force] [--exit] <app id>` is the job of one app. It is started in three ways, always detached (its own session), at the lowest CPU priority (nice 19) and I/O class (idle):

- **When the last copy of the app ends**, with `--exit`. The outer stub stays while the app runs; when the app ends and the exclusive lock of the copies (`$XDG_RUNTIME_DIR/panpak/<h>/lock`, §9.2) can be
  taken, and no copy of an older runtime holds the lock where that runtime put it (`$XDG_RUNTIME_DIR/panpak/<id>/lock`), no other copy is alive: the stub lets the lock go and starts the job. It does, in this order, what the app left undone: it applies the staged update (6.6, with its rules: a version that asks for new
  permissions waits), repairs the files that were found damaged (this may use the network), and then does the rest of the job if it is due.
- **At the start of an app** when `apps/<id>/update-state` says the daily job is due (`next_check` is in the past, or there is no file, or `needs_stamp` is not the
  one of this panpak; one small read), 20 s after the start, for the app that never ends.
- **At every start of an app in protected mode** (§3.1.10), at once: only the check and the notice below (1 and 2), for the version that ends the mode. `protected_next` keeps when the next one may be; it is written before the network is used: 10 minutes later, also when the
  search fails, and one hour later when a version was downloaded whole and could not enter, or the disk is full (it would be downloaded again). A staging that nobody watches asks for the room before it downloads. A full disk is said in a notification, once until a search ends in another way (`protected_full`), and at each start when there is no room even for that note. The daily job keeps its own times: `next_check` and `failures` do not change, and a job that was due when the search began is still due after it. At its end the search writes only what it found. Panpak looks, outside the app, which gets no internet for this, and its start does not wait. With
  `background.updates` off nothing is looked for or downloaded.

A start never waits for the network. At a start the stub only does what needs no network and no wait: it applies a staged update when no copy runs (the fallback for what the exit work did not do, for example after a
shutdown), and when files are noted as damaged it says so on standard error with the command (`panpak repair <id>`) and starts the app anyway; an app whose files are missing does not start (PANPAK-E2007, with the same command).
The job does nothing when another job of the app holds `locks/<id>.bg`, or when it is not due (without `--exit`; the search in protected mode has its own time). An update that a person asks for waits for `locks/<id>.bg`, because both download into the same folder: 60 seconds (5 for the `update` of a front end), and at the terminal for as long as the pieces of the download keep coming and six minutes after the last one, which the person reads once. Who stops waiting does not stop the job. The environment variable `PANPAK_NO_BACKGROUND` keeps the stub from starting it at all. A job MUST NOT change what a
running app runs: it stages (6.6), applies only when no copy runs, and repairs only when no copy runs.

1. **The check**, when `background.updates` is on and the app has an update URL: `panpak update --stage` (6.6), so with the same checks of the signature and the pin, and nothing is asked. Success: `failures=0`, next check in 24 h.
   A failure counts in `failures` and the next try is in `3600 * 2^(failures-1)` seconds, at most 24 h.
   An update that this panpak cannot read (`PANPAK-E0002`: a higher `[format].min_panpak` or `[runtime].min_runtime`, or a compression or critical field that it
   does not know; only the end, the manifest and the signature are downloaded) is not a failure: the installed version stays, the state keeps `needs_version`,
   `needs_kind` (`format`, `runtime` or `feature`), `needs_level`, `needs_have` and `needs_stamp` (12 hex digits of what this panpak reads: the format level,
   the runtime ABI, the compression and the critical fields it knows), and the next check is in a week, or at once when `needs_stamp` is not the one of the panpak
   that reads the state. The person is told once per version (`needs_notified`) in a notification, as below, with the way to update panpak that was fixed when it was
   built (while the notice could not be shown, the next check is on the next day, and tries again), and `panpak doctor` says it (`--details` adds the format levels). A check that reads the update clears the note.
2. **The notice of a security update.** A staged version that carries the mark of a security update (`[release].security` above the
   installed revision, §3.1.10) and that is not applied because a copy of the app runs is shown once to the user in a notification, when a session bus exists: of the notification service of the desktop (`org.freedesktop.Notifications`), and of the portal where there is none and the job runs in the scope of an app (elsewhere the portal accepts the call and shows nothing). It says that a restart applies it. One that asks for a new permission waits for an answer of the person (§6.6), so a restart does not apply it: the notice, also when no copy runs, says "A security fix for <name> is waiting for your answer." and, below, "To update it, open a terminal and type: panpak update <id>". A version below the floor is not announced. `notified` keeps the root of the version already announced; a notice that could not be shown is tried again by the next job.
3. **The languages**, when `background.updates` is on: when the person uses a language whose translations the tree of the installed version does not have and the app has an update URL, the
   job adds them as `panpak repair` does, when no copy runs (§7.8).
4. **The verification**, when `background.verify_mb` is not 0: the files of the installed version are read in the order of the signed index from `cursor`, until the megabytes of the day (`verify_day`,
   `verified_bytes`) or 20 s are used, always at least one file; the end of the list is a round (`last_round`, cursor back to 0). A file that is missing or does not match is counted in `damaged`
   (with the first path in `damaged_first`) and the job repairs it as `panpak repair` does when no copy runs; otherwise it is repaired when the last copy ends. `panpak repair` clears the note.
   The reading leaves the page cache as it found it: before a file is read, the job notes which of its pages are in the cache (`mincore` on a mapping that is
   never touched), and after each chunk it drops the others among the whole pages it read (`posix_fadvise(POSIX_FADV_DONTNEED)`), so a big file never
   comes into the cache whole, and once more over the whole file at its end (a page that read-ahead was still bringing in is kept by the kernel the first
   time); a page that was in the cache before the read stays. A page that an app reads for the first time while the job reads the same file may be dropped
   too, and is read again from the disk. When the state of the cache cannot be known (a file of another user), nothing is dropped. The verification of `install`, `update` and `repair` keeps the cache: the files are used next.

`update-state` is a text file of `key=value` lines (`last_check`, `next_check`, `failures`, `cursor`, `verify_day`, `verified_bytes`, `last_round`, `damaged`, `damaged_first`, `notified`, `needs_version`,
`needs_kind`, `needs_level`, `needs_have`, `needs_stamp`, `needs_notified`, `refused_at`, `refused_code`, `protected_next`, `protected_full`; `refused_at` and `refused_code`: when a check last refused a package that is not of the author, or that does not continue the installed version, and the code of the error; emptied by a check that ends well, of the job or of a person, and what the job writes at its end MUST NOT bring back one that was emptied since it began); a reader treats an
unknown line as absent and a bad number as 0, and nothing in it is trusted for anything but the schedule of the job and what to tell the user.

The settings are `~/.config/panpak/config.toml` (`panpak config`, `panpak config set <key> <value>`): `[background] updates = true`, `verify_mb = 64`, `[translations] languages = "<groups>"` (the languages whose translations are written, §7.8; none by default), and `[network] ca_file = "<file>"` (certificate authorities in PEM that REPLACE the built-in list for every download of panpak, for a network with its own authority; a file that cannot be read or holds no certificate stops the download, it never falls back to the list). A file that is not valid TOML means the defaults.

### 6.8 Garbage collection [NORMATIVE for what is kept and for the lock; the order is INFORMATIVE]

`panpak gc [--dry-run]` takes out of the store what no installed version reaches. Liveness is read from the records, never counted:

- **links**: a `previous` or `last_good` of an app that is not kept (§6.10), or that names a record that is gone, is taken out before the records, so that
  no link names nothing (the note `withdrawn` stays until a later update makes a new `previous`);
- **a first install that did not end**: `apps/<id>/` is made with the file `unfinished` in it, which goes when `current` names the version. A folder with that file, or with nothing in it, and with no link of any name is no app: `list` does not show it, and the collection takes it
  away with the note on whose the data would have been (never with data that are there). The floor of an author whose key was pinned is kept first, as at a removal (§6.11). An install that is refused does the same at once. A file `unfinished` beside a link is of a stop just after the install, and is taken away alone. All this holds only when `apps/<id>` is itself a folder and `unfinished` a regular file: a link in the place of `apps/<id>` is never followed to install (`install` stops with an error), and the collection reads the links behind it, so that the records they name stay, and changes nothing there;
- **files in use**: a tree that a program of the person still runs from, or has in memory, or has as its working folder, MUST stay with its farm, also when no record has its
  root, and also when the app is removed: a program that was started from an app with full access (§3.1.14) can outlive the app and its version. A program that cannot be read is
  known by its command line only;
- **records**: the ones that `current`, `previous`, `pending` or `last_good` of an app name, and the ones that any other link in `apps/<id>/` names: a link whose name this Panpak does not know MUST keep its record and all that has its root, as
  `current` does, so a later version of Panpak can keep a version for a reason of its own: such a link MUST be in the folder itself, not in a folder below it, and lead to a record, directly or through other links. When such a link cannot be followed, or the folder of the app cannot be listed whole, the whole app is kept. (What a stop left of a link that was being replaced,
  `<name>.tmp<pid>` with a name that this Panpak knows, is not such a link.) A record made with a newer Panpak, or one that the system does not give, that no link names is kept too, and the collection says so: nobody knows here who uses it. It goes only
  with a `previous` or `last_good` that named it and is taken out by the rule above. Every other record goes (one version of rollback), as does a `.rec.tmp<pid>` of a dead process, and a `*.panpak` in `packages/` that no link names (a package kept by a store from before step 8a: there is no compatibility with that layout);
- **a record that this Panpak cannot open** (made with a newer Panpak, damaged, a read that failed) is not a record that nothing uses. When it is kept, by a link or by the rule above, everything
  below lives for the root in its name (`<id>@<version>@<root>.rec`, §6.3), and for the root in its footer when that is another one: a wrong name can keep too much, never too little. When the name does not say a root,
  or the folder `apps/` or `packages/` cannot be listed whole, the collection MUST take nothing at all, and says so. A removal keeps the tree of a root under the same rule. (A Panpak from before this rule collects the
  files of such a version.) A link `current` or `pending` whose record is gone counts as a record that cannot be opened;
- **trees**: `trees/<root>` and its marks (`.readonly`, `.lock`, `.langs`) live while a kept record has that root; leftovers of an interrupted make or repair (`.partial`, `.damaged<pid>`) go;
- **farms**: `farms/<root>` lives while any record with its root lives. (The farm is named by the root, and a tree is shared by every version with that root, so it cannot be told apart by version.)
- **records of a start script**: `captured/<root>.toml` (§7.5) lives while any record with its root lives, as the farm;
- **compiled Python files**: `pyc/<root>/`, `pyc/<root>.lock`, `pyc/<root>.first` and `pyc/<root>.fails` (§7.6) live while any record with its root lives;
- **blobs**: a blob (`<hash>-<size>`) that no tree links (link count 1) goes, and so does the work folder of a dead process (`.work-<pid>-<time>`);
- **caches and leftovers**: an entry of the ABI cache whose farm is gone, or that is older than 30 days (it is rebuilt at the next start); a download folder in `staging/<id>/<root>` that nothing wrote to for 7 days (at once for an app that is not installed); a runtime `runtimes/<n>` that neither the stable link, nor the best runtime (the highest number that answers), nor a launcher or entry of an installed app names, and only when its number is lower than that of the best one: a higher one may be of a newer panpak, and while none answers none is deleted. Time is used only here, where it decides nothing but space.

**The store lock (a guarantee that does not depend on the clock).** `locks/.store` is a `flock` in two modes. Install, update (and its staging), apply, repair, rollback, remove, and the making of a tree (also by the start of a package that is not installed) hold it
SHARED for as long as they work, and take it before the lock of an app. `panpak gc` takes it EXCLUSIVE without waiting; when it cannot, it does nothing, says that it was left for the next time, and ends well. So a collection never sees work that is half done (blobs named and not yet
linked, a record written and not yet named by a link), whatever the time that work takes. A command that is short of time (the application of a staged update at a start) does not wait for a collection: it leaves its work for later.

`convert` unpacks in a folder of the cache (`<cache>/panpak/convert/held-XXXXXX`) that it holds with a lock on the folder itself. At a Ctrl+C or at the end of the session it goes at once. The kernel lets the lock go when the process ends, however it ends: a folder of the same user with that form of name that nobody
holds is removed by the next conversion and by the collection. A process number would not be enough, since another process can have it. A folder with another name (of an earlier Panpak, or on a network folder, where a lock says nothing of another computer) is left, and `panpak gc` names it.

Other rules: the app lock of each installed app is taken without waiting for long, and an app that is busy, or that has a copy running, keeps everything it has; the caller that holds the lock of an app passes it. A name that is not of the forms above is never touched. The order is
links, records, trees, farms, blobs, then the caches, so that a stop in the middle leaves things that the next run takes out and never a link that names nothing (the test points `gc.*` check it). It runs after an apply (not at a start), after an update or a removal, and when the last copy of an app ends,
always after the command has let go of its own store lock; `userdata/` and the data of the apps are never touched.

### 6.9 The private cache folder [NORMATIVE for what is emptied and when; the mechanism is INFORMATIVE]

The cache folder of an app (the `XDG_CACHE_HOME` of the app, `$XDG_CACHE_HOME/panpak/<id>` on the host) holds only what the app can make again. Some caches take a file for stale only when it is newer than the cache (KDE's ksycoca keeps the latest time of the files it saw; GTK and Qt drop an icon cache that is older than its folder), and the times of a tree come from its content (§6, *Times in the tree*), so a file that changed in an update, or came back with a rollback, may have an older time than a cache made from the other version. So:

- `panpak update`, `panpak install` over another version, `panpak repair` and `panpak rollback` empty the cache folder of the app when they have changed the installed version, unless a copy of the app is running (the lock of the copies, §6.4), in which case they leave it; `repair`, which runs only when no copy does, empties it just before it makes the files right, since its tree has the same root hash and the next rule would not see the change;
- the first copy that starts alone (no other copy runs) compares the file `.panpak-cache-of` of the cache folder with the root hash of the tree that it starts; when it is another one, or the file is not there, it empties the folder and writes the file. This covers a copy that was running when the command ran, and a tree that came by any other way;
- never emptied: `tmp` (the app's `TMPDIR`, which the runtime empties by its own rule, §9.4) and `.panpak-cache-of`; `repair` removes that file, and makes the removal durable, before it empties the folder, so that the next start empties what an error or a power cut left. A link in the folder is removed itself and never followed. The data of the app (`data`, `config`, `state`, the folders that the user granted) are never touched.

### 6.10 Kept versions and the outcome of starts [NORMATIVE for what is kept and when a person is asked; the mechanism is INFORMATIVE]

A client keeps, for an installed app, the installed version, a staged version, and the *last good* version: the last version that worked, named by the link `apps/<id>/last_good`
(the record, as `current` names one). The previous version (`previous`) is kept until the installed version has worked, and always when the person asked (the file
`apps/<id>/keep_previous`, made by `panpak keep-previous`). A rollback goes to the last good version when there is one that is not the installed version, else to the previous one; when the last good version was made with a newer Panpak, or the system does not give its
record, the rollback MUST be refused and nothing changed: another version never takes its place without a word; when it is damaged or missing the previous version comes back, and the command MUST say so before it changes anything (a collection takes out a `last_good` whose record is gone, §6.8: after that there is nothing left to say);
it is refused for a version below the floor (§3.1.10). A version that the pinned key did not sign (the author changed the key after it, §3.2) would be refused at every start: a client MUST NOT
offer it in the question below, a rollback takes the previous version when that one is signed by the pinned key, and with neither it MUST be refused before any link moves
(`PANPAK-E1004`), with the reason. While a copy of the app is open a rollback MUST be refused before any link moves (`PANPAK-E2002`): two versions of one app never run at once on the same data, and it does not wait for the next start as an update does (§6.6), because it is a choice of now and a version that waits must be newer. A client that cannot tell whether a copy is open MUST refuse too. The answer "Go back" to the question below MUST change nothing when another version is installed by then; when the app is open and stays open (30 seconds), the client says so and the question stays pending. A client MUST NOT keep a previous or last good version that is below the floor; the collection takes it out and leaves a note (`apps/<id>/withdrawn`, `floor=<n>`), and a rollback when there is no version to go back to because of it MUST say that the author withdrew it (`PANPAK-E4003`), not that a file is missing. With free space under 2 GiB or under 5 percent the collection (§6.8) drops the last good version first (never
the installed or staged one).

*The outcome of a start.* The process that holds the app counts how each start ended, in `apps/<id>/starts` (lines `root=<hex>`, `good=<n>`, `failed=<n>`; the counters are of the
version `root`; the end of a start of a version that is not the installed one (the one `current` names) is not counted, and a start of another version begins them again). A start is **good** when the app ran for 20 s or more and did not end by a signal that the person or the
system sent; **failed** when it ended within 20 s with a non-zero status or a fatal signal of the program (SEGV, ABRT, BUS, ILL, FPE, SYS and the like); and counts **neither way**
when it ended within 20 s with status 0 (a program that hands over to a copy that runs), by SIGKILL, by a stop signal that the client passed on (the end of the session, a window
closed), or when the arguments were `--version` or `--help`. A good start sets `failed` to 0, and so do the changes of the installed version (an install, an update that is applied, a rollback) and the answer "Try again": the failed starts in a row are forgotten, the good ones are kept, so that the question comes back only after 2 new failed starts in a row (the start that follows "Try again" is the first). After 3 good starts the version is *proven*: it becomes the last good version. After 2
failed starts in a row a client MUST ask the person, in a window, whether to go back to the last good version, when there is one and it is not the installed one; it MUST NOT go back by itself.
The question says the name of the app (not its id), the two versions, and that the documents stay as they are; the answers are "Go back to <version>" and "Try again". The line of
`panpak rollback` says that the documents are not touched and that settings changed by the newer version may not work in the older one: a client cannot undo a migration of the
data of the app, and it does not pretend to. After "Go back" the client MUST tell the person how it ended, in a notification titled with the name of the app: that the app is back to the version ("<name> is back to version <old>. Your documents stay as they are.") or that it could not go back and why ("<name> could not go back to version <old>: <reason>"; the reason is the first line of the error, without paths (the home of the person and the store, and every word that holds a `/`) and control characters, at most 200 characters, and comes from the client, never from the app; the name and the reason are written in the body with the characters of markup as entities; the version is the one that came back). When the app is open it says that instead ("<name> is open, so it cannot go back to version <old> now. Close it: Panpak asks again the next time you open it."). After "Try again" it says nothing: the app itself is the answer. A notification that cannot be shown (no tool, no bus) changes nothing.

*The window, and the question that nobody answered.* The question is a window of `zenity` or `kdialog`. It MUST open on the answer that changes nothing, and only the answer that the person chose, as the tool names it, counts: a closed window, an exit status and a tool that fails are never a yes. Where neither exists, or no display can be reached, a client MUST ask with a notification with the
two buttons as the only answers (a click on the body is no answer): to the notification service of the desktop (`org.freedesktop.Notifications`, `Notify`) first, and, when the service is
not there, does not show buttons (its `GetCapabilities` does not list `actions`) or does not take it (the call fails, or the subscription to its answer signals fails), to the notification portal (`org.freedesktop.portal.Notification`), and only from a process whose cgroup ends in a scope or service of an app (`app-...scope`, `app-...service`). The service is first because a process that the shell starts from the menu may be in
no application scope (for example `org.gnome.Shell@user.service`), where the portal cannot tell which app it is: it answers `ok` and refuses the notification in silence (`InvalidApp` in its journal, nothing on the screen), while the service takes any caller. From a process that is in no scope of an app a client MUST NOT use the portal: the question stays pending and the line of the command is shown, as with no window tool. The action "Uninstall" (`remove --ask`) leaves the scope of the app for a scope of its own (`panpak-remove-...`, so that the document portal does not take the process for the app) *before* it asks, so for it the portal is never used: with no notification service nothing is asked, nothing is removed, and the command is told. A notification of the service has the action `default` (what a click on the body sends) next to the two buttons, and the hint `resident`, so that a click on the body neither answers nor withdraws it; a notification of the portal has a `default-action` that nobody listens to, so that the shell does not start the app that the portal names. The answer signals of the service (`ActionInvoked`, `NotificationClosed`) are
broadcasts and the number of a notification is small and can be guessed, so a client MUST accept them only from the owner of the name `org.freedesktop.Notifications`, and only for the number that
`Notify` returned. Some services (KDE Plasma 6.8) also let any program put its own text and buttons in the place of a notification with that number. So the name of each button MUST end with a word of at least 128 bits drawn at random for that one notification, a client MUST take no other name for an answer, and with no such word it MUST show no button. This holds for every notification of a client that has a button. A client MUST NOT take a closed or unseen notification, or a window that was closed with the cross, for an answer: a notification that the person dismisses (or that expires) ends the wait at once and the
question stays unanswered; a client MUST NOT count the question as answered until a button was pressed. The process that asks stays alive and
waits for the button for at most 5 minutes on the service (a person who started "Uninstall" may leave for a moment, and the notification is surely shown) and for at most 1 minute on the portal (it can be refused later without a sign, so a question that nobody answers is not held for long), then it withdraws the notification (`CloseNotification`, or `RemoveNotification` of the portal), so that no button is left that nobody listens to. The question is
**pending** from the moment it is asked until a button answers it and the answer was carried out: the file `apps/<id>/pending-question` (`kind=kept-versions`, `root=<record>`) holds it, and one process at a
time (a lock on the file) waits for the answer. At the next start of the app the client asks again when the file names the installed version, and writes one line on its
standard error with the command (`panpak rollback <id>`); a file about another version, or a question that has no last good version to go back to, is dropped. `panpak rollback` ends the
question. With no window tool, no notification service, no portal and no bus, the question stays pending and only the line is shown. The action "Uninstall" is not kept: with no answer nothing is removed.

*An app that did not start.* Every start of an installed app that fails the way §6.10 counts (an exit status other than 0, or a fatal signal, within the 20 seconds) MUST tell the person, with no question and nothing to type, in a notification titled `<name> didn't start` whose body is the reason in the words of the client: the app closed right after starting (with the error code in a terminal and in the question below; in the notification, that it may not work with Panpak and that the reason is behind the button), the app crashed (a fatal signal, or the status 128 plus a signal that is not SIGKILL), or the app was stopped by the system (SIGKILL, or the status 137). When the client itself stops the start before the app runs (the signature does not verify, a requirement of the manifest's `[host]` is not met, a permission is refused, the files of the app are missing from the store, the lock of the app stays held: an error of the client on a plain start of an installed app, with no flag of the stub that starts with `--panpak-`, such as `--panpak-open` with a file; `PANPAK-E2011` (§7.9), `PANPAK-E2012` (§9.4), `PANPAK-E3003` and `PANPAK-E3004` (§9.2), whose first lines hold no file name, are told for such a start too), the same notification is shown and its body is the first line of that error text (`PANPAK-Exxxx: ...`), without paths and control characters, at most 200 characters, with no button (there is no log of that start) and with nothing counted as a failed start of the version. What fails inside the view, after the app's own process is made (the Landlock or seccomp set-up of the inner stub, the set-up of bubblewrap), is not told this way: it ends the process with the status 1 and is seen as the app closing right after starting, with the standard error in the log, and it is counted as a failed start. The reason MUST NOT be taken from what the app printed. Each failed start sends its own notification: a client MUST NOT try to replace a notification of another process (the desktop may refuse it: GNOME Shell 51 accepts a new `replaces_id` only from the process that made the notification, while it is alive). The notification carries the hint `transient`, so that the desktop shows it and does not keep it in its list, and the question of the second failure in a row (above) is not next to a second notification. At the second failure in a row with a version that worked the question is asked, and its sentence is preceded by the reason, with the error code. The client keeps the last 16 KiB of the standard error of the failed start in `apps/<id>/last-start.log` (mode 0600, because it can hold personal data; written to a temporary file and renamed; in a folder that the app cannot write; emptied at each start; removed with the app) when the standard error of the start is not a terminal, and the notification then has the button "Show details" (only when that file was written: an app that wrote nothing gives a notification without it), which opens that file. The process that shows the notification MUST get the log of its start open from the client that wrote it, for reading only (the client opens it again read-only through the descriptor that wrote it, checks that it is the same file, and closes the descriptor that can write; when that is not possible, for example without `/proc`, the log is still kept and the notice has no button), not look it up by name: a start that follows at once empties the file of that name, and the notice of the first start would lose its button. When the file of that name is no longer the log of its start, the button opens a copy of it, `apps/<id>/shown-start.log` (made only after the click, with the same rules: mode 0600, a temporary file and a rename, never through a link; removed with the app). The file begins with a line of the client's own, so that what opens it never sees, as the start of the file, bytes that the app chose; it is created new (never through a link) with the mode 0600. The standard error of the app goes on to where it went before: the client copies every byte at once and never holds the app back. When the standard error is a terminal the client captures nothing, writes the reason there, and shows no notification that the app did not start. The question of the second failure in a row is not held back by this: a start from a terminal that is the second failure of a version, with an earlier version that worked, still shows the question of the kept versions (it did so before this notice existed; a known defect, to be dealt with in step 14, the programs of the terminal). With no notification service nothing is shown and the log stays.

*Privacy.* The outcomes never leave the computer: they are a few numbers in a file of the store, read by the client and the runtime, and no client sends them anywhere. The file
is not trusted for anything but this question: a damaged or edited file can make the question appear or not appear, and it changes no version.

### 6.11 Whose the data of an app are [NORMATIVE for what is kept and what is asked; the names are INFORMATIVE]

The pin of an app (§3.2) goes with the app, and its data can stay. A client MUST keep, beside the data and outside every view, whose they are:

```
~/.local/share/panpak/userdata/
  <space>/                   # the private home of an owner of an id
  .owners/<space>            # the owner of a set of private folders (a space); 0600, folder 0700
  .floors/<hash of the id>   # the warnings of the author of an app that was removed; 0600, folder 0700
```

*A space* is everything that an owner of an id has on this computer: the private home and the cache, the temporary files and the shared memory, the folder in the runtime folder with the lock of its copies, and its name on the
desktop. The space of the first owner of an id has the name `<id>`, and the name on the desktop `panpak.<id>`: the names that an app always had. Another owner has `<id>@<16 lowercase hex digits>`, and on the desktop
`panpak_<16 digits>.<id>`; the digits are drawn at random and MUST NOT be made from the key. No folder, lock or name of one space is ever opened, cleared or removed for another one. The folder `apps/<id>`, the launcher and the
lock of the commands are one for each id: two owners of an id are never installed at once. The file has `key=value` lines: `format` (1), `space`, `id`, `kind` (`built` or `converted`), `key` and `recovery` (the pin), one `earlier` for each key before it, `floor`,
`floor_version`, `waived_floor`, `seen_revision`, `package` (the signed hash, for a converted app), `name` (the name of the app, written when it is removed), and last `check`, the BLAKE3 hash of everything above it. `born=replaced`, `choice=pending` and `left=1` are said below. Lines that are not known are
kept. The file `apps/<id>/trust` names the space of the installed app (`space`), and that name decides, whatever the files of the owners say. With a space that is not the first one its `format` is 2: a client that knows
only 1 stops there, instead of opening the data of the first owner. A `format` of 2 without such a space, and such a space with a `format` of 1, are a damaged record. When the key record of an installed app cannot be read, or is missing, the space is not known, and the first one MUST NOT take its place.

*Which space a package opens.* The installed app: the one that its key record names. A package that is started from its file, or installed where no app is, in this order:

1. the space of the installed app, when the package is of its owner (for a converted app: it is the same package, by its signed hash);
2. the one whose file has the same key and the same recovery commitment, and the same `kind`; for a converted app also the same `package`, since one key signs everything that a person converts;
3. the one of an owner that the package continues by a valid succession; never for converted apps, never one with `born=replaced`, and not while the file of another space of the id is damaged (it may be of a later key);
4. none: a new one. `<id>` when nothing of the id is there, else a name with an `@`. It is made under the lock of the id, after the search was done again there. It has `born=replaced` when the owner of another space replaced
   the key of this package: a later key of that author never gets it.

When 1 to 3 find more than one (a copy, or a file that was started before the installed app came to the same key), all are of the owner of the package: `install` asks at a terminal which one; a start, and an install with nobody to ask, take
one that a person chose before one with `choice=pending` (an answer puts it in the files of the others), one with data before one without, then the one that saw the latest version, so every start takes the same. A start by a later key of the owner writes that key in the file of the space: the key before does not open it any more. The person is told which one is used: by `install`, by a start of a package file (on the standard error), and by `panpak data <id>`.

*What a person is asked.* Data of an owner that is known are nobody else's: a package of another author gets a new space, with no question. The space of the installed app is never offered to another package, whatever its file says. A client MUST ask when there are data that nothing says whose they are,
and when the data are of a converted app and the package is not that one, or the other way round. `install` asks at the terminal: "no" installs with a new space; between a converted app and another package it is a choice
between 1 and 2, with nothing chosen beforehand. A package that is started from its file asks, in a window or at the terminal, only for data that nothing says whose they are, and "from scratch" is the default. With no way to ask,
and with `--yes`, the package gets a new space, whose file has `choice=pending`: the question comes back at the next occasion, until it has an answer. The person is told when a package starts without data where there
are some. `--use-existing-data` gives the only data that a question would be about, and is refused when there are more, or when they are of another author.

*Giving data to a package.* Only after a yes, with no copy of an app on them. The documents and the permissions that the desktop keeps for that name MUST go first, from every table of the permission store that names it (as `panpak.<id>` or, as GNOME writes it, `panpak.<id>.desktop`; in the table `documents` only the first), and the store MUST be asked again. It is told to delete also when it shows nothing for a table whose file names the app: after a write that failed it forgets what is still on the disk. The documents that are in no table (a drag) are taken back from the document portal when it runs. When something is left, or the store cannot say (it is on the disk, and there is no session bus), the data are not given.
The same holds when the name `<id>` goes to a new owner with nothing in it: when they cannot be taken away, that owner gets a name with an `@`. The new owner is written before the spaces that it leaves, so a stop in between leaves data that are found. The
warnings of the owner before are kept. The space that the package had, if any, gets `left=1`: it is listed, and not found by its key any more.

*Deleting.* `panpak data <id>` lists the spaces, their size and whose they are. `data clear` deletes the space of the installed app; `remove --purge-data` too, but for the files that look like documents, and then the file of the owner stays with them (§9.6); with no app installed and more than one space, the person names it
(`panpak data clear --space <name>`; `remove --purge-data` then removes nothing and says so). What was asked about is looked at again once the locks are held, and nothing is deleted when it changed. They MUST NOT delete data whose owner is not certain, and say why: no file, a damaged one, one that is of a newer client, an installed app whose key record cannot be read: its removal takes the app and its entries on the desktop, and nothing of any space. `data clear --unknown-owner` deletes them after a
question that `--yes` does not answer.

*The owner* is the pinned key, or a key that a valid succession (§3.2) makes from it. Only forward: a key that was replaced is not the owner any more. An `earlier` key is a key that was the owner
on this computer, or one that signed a step of the chain of a package (`from`) with every step after it signed too. A key that a step only names (`to`) MUST NOT be taken: it signed nothing.

*A key record of the app that is not whole, or that is of a newer client* (§3.2, §6.6), is never copied here: it is not a record that says less. At a removal the key, the recovery commitment and the floor are then taken from the installed version, which the pinned key signed. It knows only its own floor: a higher one that was seen later stays only if it was written here before. When it is the
installed version that cannot be read, and the key record is whole, they come from the key record. A space in `trust` that is not of the app is an error.

*When it is written.* After every change of the pin or of the floor, before the folder of the app goes away in a removal, and once for an app that was installed before this file existed: by the
next command that changes the installation, or beside the next start of the app, which it never delays. No file of the app is read, copied, moved or changed for it, and no path of the app
changes. A stop at any point leaves an app that starts and work that the next command does again. A client says so in `doctor`, with what to do, when
it could not do it more than once, when the file is damaged or of a newer client, and when it cannot be written now; a start stops trying after 5 failures, a command does not.

*A file that is damaged* (its `check` does not match, its `space` is not its name, a field is missing) means that the owner is **not known**. It MUST NOT be read as "no owner" or as "no floor", and
nothing is deleted because of it. With the app installed the file is put aside (`<space>@unreadable`, never read again) and made again from the installed app. An older
client may have put an app where the data of another one were: when that app is removed the file of the first owner is put aside too, and the data are of neither for sure. A file that cannot be read, or that is of a newer client (a higher
`format`, or a `key` or `recovery` that is well written and of a type that is not known), is not written over, not put aside and not deleted, also when the data beside it are.

*One rule for every file that cannot be used.* The file of an owner of an id, or the file of its floors, may be damaged, unreadable or of a newer client; the file of the space of the installed app does not count, since the app says whose its data are. Then:

- a package file that is started by itself is not started (`PANPAK-E2013`), unless it is of the owner of the installed app. Nothing is changed. The message says why, says first to update Panpak when the file is of a newer client, and names the way out: `install`, and before it the removal of another app of the id that is installed;
- `install` asks one question, the same for every reason: whether to go on (no by default). Before it the client MUST say why, MUST say first to update Panpak when the file is of a newer client, and that a warning of the author may be lost; when no space of the package is
  found, also that the app starts from scratch and where the data that is there stays. That data is not touched, and neither is the file: a client that can read it later finds them. With nobody to ask, and with `--yes`, it stops. `--use-existing-data` still gives the only data
  that a damaged file is about, after the same question;
- a client MUST NOT refuse an install for such a file in any other way.

*When the client cannot write.* A question is asked only when a yes can work. When the client cannot write where an install has to (a folder of another account or without its rights; a read-only disk; a disk without room for the
files that are new), `install` MUST stop before it asks or changes anything, and say which folder, why and what to do. For a folder that is not of the person, or whose rights were taken away, the message has the command that puts it right, with the exact path and for that
folder alone. There is no command when a part of the path is a link: the message says what the link leads to. When a write is denied later, and something in the store is of another account, the message is the same, for
the store. The account in the command is the owner of the home. A client that runs as root while the home or the store is of another account (`sudo` that keeps the home) MUST stop before it writes anything, and say to run the command without `sudo`; a root account with
a home of its own is not refused, and neither are the commands of an author when `SUDO_UID` is not set (a build in a container). A package file that is started by itself
stops in the same way when the folder of these files is of another account, without its rights or a link.

*The floor outlives the app.* A floor (§3.1.10) that a client has seen holds after the app is removed, for the packages of its owner, of every earlier key, and of a key that continues them: such a package is not installed
(`PANPAK-E4003`), and started from its file it runs in protected mode. While the app is installed, a package file of its author is held to the floor of the app; when the key record of the app cannot be read, it is not started. A file that may hold a warning and cannot be used is never "no floor": it stops the start, and `install` asks (above). The floor of a package is the highest one that any space of the id has for its keys. The floor holds when the data are deleted too: then only the floor stays, in a file that names neither the app nor the
key (a hash of the id, and of the id with the key; who knows an id can check it). That file has a line `format` (1) and a last line `check` too; one with a higher `format` is not changed and not taken away. An author who never gave a floor leaves nothing.

*Setting a warning aside.* `panpak allow-unsafe-versions <id>` says what it means and asks (no by default); then the floor, as it is at that moment, does not hold (`waived_floor`). A higher floor
holds again, and so does this one when a version that carries it is installed; a check of the updates that sees the same floor again changes nothing. It is also the way out for a person
whose author lost the key to a thief who set a floor above every version. When a succession by the recovery key is applied, the floors before it do not hold, the one that the installed version carries
included: the one of the new package counts. All of this holds also where the installed version cannot be read (damaged), and after a first install that was stopped before the version was in place.

*A lock that was waited for.* A start, a removal and a gift look again at which space it is after they have the lock of its copies, and stop with nothing changed when it is another one.

*Known limits.* An installed app whose key record names no space (of an earlier client) starts on the data of `<id>` also when the file of the owner cannot be read: the next command of a client that can write it down does. An app that a client from
before this rule installed where the data of another owner were keeps using them until it is removed. A second owner has another name on the desktop: a favourite, a default program and a permission given to the first one are not its own, and have to be given again. Packages converted by one person are signed with the same key, which therefore does not tell two of them apart: the conversion of another AppImage, a newer one of the same app too, is another package for this rule, and a person is asked (above, point 2). An older client that installs an app where the data of another one are, and removes it again, leaves no trace of it: the data are still said to be of the first owner. A package file carries the runtime that starts it: one that was made before this rule still opens the data of `<id>`, whoever owns them. Without the isolated view the name on the session bus is not checked, so two owners of an id that run at once can meet there.

## 7. ABI resolution (`[abi]`) [NORMATIVE]

`panpak pack` compiles `needs` by scanning `DT_NEEDED` of the ELF
files in the tree (union with any declared `needs`; names containing
`$ORIGIN` MUST be resolved against the directory containing them).

`panpak pack` also writes `[host].glibc` (§3.1.11): the highest `GLIBC_x.y` version name that the ELF files of the tree ask of the
glibc libraries (`libc.so.6`, `libm.so.6`, `libpthread.so.0`, `libdl.so.2`, `librt.so.1`, `libresolv.so.2`, `libutil.so.1`, the loader
and the like; read from `.gnu.version_r`; `GLIBC_PRIVATE` does not count). A declared value can only raise it, never lower it.
A tree that carries its own glibc (world B) gets none from the files. A tree that carries the glibc family of §7.7 is not in world B: it gets
`[host].glibc` from its files like any tree (the files of `.panpak/glibc/` and `.panpak/wayland/` do not count), and `pack` also writes
`[host].glibc_carried`. The value is a version of two to four numbers (`2.39`).
`install` and `update` MUST refuse a package whose `[host].glibc` is higher than the glibc of the system, unless the package has a
`[host].glibc_carried` that is not lower and the glibc of the system is at least the floor of the runtime (§7.7) (`PANPAK-E2005`), with the
versions in the message, before anything is downloaded or written; a system whose glibc cannot be read (musl, a `libc.so.6` that cannot be read)
is not refused by this check. The glibc of the system is the highest `GLIBC_x.y` that its `libc.so.6` defines: what a file can ask of it.
The stub resolves at SONAME granularity (names, not symbol versions
yet). **What the bundle carries** is the inventory of its tree: the names that a `DT_NEEDED` can ask for, in this order of precedence: (1) files and
links named `lib*.so*`, and the loader; (2) any other regular ELF file, by its file name (FreeCAD calls its modules `Mesh.so`, `Part.so`), and a link with
`.so` in its name that leads to a file of the tree; (3) the `DT_SONAME` of every ELF file when it differs from the file name. A later kind never replaces an earlier one, and
among files of one kind the path in alphabetical order wins. A reader that has only the index of the package (`panpak doctor` before the first start) knows names
only: it takes `lib*.so*`, the loader and any file with `.so` in its name. The resolution has two worlds:

- **world H** (no glibc in the bundle): a library that is in the bundle
  comes from the bundle, and one that is not comes from the host
  (`ldconfig -p`, fallback to scanning `/lib*` `/usr/lib*`). Four additions
  follow, decided from the files, never from a version number:
  1. *The system first*, in two lists.
     1a. *Only from the system* (the host wins when it has the library, and the build does not copy it): the glibc family
     (`ld-linux*`, `libc`, `libm`, `libdl`, `librt`, `libpthread`,
     `libresolv`, `libutil`, `libanl`, `libBrokenLocale`, `libmvec`,
     `libthread_db`, `libcidn`, `libnss_*`), the graphics libraries that must match the driver (`libvulkan`, `libgbm`, `libdrm`, `libdrm_*`,
     `libxcb-dri3`, `libnvidia-*`), `libxcb.so.1` (the X11 client library: the runtime chooses how an app with `x11` reaches the display
     from the system's copy, §9, so the process uses that copy; a start script can still put the folders of the app first, so §9 reads the
     app's copies too), and the Wayland client libraries (`libwayland-client`, `libwayland-egl`, `libwayland-cursor`), which the
     host's EGL calls into and which must be the same copy in the process (measured: a bundled 1.23 next to a newer host Mesa made
     `eglGetDisplay` fail). Two exceptions, for a package that carries them in its reserved folders: the glibc family of `.panpak/glibc/` and the
     Wayland family of `.panpak/wayland/` follow §7.7, which chooses one side for the whole family, so that the process still has one copy.
     A copy of these libraries anywhere else in the tree keeps the rule of this list. An entry MUST be on every supported desktop by default, with a check: glibc is what the runtime needs; `libvulkan.so.1`,
     `libgbm.so.1`, `libdrm.so.2`, `libdrm_amdgpu.so.1`, `libdrm_intel.so.1`, `libxcb-dri3.so.0` and the three Wayland libraries were found by
     `ldconfig -p` on a default install of Fedora 45 Silverblue and of Ubuntu 26.04.1 (2026-12-01; the raw files in `docs/bench-data/glvnd/`,
     test 6); `libxcb.so.1` was found on default installs of Ubuntu 24.04.5, Ubuntu 26.04.1 and Fedora 45 KDE (2026-12-19,
     `docs/bench-data/libxcb-path-2026-12-19/`); `libnvidia-*` is the NVIDIA driver itself, present when that driver is. An entry without such a check does not go on the list.
     1b. *The system preferred, the package as the fallback*: the libglvnd family (`libGLdispatch.so.0`, `libGL.so.1`, `libGLX.so.0`,
     `libOpenGL.so.0`, `libEGL.so.1`, `libGLESv1_CM.so.1`, `libGLESv2.so.2`), the only one on this list. It is atomic, with its own order.
     "The system has the complete family" means: the system has `libGLdispatch` and every member that the package carries or asks for. Then all
     those members come from the system; otherwise all from the package. Never a mix. For built packages, which carry all seven, this is the same
     as the rule before. The reason: the real rule is "never dispatchers of two different libglvnd"; "complete" is measured on what the app uses.
     `prefer_host` names the whole family or none of it: a package whose `prefer_host` names a part of it while it carries a member is refused
     at the start, and `panpak build` refuses such a `collect.prefer_host`.
     A name that only a module asks for (§7.2) and that neither side has is not a member: that module is not available, the app starts,
     and `panpak doctor` names the library and the modules that will not load. A name that only modules ask does not count for "complete"
     either (rule 3): it comes from the side chosen when that side has it, and otherwise it is not available. When every name that the app
     asks is one that only modules ask, every member counts. When
     `prefer_host` names the whole family, all the members come from the system, and one that the system lacks stops the start.
     When neither side has all the members, the start is refused: a member that neither has is named as a missing library, and otherwise the
     message says that the family is incomplete on both sides. A package that has none of the family (built before this rule) follows the same
     rule when the system has all the members it asks for, and otherwise the rule of each name, so a missing one stops the start. With glibc in the
     bundle (world B) the bundle's members are used when it has all of them. The symbol check (4) never moves them. The reason: `libGL`,
     `libOpenGL` and `libGLESv*` jump into `libGLdispatch` by fixed slot numbers, the order of all the functions of the `gl.xml` of their release,
     and nothing checks that the two sides are of the same release; `libOpenGL` 1.5.0 next to `libGLdispatch` 1.7.0 died with SIGSEGV in 5 runs of 5, while the
     whole family of 1.5.0 or of 1.7.0 worked with the same Mesa (both built from their sources in the build image, 2026-12-02; the script and its output
     in `docs/bench-data/glvnd/mixed-dispatchers/`). Between the dispatchers and the drivers (Mesa, NVIDIA) there is a versioned interface, so a package's family works with the host's
     driver (measured with Mesa 26.0.8 on Ubuntu 26.04 and Mesa 26.2.7 on Fedora 45, EGL and GLX, `docs/bench-data/glvnd/`). A package whose tree asks for one
     of the seven SHOULD carry all seven, and `panpak build` puts them in (`docs/SOURCE-BUILD.md` §6.7): Ubuntu 26.04 by default has neither
     `libOpenGL.so.0` nor `libGLESv1_CM.so.1`, so without the family in the package such an app does not start there.
     `libglapi` and `libxcb-dri2` are on neither list: they are internal to Mesa (Mesa 25.2 and later do not use `libglapi`), Fedora 45 and Ubuntu
     26.04 by default have no `libglapi.so.0` and Ubuntu 26.04 has no `libxcb-dri2.so.0`; the build stops when a file of the tree asks for one of
     them, and a package made by hand that carries one uses its copy (the general rule).
     The list 1a is a subset of the AppImage excludelist
     (<https://github.com/AppImageCommunity/pkg2appimage/blob/master/excludelist>):
     only the entries for which the system MUST win. Panpak differs from that list for libglvnd: the excludelist leaves all of it to the
     system (for `libOpenGL.so.0`: "excluding it should not cause any problems"), and a system without `libOpenGL.so.0`, like Ubuntu 26.04 by
     default, then cannot start the app; so libglvnd is in 1b. The other entries of
     that list (X11, fonts, audio, GLib) are not exceptions: a package that
     wants the system copy of one of them says so with `prefer_host`.
  2. `libstdc++.so.6` and `libgcc_s.so.1`, when both the host and the bundle
     have them: the copy that offers every symbol version
     (`GLIBCXX_*`, `CXXABI_*`, `GCC_*`) that the entry, the executables next to
     it and the chosen libraries ask of it (`.gnu.version_r` against
     `.gnu.version_d`); if more than one does, the one with the newest
     versions; if none does, the one that offers more; the bundled one on a tie.
  3. *Atomic families*: all of a family comes from the bundle or all from the
     host, never a mix, because the libraries of a family are built against
     each other and a mix dies with missing symbols (observed: a bundled GLib
     older than the system `libgobject`, `g_free_sized` not found). If the
     bundle has every library of the family that a main program needs (the
     *required* names of §7.2), the bundle is used; otherwise, if the host has
     them all, the host; otherwise each library follows the general rule. A name
     of the family that only modules ask (or only secondary programs, except a
     name that a built package needs for them and does not carry, §7.9) does not count:
     it comes from the side chosen when that side has it, and otherwise it is
     not available (the modules that ask for it do not load, §7.2), never from
     the other side. A name that a library of the system asks counts when that
     library counts (a main program needs it, directly or through other
     libraries that count), and so does a name that a library of the tree asks
     when that library counts only through a library of the system: the report
     knows only the files of the tree, followed from the main programs. A family that no main program uses counts every name, and
     so does a package without the report of the modules. The families are: Qt (`libQt5*`,
     `libQt6*`, `libKF5*`, `libKF6*`, with the core library in the bundle, and
     the rule below for a package that keeps its own Qt); GLib
     (`libglib-2.0`, `libgobject-2.0`, `libgio-2.0`, `libgmodule-2.0`,
     `libgthread-2.0`), whose side is chosen by the rules of the GLib family
     (§7.7) before this rule when the family applies, so that only that side is left to it; GTK with the libraries whose types it shares (`libgtk-*`,
     `libgdk-*`, `libgdk_pixbuf-2.0`, `libatk-1.0`, `libatk-bridge-2.0`, `libatspi`,
     `libpango-1.0`, `libpangocairo-1.0`, `libpangoft2-1.0`, `libpangoxft-1.0`,
     `libcairo`, `libcairo-gobject`, `libepoxy`, `libgraphene-1.0`); GStreamer
     (`libgst*`); FFmpeg (`libavcodec`, `libavformat`, `libavutil`,
     `libswresample`, `libswscale`, `libavfilter`, `libavdevice`, `libpostproc`).
     *A package that keeps its own Qt.* A package that carries the core of Qt
     (`libQt5Core.so.5`, `libQt6Core.so.6`) and is built from source keeps
     that Qt whole: its copy for every Qt name it carries, never one of the
     system's; a Qt name that a main program needs and the package lacks is
     an error when the app is made ready. A conversion (§7.9) keeps its Qt when
     a file of its tree asks the private API of it (`Qt_5_PRIVATE_API`,
     `Qt_6_PRIVATE_API` in its version needs): such a file (a platform plug-in,
     often the program itself) runs only with the Qt release it was built with
     (a platform plug-in of Qt 6.10 does not load with Qt 6.11, and the app
     aborts). The runtime reads the entry, then the ELF files of the inventory
     that are not Qt libraries, in name order, at most 4,096 files with the entry; past
     that a conversion keeps its Qt. A name that only modules ask and the
     package lacks is not available. `prefer_host` still wins, and the symbol
     check never moves a Qt that the package keeps.
  4. *Symbol check*: after these rules the runtime reads the ELF files of the
     entry, the ELF files in the folder of the entry, the chosen libraries, the loader and the
     system libraries that those need in turn (in the inventory, or next to the file that
     needs them or in a folder directly below it), and looks for non-weak undefined
     symbols (with their version names) that none of them defines; symbols asked
     of a library that does not count in rule 3 (one that only modules need,
     §7.2) do not count. A file cannot load, and is left
     out, when one of its libraries is found nowhere, or when one of its libraries is itself
     such a file: its undefined symbols do not count and its symbols are not offered to the
     others. The entry and the loader are never left out. A library is found when it is
     chosen, in the inventory of the system, next to the file or in a folder directly below
     it, in a folder of the file's `DT_RUNPATH` (or `DT_RPATH`), or in one of `/lib64`,
     `/usr/lib64`, `/lib/x86_64-linux-gnu`, `/usr/lib/x86_64-linux-gnu`,
     `/lib/aarch64-linux-gnu`, `/usr/lib/aarch64-linux-gnu`, `/lib`, `/usr/lib` (inside the
     root of the system that is checked). A place in the tree is looked at as every read of
     the tree (§5, point 6: a link that leads out of it finds nothing); a place of the copy of
     a system that `floor-check` checks is looked at inside its folder (a link or a `..` of
     it never leads out). A relative `RUNPATH` folder of a system file that is
     not written from `$ORIGIN` is not looked at. So that the runtime never looks at a path
     that a package names, these count as found with no question to the file system: a name
     that begins with `ld-linux` or is `ld.so`; a name that is not a plain file name (empty,
     with `/`, a control character, or `.` or `..`); a `RUNPATH` folder of a file of the tree
     that is not written from `$ORIGIN` (or `${ORIGIN}`), or that leaves the tree. The answer for one name is the
     same for every file of a folder with the same `RUNPATH`, and is found once. Each check is
     bounded, together with the search for the system libraries next to the files: at
     most 1,000,000 steps (one for each pair of a file and a library, each folder of a
     `RUNPATH`, each place looked at, and each entry of a folder that is listed; a folder where
     a library is looked for is read only up to the steps that are left, while the folder of
     the entry, whose files the check reads, is read whole), and the checks
     of one resolution keep at most 16 MiB of paths and names; past a bound the check stops
     looking, and no file is left out. A place that is one of the files read asks nothing and
     costs only the step of its pair. A resolution runs the check at most 27 times (once and
     once after each step below, for each of at most three passes: the package's GLib family
     may be resolved again without the members that only modules ask, and again by the
     atomic rule when it does not apply, §7.7). If undefined symbols remain, it moves to
     its other copy (bundle to host, or host to bundle) every library whose other
     copy defines one of them, together with the rest of its atomic family (only
     if every member has that other copy), and checks again. A step counts only if
     it lowers the number of undefined symbols; otherwise it is undone and those
     libraries are not tried again. It stops when nothing is undefined, when no
     library can move, or after 8 steps. It never moves a library of exception 1,
     `libstdc++` or `libgcc_s` (exception 2), a library named in `prefer_host`,
     a Qt that the package keeps (rule 3), nor anything in world B. If symbols remain undefined,
     the app still installs and starts, the runtime prints a warning with the
     files and symbols when the resolution is computed (by `install`, `update`
     and `repair`, or at a start whose cached decision no longer holds), and
     `panpak doctor` shows the same detail; `panpak doctor --details` also names the files
     that were left out and, for each, the first library in sorted order that is found
     nowhere (else the first that cannot load).
  The cached decision is valid while these are unchanged: the verified root and
  the `[abi]` fields, `[host].glibc` (which chooses the side of a glibc family, §7.7) and entry of the package, the stub that runs, the kernel
  release, `/etc/ld.so.cache` (which `ldconfig` rewrites when a package manager
  updates a library), and every system file the decision looked at, also the
  libraries it did not choose and the loader (path, device, inode, size,
  modification and change time); the files that the lookups of the check above find, without
  reading them, are not among them, so a library added to one of those folders without a
  change of `/etc/ld.so.cache` counts from the next resolution. For a package with a family of §7.7 these
  files include the system's `libc.so.6` and `libwayland-client.so.0`, whose
  versions and symbols choose the side, also when the family wins and the
  system copy is not linked. A hit costs the key and one `stat` per system
  file, and runs no other process.
  The decision is made when the resolution is computed, at the first start of
  an installed package and again when the package, the kernel or the library
  inventory changes (it is cached in the store); it is not part of the package,
  so the format does not change. Before this rule the host won in world H.
- **world B** (glibc in the bundle, outside `.panpak/glibc/`: a converted or hand-made tree; a converted tree whose glibc the system's is
  enough for is not in world B, §7.9): everything in the bundle comes
  from the bundle, loader included (`ld-linux` run with
  `--library-path`). A package made by `panpak build` is never in world B: its glibc is the family of §7.7, or the system's (§7.4, "A package for outside the view"). The glibc family (loader+libc+libm+...) is
  atomic: mixing builds dies with `GLIBC_PRIVATE` or
  `version GLIBC_X.YY not found` (both observed in tests). Only
  `prefer_host` (e.g. libGL) and SONAMEs missing from the bundle come
  from the host.

For each decided SONAME the stub creates a symlink in `farms/<root>/`
(to host or bundle); when the package or its needs have a library of the libglvnd family, all its members are decided (`libGLdispatch` and every
name that the package carries or asks for), also the ones that nothing asked for, and their links go to the side chosen for the family, so that a program that opens one with `dlopen` (SDL, GLFW, libepoxy, Qt) gets the
same side as the others. One link is made for every other library of the tree (a name that has `.so` in it and that the inventory of the tree holds: a library of a
plug-in or a module; the link goes to the copy the inventory keeps, in name order; programs and plug-in executables are not linked, and the loader is linked only
as the entry `loader` below). A library name is one plain file name: an
empty name, `.`, `..`, and a name with `/` or a control character are never used (a name that the resolution decided stops the start; one that nothing asked for is left out), because the runtime removes what is at the path of a link
before it makes it. The runtime launches with that
`LD_LIBRARY_PATH`, which is the farm (written relative to the program, with the folder of the program in front in one case, section 7.1): per-lib control,
one folder to search, and the same list at every start (earlier the value also named a folder of the tree for each folder that held a library, in an order that changed from one resolution to the next).

**The loader is an entry of the farm.** For a package with a program, the farm has the entry `loader`, a link to the loader of the side chosen for
the glibc family: the family's loader in `.panpak/glibc/` when the package carries the family and it wins (§7.7), the system's loader otherwise (the
path that the system's own programs name, `/lib64/ld-linux-x86-64.so.2` on x86_64 and `/lib/ld-linux-aarch64.so.1` on aarch64). The programs
of a built package name it as their interpreter, `/t/.farm/loader` (§7.4), so the loader is chosen at every resolution, like a library, and never
fixed in a file. The name `loader` is kept: a library of the tree with that name is not linked. A program whose interpreter is another path
(a converted or hand-made package) keeps it; world B keeps its `--library-path`.

The decision closes over the transitive closure at a fixed point: the
`DT_NEEDED` of already-decided libs (read from the real files, host
or bundle) are decided with the same policy. Without this (in the time when `LD_LIBRARY_PATH` named the folders of the tree), bundle
libdirs in `LD_LIBRARY_PATH` would shadow system libs for transitives,
mixing versions (observed: newer host libgio + older bundle
libmount). Never a silent fallback: a missing library that a main program needs stays a hard
error; one that only modules need is left out, and said (§7.2). One that only secondary programs need is left out for a conversion (§7.9), and is an
error for a package built from source.

Libs in `prefer_host` MUST never be substituted: if missing on the
host it is an error, never the bundle. `prefer_host` + included glibc
is a combination rejected by `panpak pack`.

The Qt/KF families (`libQt5*`, `libQt6*`, `libKF5*`, `libKF6*`) follow
the same atomicity as glibc: if the bundle covers ALL the required names of the
family, the whole family comes from the bundle; otherwise, if the host
covers all of them, the whole family comes from the host. Only if
neither coverage is complete does it fall back to per-SONAME rules
(known mix risk: see NOTE v1 below). A package that keeps its own Qt follows rule 3 instead.

### 7.2 The report of the modules [NORMATIVE]

No author declares a library optional. `panpak pack` reads the ELF files of the tree and writes `.panpak/modules`, a file of the tree (so the signed index covers
it) whose BLAKE3 hash, in 64 lowercase hex characters, is `[abi].modules`. A *program* is an executable ELF file with an interpreter whose name has no `.so`. The
*main* programs are the ones that the entry runs (below); the others are *secondary* programs (a helper that only a plug-in starts, such as the file picker of
LibreOffice's KDE plug-in). The *required* libraries are the names in the `DT_NEEDED` of the main programs and, going through the libraries of the tree (found by
file name or SONAME), of every file that they reach. A library that is not required and that the tree does not provide is asked only by secondary programs or by
*modules*: plugins, extension modules and workbenches that are loaded on demand.

**The main programs.** `pack` finds them from the entry, and never runs a file of the tree to do it:

- an entry that is a program is the only main program;
- an entry that is not an ELF file (a start script) is read as text, at most 1 MiB: every program whose file name is a whole word of it is main. A word is a run
  of ASCII letters, digits and `_.+-`; a word that is the name of a link of the tree counts for the file the link leads to, inside the tree. A file of the tree that
  it names and that is not an ELF file (another script, or a fragment that it sources, with or without `#!`) is read the same way, down to three levels below the
  entry;
- when that finds no program (a script that makes the name of the program when it runs, or an entry that is neither), every program is main, as in the form 1;
- the reading is bounded, since a converted tree comes from anywhere: past 1,000,000 files that the words lead to, or 64 MiB read, every program is main. The
  closures of the secondary programs visit at most 4,000,000 library names in all; past that, every program is main too. These are counts, so the same tree gives
  the same report.

A script that names one program and runs another that it computes makes that other one secondary: a library that it lacks is said at install as a program that will
not work (below), and the loader stops it when it is started. A library of the wrong side is never loaded; the error moves from the install to the start of that
program. An entry that is a program and starts other programs of the tree (a launcher written in C) makes them secondary in the same way.

The file is UTF-8 text. Its grammar (RFC 5234; `TAB` is %x09, `LF` is %x0A):

```
report    = report1 / report2
report1   = header1 *program *needs *module         ; every program is main
report2   = header2 *main 1*secondary *needs *module
header1   = "panpak modules 1" LF
header2   = "panpak modules 2" LF
program   = "program" TAB field LF                  ; a path of the index
main      = "main" TAB field LF                     ; a path of the index: a main program
secondary = "program" TAB field *(TAB field) LF     ; a secondary program, then the libraries it needs (directly or through the libraries of the tree)
                                                    ; that the tree does not provide, that are not required and that are not the loader
needs     = "needs" TAB field LF                    ; a library name (a file name or a SONAME)
module    = "module" TAB field TAB count 1*3(TAB field) LF
count     = %x31-39 *DIGIT                          ; how many modules ask for the library
field     = 1*(%x20-7E / %x80-FF)                   ; UTF-8, no TAB, no control character (C0, DEL, C1), no line or paragraph
                                                    ; separator (U+2028, U+2029), no bidirectional control (U+200E, U+200F,
                                                    ; U+202A to U+202E, U+2066 to U+2069)
```

The first line is the version of the form (`"panpak modules " version`, with `version = %x31-39 *DIGIT`). A Reader that knows the form MUST refuse a file whose first
line is not exactly of this grammar; one that finds a version above the ones it knows MUST refuse the package with "update panpak". A change to the grammar, for a field
or a line, is a new version. Inside a group the lines are in ascending byte order of their first field and no first field repeats; the groups come in the order above. For
a `secondary` line the libraries after the path are in ascending byte order without a repeat, and no path is both `main` and `secondary`. For a `module` line the paths
after the count are in ascending byte order without a repeat, `count` is at least their number, and they are paths of the index. A Reader MUST refuse a report that breaks
any of these, and a file whose BLAKE3 hash is not the one in the manifest. A Reader MUST read the form 1 as a report whose programs are all main. A package that has an
ELF file MUST have the report; one that has none has neither the file nor `[abi].modules`. A Writer MUST give the same bytes for the same tree, and MUST write the form 1
when every program is main, the form 2 otherwise; a tree with a path or a library name that a `field` cannot hold MUST be refused when it is packed (a
report that its Reader refuses would make the package impossible to install). The Writer SHOULD name the file in the error, and the library name when it is one written inside
the file, with every character that a `field` cannot hold written as `\u{<hex>}`, so that the author sees what to rename. In the form 2, the libraries that only secondary programs reach are not counted for the `module` lines.

Resolution (§7) uses it: a library that is not required and that neither the system nor the tree provides is left out, and the app starts. The modules that ask for it do
not load, and `panpak inspect` lists the library as "not available on this system". For a conversion (§7.9), a library that only secondary programs need is left out
in the same way: a secondary program that needs it does not start, as with the original file; `panpak install` names the programs that will not work on this computer
and the libraries each lacks, and `panpak doctor` and `panpak inspect` say it too. For a package built from source such a library is required. A required
library that nothing provides is an error where the app starts, and at install, as before. There is no way for an author to turn this off or on.

A missing library is not written anywhere when the app is installed: it simply has no link in the farm. When it arrives on the system, the program works without installing
the app again. The decision of a start is cached under a key that includes the identity of `/etc/ld.so.cache` (§7, the cached decision); a package manager runs `ldconfig`, which replaces
that file, so the next start resolves again and the farm gets the link. `panpak doctor` and `panpak inspect` compare with the libraries of the system at the time they
run. Known limit: a library copied into a folder of the system by hand, without `ldconfig`, does not change `/etc/ld.so.cache`, and the farm gets its link only at the
next change of that file.

NOTE v1: symbol-version comparison (`VERNEED` vs host) decides only between
the two copies of `libstdc++.so.6` and `libgcc_s.so.1`. For every other library
the §7 resolution applies at equal SONAME, and a possible incompatibility fails
the loader explicitly (fail-closed). `panpak doctor` reads the ELF files of an
installed app and reports the undefined symbols that none of the chosen libraries
defines, after the symbol check above. See also Appendix C.

### 7.1 The library path of the app [NORMATIVE]

The runtime puts the farm, and in the case below the folder of the program first, in `LD_LIBRARY_PATH` of the app (the farm has a link for every library of the package that has `.so` in its name, section 7). An absolute list reaches
every program that the app starts, system programs included (a shell, `zenity`, `flatpak`), and those load the package's
libraries instead of their own: `symbol lookup error`, `no version information available`. So the value is relative to the
program that is run:

```
LD_LIBRARY_PATH=/$ORIGIN/.panpak-lib-<h>/.farm
```

- `<h>` is the first 8 hex digits of the BLAKE3 hash of `app.id`. It is not derived from the root hash: the links below are part
  of the content that the root hash covers.
- glibc replaces `$ORIGIN` with the folder of the main program of the process, in `LD_LIBRARY_PATH` as well (measured on
  glibc 2.39, 2.41, 2.43 and 2.44). The entry becomes `//<folder>/.panpak-lib-<h>/...`.
- **In the package**: in every folder that holds a program there is a symbolic link `.panpak-lib-<h>` to the root of the tree
  (`.` in the root, `..` in `bin/`, `../..` two levels down), and the same link in the root, which is the mark by which the
  runtime knows that the package is made this way. A program is a regular file, with an execute bit, that is an ELF with a
  program interpreter (`PT_INTERP`) and has no `.so` in its name. `pack` refuses a package that has a program and lacks a link
  or has one with another target (`PANPAK-E0009`, with the `ln -s` commands); a package with no program needs none. `build` and
  `convert` make the links. The name `.farm` in the root of the tree is kept by the runtime.
- **In the tree**: the runtime makes `<tree>/.farm`, a link to `../../farms/<root>`, when it makes the tree (before the tree is
  made read-only; it is not part of the package). Before the app is started the runtime checks that the link and the farm folder
  are as they should be, and stops with `PANPAK-E2006` otherwise: with a farm that cannot be reached the loader skips the entry
  without a message and the app would start with other libraries than the ones chosen.
- **For a program of the host** the folder is `/usr/bin` or alike, where `.panpak-lib-<h>` does not exist, and the loader skips
  the entry: the program uses its own libraries. The cost is a failed `stat` and `open` for each entry and library
  (measured when the value held a folder of the tree for each folder with a library: +0.1 to +0.3 ms for a start of `grep` or `zenity` with 11 entries; the value is one entry now).
- **The folder of the program first.** When every library file (a name with `.so`) in every folder of the tree that holds a program, and in its subfolders
  three levels down (the loader also searches `glibc-hwcaps/<level>/` and, before glibc 2.37, `tls/` and the folders of the hardware, before the folder
  itself), is the copy that the farm links for its name, and the tree has no glibc of its own, the value is `LD_LIBRARY_PATH=/$ORIGIN:/$ORIGIN/.panpak-lib-<h>/.farm`. The loader then finds those
  libraries by their own path, as the `RUNPATH` `$ORIGIN` of the files would: a library that looks for its files next to itself finds them (LibreOffice finds
  `unorc` from the path of `libuno_cppuhelpergcc3.so.3`; through the farm it looks in the farm). When one library of such a folder comes from the system (a family
  that chose the system, a newer copy of the system) or is not in the farm, the value MUST stay the farm alone: `/$ORIGIN` would put the tree's copy before the
  chosen one. For a program of the host that the app starts, `/$ORIGIN` is its own folder (`/usr/bin`), where the loader finds no library: one more failed open
  per library (measured: +0.05 to +0.14 ms per start, medians of 300 starts of `grep`, `zenity` and `python3`). A program of the host that sits next to its own
  libraries (`/usr/lib/libreoffice/program/uno.bin`) finds them there, before its `RUNPATH`: they are files of the system. A program of the tree pays one
  failed open for each library that is not in its folder (not measured; the same mechanism as above). The reading of the folders (at most 100,000 entries, else
  the farm alone) happens when the resolution is computed, not at a start that the cache answers.
- **musl** does not expand `$ORIGIN` and takes a relative entry as a path under the current folder: a value without the slash in
  front loads a library from `./$ORIGIN/.panpak-lib-<h>/` when the folder holds one (measured). With the slash the entry is an
  absolute path in the root of the file system, where only the administrator writes, and the current folder does not matter.
- There is no absolute list of libraries for the app: a package whose entry is a program and that has no mark is refused
  (`PANPAK-E0009`, "make it again"), and a package with no program gets no `LD_LIBRARY_PATH` from the runtime.
  `--library-path` of the bundled loader (world B) is absolute: it is an argument of the loader, not an environment variable that
  other programs inherit.

### 7.3 The SBOM [NORMATIVE]

`panpak pack` writes `.panpak/sbom.cdx.json`, a file of the tree (so the signed index covers it), as a [CycloneDX](https://cyclonedx.org/) 1.6 JSON document. Its
BLAKE3 hash is `[sbom].hash` (§3.1.12), so the signature covers the document through the manifest, and a Reader that has the manifest can read the document alone: the
index gives the chunks of the file, and a request for those chunks (a range request, for a package that is served) is enough, with no download of the rest of the package.
A document larger than 8 MiB is refused by `pack` and by a Reader.

What the document holds depends on `[sbom].coverage`:

- **`build`**: the package was made by `panpak build` (it has `[provenance]`, §3.1.7). The components are the source (`vcs` or `distribution` reference, with the commit
  or the SHA-256 that the recipe pins), the build image, each dependency taken from the build image (its package and version), and the libraries of the tree.
- **`best-effort`**: the package was made by `pack` or `convert` from files, and the document says only what the files show: the libraries that the tree carries (an ELF
  file with a SONAME: its name, its path and its BLAKE3 hash) and, for a conversion, the file it was made from (name, SHA-256, and the version unless `convert` made it, §7.9). It lists no version of a library
  that nothing signed names, and it is not a statement that nothing else is in the package.

A Writer MUST give the same bytes for the same input: no time, no random serial number, no name or version of the app (the tree is addressed by its content, so the same
files under two names are one tree, and a name in the file would make every release another tree; the manifest names the app), and the components in a fixed order (what the
package was made from, then the libraries in order of their path). The first lines of the document, up to `"version": 1,`, are fixed, and the `metadata` holds the properties `panpak:coverage` (the
coverage of the manifest) and `panpak:components` (how many components there are), so that a Reader can show a summary without parsing the document; a Reader MUST NOT
rely on that form for anything that matters, because the hash is what is signed. The names that Panpak adds to CycloneDX are properties with the prefix `panpak:`.

`panpak sbom [--export] <package | app id | URL>` writes the signed document. For an installed app it reads the file of the tree and checks it against the hash; for a package served
over HTTPS it reads the footer, the manifest, the signature block and the index, and then only the chunks of the SBOM, and checks the signature against the key that the
manifest names. That check shows that the document is whole and was signed by whoever holds that key: it does not make the key trusted, and the command says so.

**The document for a scanner.** The file of the package has no identity, no serial number and no time, so that it is the same bytes for the same files. A scanner usually wants
them, so `panpak sbom --export` writes the complete document: the same components, and `metadata.component` (the name, the version unless `convert` made it, and the id as the property `panpak:id`) taken
from the signed manifest, a `serialNumber` that is a function of the root of the tree and of `[sbom].hash` (the same package, the same number), and `metadata.timestamp` (the
time of the export, or `SOURCE_DATE_EPOCH` when it is set, so that an export can be reproduced). The export reads only the manifest and the SBOM (a range request for a URL), is
made at the time and never stored, and refuses a signed document that is not of the form that `pack` writes. This is the way to give the SBOM of a package to a scanner.

### 7.4 The tree at `/t` and the interpreter of a program [NORMATIVE]

**The rule.** In the isolated view (§9.2) the tree of the app is reachable at `/t`: a symbolic link, made by the runtime for every app, to the tree where the
view mounts it (its real path, or the same path below `/panpak/home` when the store is in the home folder, §9.2). It is a fixed path, the same for every
version and every start, while the real path changes with the root of the tree and with the home of the user. The link adds no access: it leads to the
same read-only tree that the view already shows, and the tree's own relative links (the farm, §7.1) still resolve, as the farm is mounted beside it in the
same way. A link at the top of the host's `/` with the name `t` is not put in the view. Outside the view (layer 3 of §9.2) the runtime gives no `/t`.

**What uses it.** Some AppImages name the loader of the C library that they carry by a path relative to the working folder (`PT_INTERP` =
`.//usr/lib64/ld-linux-x86-64.so.2`: GIMP 3.2, 130 programs of 139): the kernel finds the loader only when the program is started from the root of the
tree, so their start script changes to that folder first, and every program that the app starts must be started from there too. `panpak convert`
rewrites every interpreter of the form `.//X` (with `X` not empty, not starting with `/`, with no `.` or `..` component and no control byte), in place, to `/t/X`: the
two bytes `./` become `/t`, so the length, the layout and the rest of the file are the same, and the same input gives the same bytes. It uses no tool that
moves the program headers. A relative interpreter of any other form (`./X`, `X`) would need a longer path: it is left as it is, and `convert` names the
programs. With the rewrite such a program starts from any working folder, as a native one does.

**The programs of a built package.** `panpak build` rewrites, in the same way (in place, before the package is signed), the interpreter of every
program of the tree (outside the reserved folders: the family of §7.7 keeps its own) that names the loader of the build image (`/lib64/ld-linux-x86-64.so.2` on x86_64, `/lib/ld-linux-aarch64.so.1` on aarch64) to
`/t/.farm/loader`, the entry `loader` of the farm (§7). The new path is shorter: the rest of the segment is filled with NUL bytes, so the length, the
layout and the rest of the file are the same, and the same input gives the same bytes. A program that names another interpreter stops the build,
with its name. The interpreter of a built program is therefore always `/t/.farm/loader`, on every system: what changes from one system to another
is only where the link `loader` leads (§7.7).

**A package for outside the view.** An app that can have full access (`permissions.host`, §3.1.14) MUST have programs that start where `/t` does not exist. `panpak build` makes it on an image for this
(`ubuntu-24.04`; a recipe with `permissions.host` that names another image stops the build): the package has no `.panpak/glibc/`, its programs keep the loader of the system, its translations are not rewritten, and
`min_runtime` stays 1. So that they find the libraries of the package with no variable, every program and library of the tree (outside the reserved folders) that needs a library gets a `DT_RUNPATH` with
folders of the tree only, relative to its own (`$ORIGIN`): those that its build wrote in it, those that have a library it needs, and `lib/`. A program with another loader than the system's, a library needed by its path and one behind a link to another folder stop the build. In the view the library path
of the runtime comes first, as for any package. Outside it the comparisons of §7 do not apply: a library of the package comes before the system's. The two rules below and the one above are for the other images.

**The translations of a built package.** gettext looks for the translations of a program or a library only in the folder compiled into it,
`/usr/share/locale` for the build image, which in the view is the system's: there a built app and the libraries it carries (GTK, libadwaita,
GLib) find no translation, or those of another version. `panpak build` therefore, before the package is signed, for every ELF file of the tree
(outside the reserved folders) that names a translation domain of the tree or of the build image, copies the `.mo` files of that domain from the
image to the tree's `share/locale` (those that the tree does not have), and rewrites that folder, in place, to `/t/./share/locale`: the same
length, so the layout and the rest of the file are the same, and the same input gives the same bytes. A domain is named by a string of the file
that is the domain, or that ends with it after `:` or `/` (the linker may keep one string for both); a name of fewer than 4 bytes is not taken.
In such a file that has the folder, as a string that ends with a NUL byte, it MUST be found exactly once; otherwise the build stops with the
file and the number of times. A file without the folder, or that names no domain with a `.mo` file, is left as it is, and finds the system's
translations, as before. The build image keeps the translations of its packages for this (the base images leave them out), and the copyright
files of the packages of the copied `.mo` files go with the others (`license.bundled = "auto"`). The build says how many files it rewrote and
how many `.mo` files, with their bytes, it copied.

**No field of the manifest.** `/t` is part of the isolated view of every runtime, so a package that uses it declares nothing: the rule is the
view's ("in the view the tree of the app is at `/t`"). A runtime MUST NOT start without the isolated view a package with a program whose interpreter
is under `/t/`, and MUST say so (`PANPAK-E2009`, in the words of the person: the app needs the protection of Panpak, which is not available here;
`panpak doctor` says it for each such app and why the view is missing, and `panpak doctor --details` adds the number of such programs): every such program would end with "No such file or
directory". The runtime finds those programs only on a start without the view: it reads the interpreter of the files that the signed index marks as ELF;
a start in the view reads nothing. `pack` names, in a warning, an interpreter under `/t/` that is no file of the tree, except `/t/.farm/loader`,
which the runtime makes. `convert` says how many interpreters it rewrote.

**The isolated view is required for every package that is not converted.** Every program of a package made by `panpak build` has its interpreter
under `/t/` (but for a package for outside the view), so the rule above applies to all of them, also where the system's glibc would be enough; and a package without `[origin]`, built or
packed by hand, does not start without the view in any case (§9.2). When the view does not work on the machine, `install` and `update` MUST say so
for such a package at the end, only when they succeeded, in a warning and not a refusal: the package is installed, and the warning MUST say that the
app cannot start yet because it needs a permission from the system, and that `panpak doctor` tells how to give it. `doctor` says it for each such
app, with why the view is missing and what makes it work (with `--details`, how many programs name their loader under `/t/`); the start refuses with
`PANPAK-E2009`.

### 7.5 The environment of a start script, recorded at the first start [NORMATIVE for the runtime; no field of the format]

The entry of a converted AppImage is often a script (its `AppRun`) that prepares an environment (`PATH`, `XDG_DATA_DIRS`, `GIO_MODULE_DIR`, `LD_LIBRARY_PATH`,
`LD_PRELOAD`, ...) and then runs one program of the tree. The runtime records what the script prepares once per version, and the next starts run the
program directly: without the script, and with the library path of the runtime (§7.1) instead of the one of the script.

**The probe.** At a start of an installed app in the isolated view, when the entry is not an ELF program and there is no record for it, the runtime runs the
entry once in a view of its own: the view of the app without network, sockets or bus, with the runtime's stub mounted read-only over every `program` of
`.panpak/modules` (§7.2), and with the fixed `launch.args` only (never the arguments of the person). The copy of the stub that the script runs (the
recorder) writes on a pipe what it was given (the file it is, the name it was run by, its arguments, its environment) and ends; nothing of the program
runs, as long as the script starts one of these. A program that is not a `program` of that list (a script, a static program, the loader of the tree, or a program of the system with code of the app) does run in the probe,
without network, sockets, bus or display but with the private home, and runs again at the start: the record is then refused. Just before the script runs, the runtime's stub in the view writes a start mark on the pipe: a probe without the mark failed before any code of the app
ran. A probe that does not end within 20 seconds is ended. Then the start goes on.

**What is taken.** What the recorder wrote comes from code of the app: it is taken whole or not at all (with the one exception at the end of the
list), and a Reader MUST apply these rules:
- exactly one program ran, and it is a `program` of `.panpak/modules`; it is run by the name the script used when that is a path of the tree that leads to the
  same file (a link such as `usr/bin/org.gimp.GIMP.Stable`), else by its own path;
- the arguments the script was given come last; the ones it put in front are kept, and an argument with a `/` must be a path of the tree;
- never taken: every `LD_*` and `PANPAK_*` variable; every variable the runtime gives the app a value of its own for: the private folders (`HOME`,
  `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME`, `XDG_RUNTIME_DIR`, `XDG_CONFIG_DIRS`, `TMPDIR`, `SQLITE_TMPDIR`), the portal switches of the
  toolkits (`GTK_USE_PORTAL`, `IBUS_USE_PORTAL` (§9.5), `QT_QPA_PLATFORMTHEME`: the hook of linuxdeploy-plugin-qt in a Qt AppImage sets `gtk2` or `gtk3`, which would take the portal
  away at every start with the record, also over `[launch]` `env`), `GIO_USE_VFS` and `CUPS_SERVER` (§3.1.5), `PULSE_SERVER` (§9.1), `GTK_THEME` and `PYTHONPYCACHEPREFIX` (§7.6); the variables of the AppImage launcher (`OWD`,
  `APPIMAGE`, `ARGV0`; the start script itself gets `APPDIR`, the root of the tree, and never the other three, §7.9 "The start of the original
  file") and of the shell (`PWD`, `OLDPWD`, `SHLVL`, `_`); the working folder is not taken either (the program starts in the folder of the person,
  §7.4). The list of the names the runtime sets is one table of the implementation, and a test of the runtime fails when the runtime sets a name that is
  not in it;
- the lists the runtime extends with folders of its own (`PATH`, `XDG_DATA_DIRS`): only folders of the tree put in front of the value of the start are taken;
  a value that replaces it, or its removal, refuses the record;
- `APPDIR` only when it is the root of the tree;
- never taken either: the ways to the session that the runtime gives or takes away (`DBUS_SESSION_BUS_ADDRESS`, `DBUS_SYSTEM_BUS_ADDRESS`, `AT_SPI_BUS_ADDRESS`,
  `SSH_AUTH_SOCK`, `GPG_AGENT_INFO`, `SSH_AGENT_PID`, `WAYLAND_DISPLAY`, `DISPLAY`, `XAUTHORITY`, `BROWSER`);
- any other variable the script changed: every entry of its value (between `:`) that has a `/` is an absolute path inside the tree, with no empty
  name and no `.` name; a `..` name is taken only when the path, normalized, stays in the tree at each step, and every name it steps back over, and
  every name before it below the tree, is a folder of the tree and not a link (ScreenCloud 1.6 sets `PYTHONHOME=<tree>/usr/local/bin/..`), so the
  kernel goes where the normalized path says; the tree is read-only once installed, so the answer holds at later starts; a plain word is taken
  as it is; entries put in front of the value of the start are kept as entries in front (the rest is the value of the start
  at the next starts); a variable the script removed is removed;
- `G_RESOURCE_OVERLAYS` has the form `<resource>=<folder>` for each entry of its list (the entries are separated by `:`), and only the folder is a path. Each
  entry is checked with its separators: no empty entry, exactly one `=`, a resource path that begins with `/` and has no control character (letters, digits
  and `/._-` only, no `..` name), and a folder of the tree as above;
- a name of letters, digits and `_`, values of at most 32 KiB with no control character, at most 512 variables, at most 1 MiB in all.
One value that breaks a rule refuses the record, with one exception: a variable of the rule "any other variable" whose value, or an entry that the
script put in front of its value, has a path outside the tree (an AppImage script may set `FONTCONFIG_FILE=/etc/fonts/fonts.conf`,
`GIO_MODULE_DIR=/usr/lib/gio/modules` or `PYTHONPATH=/usr/lib/python3:$PYTHONPATH`) is left out alone, as if the script had not set it, and the
rest of the record is taken. At every start with the record the runtime says on standard
error which variable it left out and its value. A value outside the tree that breaks another rule (`PATH`, `XDG_DATA_DIRS`, `APPDIR`, a folder of
`G_RESOURCE_OVERLAYS`) still refuses the record. The reason: one path of the system in a script, which the program would also find without it,
cost the whole record (FreeCAD 26.3, 2026-12-18), and leaving it out gives the program nothing that the rules above refuse. The record has
version 3 since this rule; a record of an older version is not read, and the next start probes again.

**The libraries, when the script set `LD_LIBRARY_PATH`.** A start with the record has the library path of the runtime alone. When the script set
`LD_LIBRARY_PATH` (a value that is not empty and is not the one it was started with), the runtime MUST check, once per version, before the record is kept,
that every library the program loads is the same without that value. The libraries are looked up as the loader does, from the program through its
`DT_NEEDED` names, once with the library path of a start with the record (the farm, §7.1) and once with the script's value: `DT_RPATH` (when there is no
`DT_RUNPATH`) before the path, `DT_RUNPATH` after it, `$ORIGIN` replaced by the folder of the file (an entry with another dynamic string, or not absolute,
is not followed). Only folders of the tree (by their real path) and the farm are looked in: the check runs outside the sandbox, on paths that the package
chose, and reads nothing else of the host. A library that the script's value finds in the tree, and that the record's path does not find or finds as
another file (not the same file and not the same bytes; a library of the system that the farm links is another file, and is not read), refuses the record,
and the reason names the library and the folder of the script. A library that neither finds in the tree comes from the system both ways and is not read.
Bounds: at most 4096 files, 64 folders in the script's value, 200 000 lookups, 5 seconds, 256 MiB for a comparison of bytes; past one of them the record
is refused. Cost: once per version, with the probe, and only for a script that set the value; on a desktop computer, median of 30 runs with a warm page cache, 39 ms for
the whole closure of GIMP 3.2 (684 links in the farm) and 10 ms for one of its plug-ins; 236 ms for the first run, the files not yet in the cache.
Not checked: the libraries the program opens with `dlopen` by name and the libraries of the other programs of the tree that it starts (plug-ins): at the
record starts they get the runtime's library path, which has every library of the tree in the farm; and a folder of the script's value outside the tree
(a library of the system that the script's value would find first is not compared).

**The record.** `<store>/captured/<root>.toml`, mode 0600, written by a temporary file and a rename; an app cannot write the store. It is bound to the root
of the tree, to the part of the manifest that the start uses (`app.entry`, `[launch]`, `[env]`: two packages may share a tree) and whether the app has its own sandbox at that start (§9.10) and `x11 = "fallback"` gives it no X11 (§9), to the identity of the entry
script (device, inode, size, time), to the kind of session (Wayland, X11, none) and to the language; another key gives a new probe (an update has a new
root). Two kinds of failure are kept apart:
- a refusal of what the script did (the rules above, the libraries, a probe with the start mark that wrote no frame or a damaged one) is kept with its
  reason, so that the probe is not repeated at every start of the version;
- a fault of the machine (the probe without the start mark: bubblewrap or the view could not run; the time limit; the pipe) is not a refusal: the record
  holds the number of faults in a row and the last one, and the next start probes again; after 3 faults in a row no new probe is made for the version.

`panpak doctor --fix` removes both kinds, and the next start probes again. `gc` removes the records whose root is gone.

**Its use.** A start that has a record for its key, in the view, with no argument that begins with `-` (an option can make a script choose another
program; a file whose name begins with `-` goes through the script too), runs the program of the record with the arguments it put in front, the fixed
arguments and the person's, and the environment the runtime builds with the changes of the record on top. Any other start runs the script as before.
Nothing is read for a start with an option or for an entry that the signed index marks as an ELF program.

**Limits.** The probe sees no argument of the person: a script that acts otherwise when it is given arguments is recorded as it acts with none (an option
always goes through the script; a file does not), and arguments that a script puts after the ones it was given are kept in front. What the script does at
each start besides preparing the environment (a file it writes, a value it reads from a file of the person) stops at the record starts; after a refused
record the script runs twice at the first start, in the probe and in the start; so it does after a probe that failed (up to 3 starts in a row) and once for each new key (another version, language or kind of session). The `LD_PRELOAD` of the script is not used at the record starts and is not
checked: a library that only the preload loads, and that no library of the program needs, is not loaded. A script whose probe waits up to the time limit
delays up to 3 starts by that time. `panpak doctor` and `panpak inspect` say, for an app whose record was refused or whose probes stopped after 3 faults,
"Fast start is not available for this app: it starts the normal way." (translated; `inspect` puts it on a line "start: ...", translated too);
`panpak doctor --details` adds the reason, with the variable and the value, or the last fault.

### 7.6 The compiled Python files of a tree [NORMATIVE for the runtime; no field of the format]

A tree whose signed index has a Python (`usr/bin/python3`, or the highest `usr/bin/python3.N`, an ELF file or a link of the tree) gets a folder of compiled
files in the store, `<store>/pyc/<root>/`, and at a start in the isolated view its app gets `PYTHONPYCACHEPREFIX` set to that folder and the folder
read-only (a bind mount read-only and a Landlock rule for reading only). The app MUST NOT be able to write it: a `.pyc` in it is code that runs at the next
start. A tree without a Python costs nothing: the answer is in the signed index, which the start has read already.

When the tree is made (the install, an update), the runtime writes the list of its first Python files, `<store>/pyc/<root>.first` (paths relative to the
tree, one per line), with code of the runtime that runs nothing of the tree and resolves the names in the signed index, not on the disk:
- the folders of `sys.path` come from the layout of the tree: each `usr/lib*/python3.N` (or under `usr/local`) that holds `os.py`, its `lib-dynload`,
  and the `site-packages` and `dist-packages` folders of the same places;
- the programs are the `.py` files outside those folders whose first line is a Python shebang (only that line is read; a module of a library may have
  a shebang and is not a program);
- the files reached from the programs by their `import` and `from ... import` statements, read as text (only the lines that start a statement, with
  their continuation), resolved in the folder of the file, then in the folders of `sys.path`, and relative imports in their package; what the
  interpreter loads at its start (`site` and the codecs of `encodings`, followed the same way); when the tree has `gi`, its private modules and pycairo,
  which PyGObject loads by name. Only these files are read in full.
  Every part of this reading is bounded: the whole of it stops after 10 s; 4 MiB per file and 128 MiB in all; one statement, its first line too, cut
  at 64 KiB and joined over at most 200 lines; a module longer than 256 bytes builds no names; at most 4096 names per file, each of at most 256 bytes
  and 32 parts, with a relative level of at most 32; at most 4096 files and 256 KiB of their paths reached from one file; at most 64 folders of
  `sys.path`; at most 1 000 000 lookups in the index, one per part of a name tried; files worked in batches of 64, keeping only their resolved paths;
  the rest of the memory is linear in the `.py` paths of the index. A bound that is reached makes the list shorter.
The list orders the work, it does not limit it: a file it misses is compiled with the rest. A list that is missing (a tree made before it existed) is
made again by the start, in the thread of the compile.

While the folder has no mark `.complete` and no mark `.stopped`, the runtime fills it at the starts of the version, in parallel with the app, holding a
lock (`<store>/pyc/<root>.lock`; a start that does not get it does not compile). Only a start whose stub stays while the app runs compiles (it waits for
the compile and writes the mark). One process, in a view made for it (the tree and the folders of the store that the start reads, read-only; the folder,
writable; no network, no home, no socket, no bus; the same Landlock and seccomp filter), runs the interpreter of the tree as `python -I -S` (isolated from
the environment, without `site`: no `.pth` file and no `sitecustomize` of the tree runs) with a script of the runtime, which gets the list on its
standard input. The interpreter is a file of the signed package; what it runs at its own start is code of the package, cut off from what the app gets at
run time.
- First, at the normal priority, the files of the list, in its order.
- Then, at the lowest priority (`SCHED_IDLE`, the I/O class idle, nice 19), every other `.py` of the tree.

The path of a `.pyc` copies the path of its source, so the script names each source as the app does: the tree by the path the runtime gives the app, and a
file under a folder of the interpreter's `sys.path` by the name that interpreter gives the folder (the app runs the same interpreter at the same path).
No path is resolved to its real form. Every `.pyc` is of the checked-hash kind and is written to a temporary file and renamed: a file the app reads is
whole, and one whose source changed is not used (the source runs). A `.pyc` is kept only when it is right as a whole (the magic of this interpreter,
checked-hash, the hash of its source, and a body that loads as code), so a start after an interrupted one (the app closed, a power loss) goes on where
it stopped and makes again a file whose body was cut. When the process ended well, the runtime syncs the folder to the disk (`syncfs`) and only then
writes `.complete`; from then on a start makes one `stat` and starts nothing.

An interpreter older than 3.8 (it does not read `PYTHONPYCACHEPREFIX`) gives the mark `.stopped` at once; a compile that fails three times in a row
(`<store>/pyc/<root>.fails` counts them; an end by a signal, which is the app ending, is not counted) gives it too. With `.stopped` nothing is started
any more and the app still gets the folder as it is. If the read-only bind of the folder is not made (it went away between the decision of the start and
the view), the runtime does not give the app the variable either, so the app never writes `.pyc` files under that path. `panpak doctor --fix` takes the
folders away, with their counts of failures, and leaves a folder whose lock is held (a disk can spoil a file after the mark; a stopped folder gets
another chance); the lists stay, since they depend on the tree only. The next start of each app makes the folders again. `gc` removes the folder, the
lock, the list and the count of a root that is gone. `PYTHONPYCACHEPREFIX` is a name the runtime sets, so the record of a start script never takes it
(§7.5).

Measured with GIMP 3.2.8 (`docs/COMPATIBILITY.md`): the list is 429 files; making it takes 59-69 ms of an install of 10-11 s (0.52-0.69 %), and
0.13-0.30 s on a cold disk; the first start of GIMP is 8.86-8.92 s, under Flatpak's 9.54-9.73 s.

### 7.7 The glibc, Wayland, GLib and Enchant families [NORMATIVE]

**Why.** A package built on a new image asks of the system more than an older system has: on 2026-12-05, Text Editor 51 built on `debian-14` asked
of Ubuntu 24.04 the version `GLIBC_2.43` of `libc.so.6` and `libm.so.6` and the symbol `wl_fixes_interface` of `libwayland-client.so.0` (Wayland 1.24
or newer), and nothing else that the dynamic linker sees (decision 0011). The package therefore carries these two families, and the runtime chooses,
on each system and for each family, one side: the package's copy or the system's. A process never has two copies of a family.

**The folders.** Both are reserved; `panpak build` fills them from the build image, and `pack` checks them.
- `.panpak/glibc/`: the loader and the libraries of the glibc family of the image, as regular files with their file names. The names are a closed
  list: those of the glibc family in §7, list 1a, with the modules of the name service that glibc builds named one by one (`libnss_files.so.2`,
  `libnss_dns.so.2`, `libnss_compat.so.2`, `libnss_hesiod.so.2`, `libnss_db.so.2`) and not by a pattern, and without `libthread_db.so.1`, which only a
  debugger loads and which asks the debugger for its symbols; `pack` refuses any other name
  (`PANPAK-E0013`) and the runtime does not take it. It MUST hold the loader and `libc.so.6`. Its modules (gconv) and its locales are not carried.
- `.panpak/wayland/`: `libwayland-client.so.0`, and those of `libwayland-egl.so.1`, `libwayland-cursor.so.0`, `libwayland-server.so.0` that the image
  has. It MUST hold `libwayland-client.so.0`. `panpak build` copies the Wayland family only when a file of the tree asks for one of its members (an
  app without Wayland carries none).
- `pack` refuses another file, a link or a folder in them (`PANPAK-E0013`, with the path). Their files are not libraries of the app: they add nothing to
  `[abi].needs` or to the report of the modules (§7.2), they are not in the inventory of the tree for the rules of §7, and they do not count for
  `[host].glibc`. `pack` writes `[host].glibc_carried` (§3.1.11) from `.panpak/glibc/libc.so.6`, refuses a tree whose `[host].glibc` is higher
  than it, and writes `[runtime].min_runtime = 2` for a tree whose programs name `/t/.farm/loader` (§6.1). `prefer_host` stays allowed with
  `.panpak/glibc/` (unlike an included glibc, §7): a library of the system that it names (`libGL`, Mesa) is built for the system's glibc and runs
  with the family's, which is newer whenever it wins. `pack` refuses a `prefer_host` that names a member of the glibc family, which is atomic.

**The glibc family.** The family of the package wins only when the system cannot run the files of the package: when the highest `GLIBC_x.y`
version that the system's `libc.so.6` defines is lower than `[host].glibc` (the version that the files ask, §7; an author may raise it). Otherwise the system wins, also when the family is newer: wherever the system is enough, the
process is the one of a package without the family. `[host].glibc_carried` does not choose the side; `install` uses it to accept the package
on an older system (§3.1.11). The family is atomic: the farm entry `loader` (§7) and one entry for every name of the family that the package carries or asks for lead to the side
that wins. The symbol check (§7, rule 4) never moves a member. When the family wins, the programs of the system that run in the view keep the
system's glibc (they do not read the farm); each process has one glibc.
- *Conversion modules.* The family's `libc.so.6` looks for the gconv modules in the folder compiled into it (`/usr/lib/x86_64-linux-gnu/gconv`
  on Debian), which another system may not have (`/usr/lib64/gconv` on AlmaLinux 10: there every conversion but the built-in ones failed, measured
  2026-12-06). `panpak build` therefore rewrites, in the family's `libc.so.6`, that folder and the path of its cache (`<folder>/gconv-modules.cache`)
  to `/t/.farm/gconv` and `/t/.farm/gconv/gconv-modules.cache`, in place, filled with NUL bytes, before signing. Each of the two paths, as a string
  that ends with a NUL byte, MUST be found exactly once in the file; otherwise the build MUST stop with an error that names the file, the path and
  the number of times it was found. The farm has the entry `gconv`, a link to the gconv folder of the system next to its `libc.so.6`, when the
  family wins and that folder exists. The family then uses the system's modules,
  as a program of the system does. The runtime MUST NOT set `GCONV_PATH`: the modules of one glibc with the `GCONV_PATH` of another break the
  conversions of the system's programs (measured 2026-12-05).

**The floor of the runtime.** The runtime has a floor, a constant of the runtime and no key of the format: today glibc 2.39 (Ubuntu 24.04, Linux
Mint 22). It is the system against which the check of the floor runs in the CI on a test package (decision 0011, D3). The floor counts only where the
family would be needed, that is where the glibc of the system is lower than `[host].glibc`: there `install` and `update` accept the package only
when the glibc of the system is at least the floor, and below it they refuse it with `PANPAK-E2005`, before anything is downloaded or written (§7).
A system whose glibc is at least `[host].glibc` runs the package with its own glibc, as a package without the family, also below the floor. The
reason: the static check promises only the floor; below it, what the package asks of the other libraries of the system (`libdrm`, Mesa, the X11
and Wayland libraries) is not checked by anyone, so the family goes only where it is checked, and the result is never worse than without it. The
floor goes up with an update of the runtime. A package without `[host].glibc_carried` (converted, or made by hand) is not affected: its
`[host].glibc` alone decides, as before. The glibc is a sign of the age of the system, not a proof of its other libraries; the matrix of the check
in the CI narrows that gap.

**The Wayland family.** The members are decided together, from the exported symbols of `libwayland-client.so.0` on both sides (the defined, global or
weak, dynamic symbols, with their version names):
1. The package wins when its copy exports every symbol of the system's copy and at least one more.
2. The system wins when its copy exports every symbol of the package's copy (the two are equal, or the system's is newer).
3. Otherwise (neither contains the other), the side whose copy defines every symbol that the files of the process ask of `libwayland-client.so.0`
   (the ELF files of the tree and the system libraries that the resolution chose); if both do, or neither, the system.
4. `prefer_host` that names a member names the whole family: all the members come from the system, and one that the system lacks stops the start.
5. A system without `libwayland-client.so.0` uses the package's family.
The farm has an entry for every member that the chosen side has. The symbol check (§7, rule 4) never moves a member.

**The GLib family.** Every package that carries `libglib-2.0.so.0`, `libgio-2.0.so.0`, `libgobject-2.0.so.0`, `libgmodule-2.0.so.0` or
`libgthread-2.0.so.0` among its libraries, built or not, has its GLib decided by the rules of the Wayland family, with three differences:
- the members that the package carries decide together: rules 1, 2 and 3 read the exported symbols of all of them, on each side;
- rule 5: the package's copies win when the system lacks one of the members that the package carries;
- the package's copies win only when the package carries every member that the app needs: the names that count in rule 3 of §7 (the
  required names of §7.2, the names that a library of the system asks when that library counts, the names that a library of the tree
  asks when it counts through such a library, and, for a built package, the libraries that its secondary programs need and that it does
  not carry). When it lacks one, that member could come only from the system, next to the package's copies of the others: the
  family then does not apply, and the atomic rule of §7 (rule 3) decides as before the family (the whole family from the system when the
  system has every member that counts). Where the package's copies win, a member that only modules ask (or, in a conversion, only a
  secondary program) and the package lacks is not available, never the system's.

A package that includes a glibc (§7) has no GLib family: all its libraries come from the package. The members of the side that loses are not
used, and the symbol check never moves them. Reason: GIO loads the modules of its folder (GVfs, dconf, TLS, proxies) lazily, so a module built
for a newer GLib than the one of the process stops the app at the first function that this GLib lacks (`symbol lookup error`). With the family,
the system's modules run with the system's GLib where it has everything the package's has, and the older modules of an older system run with the
package's newer GLib. No key of the manifest names it; `prefer_host` that names a member names the family (rule 4).

**The Enchant family.** Every package that carries `libenchant-2.so.2` among its libraries, built or not, has its Enchant decided by this rule:
the system's copy wins when it defines every symbol that the files of the process ask of `libenchant-2.so.2` (as rule 3 reads them), also when
the package's copy exports more; the package's copy wins when the system's lacks one of them, or when the system has none. `prefer_host` that
names it names the system's copy (rule 4). A package that includes a glibc (§7) has no Enchant family, and nothing is hidden for it. Rules 1 and 2 (the exported symbols of
the two copies) are not read. Reason: `libenchant-2.so.2` loads its providers (hunspell, aspell, nuspell, hspell, voikko) from a folder compiled
into it, `/usr/lib/x86_64-linux-gnu/enchant-2` for a copy built on Debian, and the interface of the providers changed between versions: on
Ubuntu 24.04 (Enchant 2.3.3) the copy of Text Editor 51 (Enchant 2.8.16) loaded the system's providers and stopped in `enchant_hspell.so`
(observed 2026-12-07). With the system's copy the app uses the system's providers and dictionaries, which the user may have chosen, and gets the
security updates of the system; on Ubuntu 24.04 and 26.04 the files of Text Editor 51 ask 10 symbols of it, and both define them all
(docs/COMPATIBILITY.md, "Enchant of the system and of the package"). Where the
package's copy wins, the isolated view hides the folders of the providers of the system (§9.2): that copy then has no provider, and the app has no
spell check instead of a crash, until a package carries its providers. Where the system's copy wins (Ubuntu 24.04 and 26.04 for Text Editor 51), nothing is mounted:
the cost at start is one link of the farm read, and with the resolution in the cache one more file of the system stamped.

**Cache.** The decision is part of the resolution of §7 and is cached with it. The system's `libc.so.6`, `libwayland-client.so.0`, the
members of the GLib family and `libenchant-2.so.2` are among its inputs, whose stamps are checked at every start: a change of one makes the
decision again (§7).

**What the GLib family costs at start** [INFORMATIVE]. Every package that carries a member of GLib (most GTK apps) goes through the family. When
the resolution is not in the cache, the exported symbols of up to five members are read on each side, and in the case of rule 3 the closure is
made once more (and, for a package that lacks a member that its files need, the resolution is made a second time without the family); the
files of the package are read with the bounds of the ELF reader (at most 2^21 symbols and 256 MiB a file), as
the symbol check already read them. With the
resolution in the cache, up to five more files of the system are stamped at each start. Measured on 2026-12-07 (n = 10, alternated, with the
cache): qBittorrent 5.3.0 on Ubuntu 26.04 to its first window, median 148.9 ms before the family and 150.3 ms with it (median of the paired
differences -0.5 ms); Text Editor 51 on Fedora 45, 488.2 ms and 482.6 ms (-7.2 ms). Binaries of main 307994c and of the first commit of
the family (7720751; the later fix for a package that lacks a member does not change these two apps); the raw data are not in the repository.

**What `inspect` and `doctor` say.** They read the side of each family from the resolution of the start (§7, the code of the stub and of
`panpak floor-check`), made again with the files of the installed app; the start itself does no more work for them. For an installed app whose
files are on disk, `panpak inspect` has a line for the C library (the side, the system's version, `[host].glibc` and `[host].glibc_carried`;
none for a package that includes a glibc, §7, or has no `[host].glibc`, and none when the resolution fails) and,
for a package that carries the Wayland family, a member of the GLib family or the Enchant family, a line for each with the side and the rule
that chose it. For a package file, or an app not started yet, it says only what the manifest says. `panpak inspect --json` has four fields in
`families` (docs/JSON.md), with stable values:
- `glibc`: `null` when the resolution fails, else `{"side", "system", "asks", "carried"}`. `side` is `"system"`, `"package"` (the family wins, or
  the package includes a glibc, §7) or `null` (a package file, or an app whose files are not on disk yet); `system` is the highest `GLIBC_x.y`
  of the system's `libc.so.6` (`null` when it cannot be read); `asks` is `[host].glibc` and `carried` is `[host].glibc_carried` (`null` when
  absent).
- `wayland`: `null` for a package without the Wayland family, an app whose files are not on disk yet, or a failed resolution; else
  `{"side", "rule"}`: `side` is `"system"` or `"package"`; `rule` is `"package_has_more"` (rule 1), `"system_has_all"` (2),
  `"only_this_side_has_asked"` or `"both_or_neither_have_asked"` (3), `"prefer_host"` (4), `"no_system_copy"` (5). There is no field for a
  version of either copy: the package's file in `.panpak/wayland/` has no version in its name, and the name of the system's real file does not
  give its version (libwayland 1.22.0 is `libwayland-client.so.0.22.0`).
- `glib`: `null` for a package that carries no member of the GLib family or to which the family does not apply (it lacks a member that the
  files need, above), an app whose files are not on disk yet, or a failed resolution; else
  `{"side", "rule"}` as `wayland`, with one more value of `rule`: `"system_lacks_a_member"` (rule 5, the system lacks a member that the package
  carries; `"no_system_copy"` when it has none).
- `enchant`: `null` for a package that does not carry `libenchant-2.so.2`, an app whose files are not on disk yet, or a failed resolution; else
  `{"side", "rule"}`: `rule` is `"system_defines_asked"` (the system's copy defines what the files ask), `"system_lacks_asked"` (it does not:
  the package's), `"no_system_copy"` or `"prefer_host"`.

`panpak doctor` has one line for the apps whose glibc family wins (by name for one app, with the count and the names for more): the security
updates of the system's glibc do not reach them until they are updated. With `--details` it has the lines of `inspect` for every app that
carries a family; `panpak doctor <app>` has the same for that app, from the resolution of its library lines. Only the apps whose tree carries a family are
read.

**What the families cost and do not change** [INFORMATIVE]. Measured on 2026-12-05 and 2026-12-06 with a prototype (decision 0011,
`docs/bench-data/0011/`): Text Editor 51 is 51 162 561 bytes without the families and 53 329 828 with them (+4.2 %; glibc 4 741 176 bytes in 17 files,
Wayland 229 168 bytes in 4); the start on Fedora 45, where the system wins both, is the same within the noise (median 447.8 ms against 450.1 ms,
n = 10); in an Ubuntu 24.04 toolbox the family and the package's Wayland 1.26 run with the system's Mesa, with one copy of each; seccomp and Landlock
are the same with the family (51 checks of 51). Not measured: NVIDIA's own driver, aarch64. The family that `panpak build` carries is smaller than
the prototype's: 15 files, 4 641 032 bytes on `debian-14`, without `libthread_db.so.1` and `libc_malloc_debug.so.0`, which are not in the list.

**Known limits** [INFORMATIVE].
- When the family wins, a program of the tree started with an empty `LD_LIBRARY_PATH` gets the family's loader and the system's `libc.so.6`, and
  stops at once (without the farm it would already lose the libraries of the package).
- A program of the system cannot load a native module of the tree when the family wins (two glibc).
- The family is the glibc of the image, updated when the author builds the app again; on a system where it wins, the system's security updates of
  glibc do not reach the app (THREAT-MODEL.md).
- The same holds for the Wayland family: where the package's copy wins, the system's security updates of `libwayland` do not reach the app until
  the author builds it again; `libwayland` talks to the compositor, which is trusted (THREAT-MODEL.md).
- The GLib family: where the package's copies win by rule 3 (neither side has everything the other has), a GIO module of the system built for
  a newer GLib can still stop the app at the first function that the package's GLib lacks. On a system whose GLib is older than the package's
  or that lacks a member, the package's GLib wins as before the family; there, a GLib built for Debian looks for the GIO modules in
  `/usr/lib/x86_64-linux-gnu/gio/modules` and, on a system that keeps them elsewhere (Fedora, AlmaLinux: `/usr/lib64/gio/modules`), finds none
  (no GVfs, dconf or TLS module of the system), as before (docs/COMPATIBILITY.md).
- The Enchant family: where the system's copy wins, the app runs with an Enchant older than the one it was built with when the system's is
  older; only the symbols are checked, not what a function does in each version. Where the package's copy wins, the app has no spell check
  until the package carries its providers. Without the isolated view (§9.2) nothing is hidden: the package's copy loads the system's providers,
  as before the family.

### 7.8 The translations by language [NORMATIVE for what a tree may leave out; the rest is INFORMATIVE]

**The groups.** The regular files `share/locale/<L>/LC_MESSAGES/<name>.mo` at the root of a tree (`<name>` not empty) form the group of the language
`<l>`, the part of `<L>` before the first `_`, `.` or `@`: `pt_BR` and `pt` are the group `pt`, `sr@latin` is `sr`. It is where `panpak build` puts
the translations of the image and where the app looks for them. The path decides the group: there is no key, no bit of `flags` and no entry of the
extension area, and the signed index is the same for every reader.

**What a Reader may leave out.** A Reader MAY not write the files of the group of a language that the person does not use. It MUST write the group `en`
(an app that uses keys instead of English sentences needs its English `.mo`) and every other file of the tree. A `.mo` that is missing leaves the
original text (gettext), so a start never needs one. Converted packages keep their translations in `usr/share/locale/`, which the rule does not name:
they are written whole, as before.

**The groups of a tree.** When it leaves a group out, the runtime writes the list of the groups that it wrote beside the tree, in
`trees/<root>.langs` (`en,it`), durably before the tree is complete; a tree without the list has every group (a tree made before, or made with
every group, as a start of a package file makes it). `verify`, `repair` and the verification
of the background job (§6.7) count a file of a group that the list does not name as not downloaded when it is absent; a file that is there is checked
like any other (the list is not signed, so it can only explain files that are missing), and a file of a listed group that is missing or does not
match is damage, as before. Only regular files are left out: a folder or a link at such a path is always written. A tree does not change after it is complete: a language is added by making the tree again, with the
same steps as `repair`.

**The languages of the person**, read by `panpak` (install, update, repair, the background job) and never by the stub at a start: `en`; the
variables of the process in the order of gettext (`LANGUAGE`, a list separated by `:`, then `LC_ALL`, `LC_MESSAGES`, `LANG`; `C` and `POSIX` do
not count); the language of the system (`LANG`, `LANGUAGE`, `LC_MESSAGES`, `LC_ALL` in `/etc/locale.conf` and `/etc/default/locale`); and the
languages of the account in AccountsService (`Language=`, `Languages=` in `/var/lib/AccountsService/users/<user>`), when that file can be read.
The setting `translations.languages` (`it;de`, or `*` for every group) replaces all of them but `en`.

- **install** writes the groups of the person, and those of a tree of the same root that is already in the store. From an address (§6.3) the chunks
  of the files of the other groups are not downloaded.
- **update** writes the groups of the installed tree and those of the person, and downloads only their files.
- **repair** makes the tree again when a group of the person is not in its list, and downloads only the files of the groups that are new, from the
  update address of the app (refused, as for any repair, when it serves another version) or from `--from <package>`.
- **The background job** (§6.7), when `background.updates` is on, runs that repair when the person uses a language that the tree of the installed version does not have, and the app has an
  update address, when no copy runs. The language comes within a day, or at once with `panpak repair <id>`. A language that the person no longer uses is not
  taken out.

A runtime that does not know this rule sees a complete tree and starts it: the groups that are not written are only English text. `min_runtime` does
not change.

### 7.9 Rules that hold only for converted packages [NORMATIVE]

A *converted* package is one whose signed manifest has `[origin]` (§3.1, written by `panpak convert`); every other package, built from source
or packed by hand, is not. Conversion from an AppImage is a help for the first phase of Panpak, not its model: the model is the package built
from source. For a conversion, "as the original file does" is the measure, so a few rules are softer than for a built package. They are all
here, so that they can go together with `convert`:

- **Secondary programs (§7.2).** A library that only a secondary program needs and that neither the system nor the tree has is left out: that
  program does not start, as with the original file, and `install`, `doctor` and `inspect` name it. For a built package it is an error when
  the app is made ready.
- **A Qt that the package keeps (§7, rule 3).** A conversion keeps its own Qt only when a file of its tree asks the private API of that Qt; a
  Qt name that a main program needs and the conversion lacks comes from the system, as the original file gets it. A built package keeps its
  Qt whenever it carries the core, and the same lack is an error.
- **The app's own sandbox (§3.1.13).** Without `--permissions`, `convert` looks for a web engine in the AppImage and decides by what the app is.
  The engine of Chromium is known from the files without which it does not run, all in one folder: `icudtl.dat`, a V8 snapshot
  (`v8_context_snapshot.bin` or `snapshot_blob.bin`) and a `*_100_percent.pak`; an older one also from a regular file named `chrome-sandbox`. The engine
  of Qt is known from `QtWebEngineProcess`.

  | The app | `inner_sandbox` | `inner_sandbox_else` |
  |---|---|---|
  | a browser: its desktop file has the category `WebBrowser`; for Chromium by itself (no Electron, no Qt, no `libcef.so`) also when it opens `x-scheme-handler/http` or `https` | `"chromium"` | `"ask"` |
  | Electron (a path that ends with `resources/app.asar` or `resources/app`), with a sign in its code | `"chromium"` | `"as-it-is"`, or `"no-sandbox"` |
  | the engine of Qt, or Chromium with a `chrome-sandbox` in an app that does not say what it is | `"chromium"` | `"as-it-is"`, or `"no-sandbox"` |
  | Electron with no sign, the engine inside another program (`libcef.so`), or without a `chrome-sandbox` | none | none |

  A sign is a use of pages apart from the windows of the app, or a request of the sandbox: `webviewTag: true`, `<webview`, `createElement("webview")`,
  `WebContentsView`, `BrowserView`, `sandbox: true`. `convert` looks for them, as text, in the `.asar` archives below `resources` (not those of Electron itself) or in the scripts below `resources/app`,
  up to 512 MiB in all; code that is compressed or compiled, or longer, shows none. The signs are not a proof: one may be in code that
  is never used, and an app without signs may use the sandbox. A browser that does not say so in its desktop file follows the rule of the other apps. When a new version of
  the app has a sign that the old one had not, the permission is new and is asked as every other one; when the sign goes, so does the permission.

  Where the permission is given, `convert` drops `--no-sandbox` from the arguments of `Exec=`, in every spelling that Chromium reads
  (`--no-sandbox`, `-no-sandbox`, with or without `=value`), and `"no-sandbox"` says that it was there. An `AppRun` that passes it itself is not seen by a conversion. The
  files and the texts are chosen by the author of the AppImage: an app that imitates another kind gets the same shapes (THREAT-MODEL.md).
  With `--permissions` the file decides, `--no-sandbox` is dropped only for a browser, so that it never starts with its pages unprotected and nothing said, and `convert` warns when the file does not declare `inner_sandbox` for one.
- **Terminals.** Without `--permissions`, an AppImage whose desktop file has the category `TerminalEmulator` and not `WebBrowser` gets `host = "always"` (§3.1.14), and `convert` says so: a terminal has to
  run the shell and the programs of the person. Its types of file and address are left out, since an app that declares them cannot have full access. A terminal with programs whose
  loader `convert` moves below `/t` does not get it, for it could never have it. The name of the app plays no part. With `--permissions` the file decides, and `convert` warns when the types of the desktop file make full access impossible; for a browser `host` is refused.
- **Editors.** In the same conditions an AppImage with the category `IDE`, and neither `TerminalEmulator` nor `WebBrowser`, gets `host = "on-request"` and keeps its types of file and address (§3.1.14): it works isolated, and nobody is asked.
- **`chrome-sandbox` is left out** of every conversion. It works only when it belongs to root with the setuid bit, which no file of a package has. Chromium looks for it beside its program and in `CHROME_DEVEL_SANDBOX`, which Panpak does not set.
- **Starts that need a hand.** Three rules make original starts work in the view.
  - *A command that leaves its app in the background* and ends with status 0 within 20 seconds (VSCodium): the view stays while a process that it left has a library of the display loaded (`libX11`, `libxcb`, `libwayland-client`, read in `/proc/<pid>/maps`), whatever its name, and until that process ends. Such a process has 10 seconds to appear, from the end of the command or of the last one that had such a library. Then the view ends, with what is left in it (a `gpg-agent`, a D-Bus server), and a line in the log says so. A process that cannot be read does not count. Limits: an app that its command leaves in the background is closed when it talks to the display without these libraries, or when it hides itself from the other processes; a service that has loaded one of them (`at-spi-bus-launcher`) keeps the view as an app does. Any other
    end of the command ends the view, as for a built package. The status of such a start is 0, also when the app fails later: that failure is not told or counted. For this the inner stub stays above the app, with the filter of the app, and MUST NOT be
    readable by it (it has the environment of the session); not for a browser with `inner_sandbox`, which is verified by its main process (§9.10).
  - *A link that goes past the start script of the app.* When the program of `Exec=` is a link of `usr/bin` to `<name>.bin`, and `<name>` beside it is an executable
    regular file that starts with `#!`, `convert` makes the link lead to `<name>`, and says so. LibreOffice 26.8 is made so: at the first start with a new profile
    `soffice.bin` ends with status 81, which asks `oosplash`, the program that its script `soffice` runs, to start it again; without it no window opens. The start is still the `AppRun`. A script that looks for its program beside the name it was called by does not find it through the link, and the app
    does not open: a conversion with `--entry AppRun` is the same but leaves the link as it is.
    The runtime itself MUST NOT start an app again because of how it ended: it may have written or sent something. The one case where a program of the app can run twice is
    the probe of §7.5, before a start that has no record and without the network.
  - *The check for user namespaces of the Anylinux tools* (a file `bin/*fix-namespaces.hook`): it asks for namespaces that no app gets, and stops the start with a question
    about the system. The runtime makes the file with which the tools turn it off, `.disable-namespaces-check` in the cache of the app, before every start, the probe
    that records the environment included (§7.5), and after the cache was emptied. Nothing of the package changes.
- **The start of the original file.** The start of a conversion is the `AppRun` at the root of the AppImage, as the runtime of the AppImage
  starts it; an AppImage without an `AppRun` is refused unless `--entry` names the program. `convert` makes `bin/.panpak-run`, which sets
  `APPDIR` to the root of the tree and runs the `AppRun` with the arguments of the start. When `Exec=` of the desktop file names `AppRun` with
  fixed arguments (Heroic 2.22.4: `AppRun --no-sandbox %U`), `convert` makes `bin/.panpak-exec` instead, which sets `APPDIR` in the same way
  and passes them first; the arguments of an `Exec=` that names another program are not used, as the AppImage does not use them. The values a
  start script gets: `APPDIR` is the root of the tree, whatever the caller had; Panpak never gives `APPIMAGE` (it would name a file that does
  not exist, and an app that sees it may try to update or integrate itself), `ARGV0` or `OWD` (they describe one start of the AppImage
  launcher); the record of §7.5 never takes them. `--entry` chooses another start, and `doctor <app>` says which one an installed conversion
  has. The reason: the `AppRun` prepares what the program needs (Inkscape's sets the loaders of GdkPixbuf and runs the tree's loader, GIMP's
  sets the paths of its Python plug-ins), and the rules that guessed a better start from the files (the program of `Exec=`, a script next to
  `<name>.bin` in the place of the `AppRun`, an `AppRun` that runs `systemd-run`) are gone: the measure of the 39 AppImages on Fedora Silverblue 45 and Bluefin 44
  (2026-12-19) started more of them from the `AppRun` with the rules below than with those guesses: 28 and 29 of 39 alive after 30 s,
  against 27 and 28 (a prototype of these rules; on Bluefin 15 apps ran again with it and 24 keep the result of an earlier prototype;
  `docs/bench-data/appimage-parity-2026-12-19/`).
- **A static start program.** An `AppRun` that is an ELF program without an interpreter (a static program, as sharun and the `AppRun` of
  appimage-builder are) starts without `LD_LIBRARY_PATH` (§7.1): `bin/.panpak-run` unsets it, and `convert` says so. A static program reads
  the variable only with its own glibc, and an old one stops before `main` on `$ORIGIN` (the static `AppRun` of bauh 0.10.7, built with
  the glibc of Ubuntu 16.04, 2026-12-19); outside Panpak it gets no such value either. The programs it starts get the variable again only
  if it sets one.
- **The image of the AppImage.** The image starts where the ELF of the runtime ends (the end of its table of section headers), as the runtime
  of the AppImage finds it; nothing else of the runtime is read but the `.upd_info` section (§3.1.15). When that image is a squashfs that lies in the slot of uruntime for a
  description (the squashfs, zeros up to 128 KiB, then a DwarFS), the app is the DwarFS, as that runtime starts it (Alacritty 0.17.0 of pkgforge, 2026-12-27). No other place of
  the file is searched: when a squashfs has more data after it than it has itself (and more than 128 KiB) in any other form, `convert` cannot tell which part is the app and refuses. An AppImage whose AppRun is a
  script and whose other files only describe an app has nothing to start, and is refused (`--entry AppRun` converts it all the same). `convert` reads two kinds there:
  squashfs 4 (blocks up to 1 MiB, the size of PrismLauncher 11) and DwarFS (format 2.3 to 2.5, blocks compressed with zstd or not at all;
  VSCodium 1.143 and RPCS3 0.0.44 are DwarFS, 2026-12-19). Anything else is refused with what was found. The image is read as data, by
  readers that run as the person who converts: the DwarFS reader keeps at most 64 MiB of metadata and 256 MiB of unpacked blocks, unpacks at
  most four times the bytes of the files plus 1 GiB in all (VSCodium and RPCS3 unpack 0.88 and 1.10 times, `docs/bench-data/dwarfs-unpack-2026-12-19/`), stops the list of the image at
  1,000,000 entries, 128 names or 4096 bytes in a path, 256 MiB of paths, and 2^24 chunks counted for the sizes of the files (a file
  met again is not counted again), refuses a name that is not one plain name or not UTF-8 and
  a folder found twice, and a malformed image stops `convert` with an error, never a crash
  (`third_party/dwarfs/PANPAK-CHANGES.md`).
- **The version of the app.** `--version` gives it. Else `convert` takes the first of three sources, in this order, that says a version, and
  names in its output the one it took:
  1. `X-AppImage-Version=` of the desktop file;
  2. the name of the AppImage file: the first part between `-` and `_`, after `.AppImage` is taken away, that is a version
     (`Inkscape-1.4.4.AppImage` gives `1.4.4`);
  3. the AppStream file of the app: a file `*.xml` in a folder `share/metainfo` or `share/appdata` of the tree (at most 64 files of at most
     1 MiB are read) whose name, `<id>` or `<launchable type="desktop-id">` names the desktop file that `convert` chose; its highest `<release
     version=...>`.
  Each value is read as a version when it starts with a digit, or with `v` and a digit (the `v` is dropped), up to the first character that is
  neither a digit nor a dot, without dots at the end (`26.8.3.1.basic` gives `26.8.3.1`, `v0.12.6` gives `0.12.6`), and only when it has a
  dot and at most 64 bytes. The order, not the highest value: the desktop file does not change when the file is renamed, the name of the file is the one the author changes at each release, and an
  AppStream file was often left behind (Krita 6.0.5 carries the one of 5.3.5, MuseScore 4.7.8 the one of 4.6.5) and a desktop file can carry
  an unrelated number with no dot (bauh 0.10.7 says `X-AppImage-Version=089`), 2026-12-19. On 34 AppImages this order and the name first gave the same versions (2026-12-23). When none of the three says a version, `convert` makes one from
  the time of the conversion, `0.YYYYMMDD.HHMMSS` in UTC, and says so: it grows at each conversion, and its form says that the version was
  made, not declared: a client MUST NOT show it, and says "Unknown version"; no field of the manifest says where the version came from. The version is the text that a person reads; what is newer
  is decided by `[release].revision` (§3.1.10). `Version=` is the version of the Desktop Entry specification, never of the app, and is not
  read, and the program is never run to ask its version. A built package writes its version in `[app]` itself.
- **The default permissions.** Without `--permissions`, `convert` declares: the five personal folders of the person (`documents`, `pictures`,
  `music`, `videos`, `download` in `xdg_dirs`, `rw`: never the whole home nor a hidden folder), `network`, `audio`, `notifications` and
  `printing`, `x11` with the environment of "X11 and Wayland" below, and for some apps with a web engine `inner_sandbox` (above); the window, the GPU
  and the file dialog are given to every app. The reason: the AppImage saw the whole home, and the apps that
  work on files (a vault of Obsidian or Logseq, a project of Kdenlive or Shotcut) keep them in the personal folders; a file elsewhere is opened
  with the file dialog. With `--permissions` the file gives every permission: nothing of this list is added, nor `[launch.env]`, and
  `convert` warns when the file does not give `x11` (an app that uses X11 opens no window), `printing` to an app that uses libcups, or
  `inner_sandbox` to a Chromium browser.
- **X11 and Wayland.** Without `--permissions` every conversion gets `x11 = true` and, in `[launch.env]`, `QT_QPA_PLATFORM = "wayland;xcb"`
  and `SDL_VIDEODRIVER = "wayland,x11"`: Wayland first, X11 when Wayland is not there or the app forces it, the same for every app; GTK keeps
  its own order (Wayland first), and Electron the rule of every package (§9). Nothing of the tree is read to choose: the toolkit chooses as it
  does outside Panpak, where X11 is always there through Xwayland. The reason: the rules that read the tree (the Qt plugins it carries, a start
  script that forces X11, a program that sets `QT_QPA_PLATFORM`) missed apps at each new sample, and an app that needs X11 and lacks it opens
  no window. 11 of the 39 AppImages tried on Fedora Silverblue 45 and Bluefin 44 opened their window on X11 (2026-12-19,
  `docs/bench-data/appimage-parity-2026-12-19/`; their causes in docs/COMPATIBILITY.md). The price is the X11 permission for every conversion, shown in `install`, `inspect` and `doctor <app>` (§9).
- **`systemd-run` in the view.** In the isolated view of a conversion, when the system has `/usr/bin/systemd-run`, that path holds a small
  script of the runtime instead: it passes over the options (`-E`/`--setenv` set a variable, `--working-directory` changes the folder) and runs
  the command in the same process, already in the unit of the app (§9.3). The script is a sealed file in memory, mounted read-only. An
  `AppRun` that starts its program through `systemd-run --user` (KeePassXC 2.8.0, for a scope of its own) then starts it; the real program
  would need the user manager, which the view does not give ("Failed to connect to user scope bus", Bluefin 44, 2026-12-18). Without a
  command the script exits with 1. A built package has no such script.
- **A glibc that the conversion carries (world B, §7).** A converted tree that carries `libc.so.6` outside `.panpak/glibc/` takes the glibc
  family of the system instead, so that the start is the one of a tree without it, when all of these hold: the system's glibc is not older
  than the tree's; the system's `libc.so.6` defines every `GLIBC_x.y` version that the entry and the other libraries of the tree ask (§7,
  `.gnu.version_r`); and no executable file of the tree names an interpreter of the tree: `/t/...` (GIMP 3.2's programs do, and would run the tree's
  loader with the system's libc), or a relative path that, read from the root of the tree, leads to a file, or that holds `..`. A relative
  path that leads to nothing from the root is not counted: the kernel reads it from the working folder, which the runtime does not change
  (Cura 5.14.1's programs name `lib64/ld-linux-x86-64.so.2`, and its `AppRun` first changes to the folder of the runtime it picks). Then the glibc members of the tree, and every library of the tree that asks
  `GLIBC_PRIVATE` (it belongs to the build of that glibc, as `libc_malloc_debug.so.0`), are left out and come from the system
  when it has them; the other libraries come from the tree. The reason: an AppImage carries an old glibc for old systems (Cura 5.14.1 carries
  2.35 with its loader in `runtime/compat`, and its `AppRun.env` names 2.35 as the version below which its `AppRun` uses them), and its newer libraries can ask more of it than it has
  (its `libpython3.12` asks `GLIBC_2.38`). Otherwise, or when a file cannot be read, the tree stays in world B. The check has bounds
  that are counts, never a time, so its result does not depend on the speed of the disk: 8192 executable files or libraries read, 200 000
  files and folders seen, 4096 version needs in one file. Past one, the tree keeps its glibc, as before the check existed, and `doctor` says
  which bound was passed. Read for the versions: the entry and the libraries of the inventory of the tree (§7), not every program of the
  tree. Not covered: a start script that runs the tree's loader by its path itself (an `AppRun` that does so on a system newer than its
  glibc), and an app that changes by itself to a folder of its tree that holds a loader at the relative path its programs name, and
  starts one of them from there: that program gets the tree's loader with the system's libc and may not start. A built package never carries a glibc outside `.panpak/glibc/`.

- **The graphics stack that no program asks for.** The libraries that come only from the system (§7, addition 1a: `libdrm*`, `libgbm*`,
  Vulkan, the Wayland client) come from the system also when a conversion carries them and no program of its tree asks for them by name, when
  the system has them and the tree carries no glibc: a library of the system asks for them (Mesa, which the process gets when the libglvnd
  family comes from the system, rule 1b), and the farm would otherwise give it the tree's copy. FreeCAD 26.3 carries a `libdrm.so.2` in a
  folder its `AppRun` does not use (`usr/__clobbers__/libdrm-conda-x86_64/...`); next to the system's Mesa, OpenGL on X11 is expected to fail
  with it ("Could not initialize GLX", not measured with and without the rule yet). A built package never carries them (§7, addition 1a).
- **A relative interpreter that leads nowhere.** A program whose interpreter is a relative path of another form than `.//X` (§7.4), with no `.`
  or `..` component, that leads to no file from the root of the tree (nor through a link of the AppImage), gets the entry `loader` of the farm,
  `/t/.farm/loader`, written in place and padded with NUL bytes, and the package asks for runtime 2 (§6.1). Such a program asks for a loader in
  the working folder, which its start script chose by changing folder (Cura 5.14.1's programs name `lib64/ld-linux-x86-64.so.2`, and its
  `AppRun` changes to the folder of the runtime it picks); the runtime does not change the folder. The entry `loader` is the loader of the glibc
  chosen for the tree: the system's, or with a tree that keeps its glibc (world B) the loader of the machine's architecture in the folder of the
  tree's `libc.so.6` (by its real path; a link there, as glibc before 2.34 has, is followed inside the tree), so that the two are of
  one build; with no loader there, the system's. A
  relative path that leads to a file stays as it is, and `convert` names it. A program under `/t` needs the isolated view (§7.4): without it
  the package is refused (`PANPAK-E2009`), as for `.//X`.
- **An interpreter in a folder that the app writes.** A program whose interpreter is an absolute path in `/tmp`, `/var/tmp`, `/dev/shm` or a
  home (`/home`, `/var/home`, `/root`), made of plain names, gets the entry `loader` of the farm as above, written in place and padded with
  NUL bytes, and `convert` names the old path. Its start script writes a loader there at each start (appimage-builder: bauh 0.10.7's
  programs name `/tmp/appimage-<id>-ld-linux-x86-64.so.2`, which its `AppRun` makes), and the view does not start directly a program that the app wrote. An
  interpreter of the system (`/lib64/ld-linux-x86-64.so.2` and the others) stays as it is.
- **The start without the isolated view.** On a system where the isolated view does not work, a converted package is the only one that starts
  (§9.2, layer 3), and only without isolation, as the AppImage it comes from runs: Gate 1, a converted app is never worse off than its
  original file. Two kinds of converted package do not start there either, and are shown and treated as any package that does not start:
  one that keeps a sandbox of its own (`inner_sandbox`, §9.10) and does not go on without it (`inner_sandbox_else`, §3.1.13), and one with programs under `/t` (below). The programs under `/t` are
  counted only once the tree is in the store: before an install, and in `inspect` of a file that is not installed, the row below can be
  shown for such a package; the warning after the install says that it does not start, and `panpak allow` refuses it. It starts only after the person allowed it: `install`, `update` and `inspect` show the row "On this system it will run without
  isolation, like the AppImage it comes from. Panpak will ask you at its first start." (without the last sentence once the person allowed it) at the level Very high risk, the first lines "Protection: Not
  available on this computer" and "Panpak will ask you before opening it without protection." (once the person allowed it, "Off, by your choice" and the date), and under them "Panpak still limits direct
  access to your home folder, but the app can reach other programs on this computer." (what the measures hold, THREAT-MODEL.md KL-4); no
  sentence says what the app cannot do. At a start with no consent, the runtime asks on the terminal, with No as the default answer: it
  first throws away what was typed, and only a whole line that says yes (`y`, `yes`, `s`, `si`, `sì`) is a yes. A yes is kept for the
  installed app (`apps/<id>/outside` in the store, outside what the app can write; the runtime reads it only for a start of the installed
  app, from the folder whose pin it checked, never from a folder next to a package file) and holds while the view is missing, through
  updates; `panpak allow <id>` gives the same consent (it refuses a package that does not start without the view, `PANPAK-E2011`), `panpak
  deny <id>` takes it away before it checks anything else, as in §3.1.14, and `panpak remove` takes it away with the app. A start
  with no terminal (from the menu, or a file opened with the app from the desktop) and no consent is refused with what to do
  (`PANPAK-E2011`), and the person is told in a notification. A
  package that is run from its file, not installed, asks at every start. `doctor` names each converted app that starts there with its consent and its date, and says of the others that they cannot start.
  When the view works, the consent is not read: the app runs isolated.
- **Where the original file is updated (§3.1.15).** `origin.update_info` is the update information of the AppImage, kept as `convert`
  found it or as the converter gave it; it has no effect yet, and a Reader ignores it when it breaks the rules.
- **`[origin]` is written by `convert` only.** `pack` MUST refuse a manifest with `[origin]` (`PANPAK-E0007`): a package packed by hand
  cannot say that it was converted to start without the view. This is no barrier against a modified tool: a signer that writes `[origin]`
  gets only what a converted AppImage gets, a start without isolation after the person allowed it.
- **A conversion with programs under `/t/`.** `convert` rewrites an interpreter relative to the working folder (`.//...`) to the tree at `/t`
  (§7.4), so such a package does not start without the view, as a built one: an exception to Gate 1, only on a system without the view.

No field of the format exists only for conversions beyond `[origin]`, and a Reader tells a conversion by `[origin]` alone.

## 8. Out of scope of v1 [INFORMATIVE]

zstd dictionaries, Landlock-filtered networking (requires ABI >= 4,
kernel 6.7), erofs mounts.

## 9. Runtime sandbox (stub policy) [NORMATIVE for [permissions]; kernel details are INFORMATIVE]

`[permissions].x11` is optional, default false. With `true` the runtime adds the explicit rule for `/tmp/.X11-unix` (also ResolveUnix if
supported), and the `AbstractUnixSocket` scope depends on the system libxcb:
- when the system's `libxcb.so.1` and every copy of `libxcb.so.1` in the tree reach the display by the path of its socket (libxcb 1.16 and
  later), the scope stays on and the runtime sets `DISPLAY` to that path, `/tmp/.X11-unix/X<n>`, for a local display `:<n>` or `:<n>.0`. The sign is read from
  the file, never by running it: the bytes `unix:` with a NUL byte before and after, which libxcb holds since 1.16 for the form `unix:<path>`
  (1.15 has none); the file is read as data, at most 16 MiB (`docs/bench-data/libxcb-path-2026-12-19/`: with the scope on, 1.15 reaches no
  form, 1.17.0 reaches both path forms). The copies of the tree are the files that the signed index (§4) lists with the SONAME
  `libxcb.so.1`, or whose name is `libxcb.so.1` or begins with `libxcb.so.1.`, read through the tree one at a time (with more than 16 of
  them none is read and the scope is off): a start script
  can put the folders of the app before the system's in `LD_LIBRARY_PATH` (the binary `AppRun` of appimage-builder does), and the process
  then loads the app's copy (Cura 5.14 carries a libxcb without the sign, which with `DISPLAY` as a path does not start,
  `docs/bench-data/final-parity-2026-12-19/`);
- when the session has no `DISPLAY` there is no display to reach: the scope stays on, `DISPLAY` stays unset and the library is not read;
- otherwise (no sign, a file that cannot be read, no `libxcb.so.1` on the system, a copy of the tree without the sign or that cannot be
  read, more than 16 copies, or a `DISPLAY` that is not a local display) the scope is not applied, as before: libxcb 1.15 tries the
  abstract socket first and stops on the error of Landlock. `install` cannot know the `DISPLAY` of a later start: it says what the
  libraries allow; where the files of the version cannot be read yet (an install from an address or an update, before the download), the
  copies count as unreadable, and so does an index that cannot be read, so a line never says that the scope stays on without having read
  them.
The signal scope stays active in both cases. `install`, `doctor <app>` and every start say which case holds, and `install` adds
"Abstract-socket isolation will be disabled." only in the second. `install` and `doctor <app>` MUST say that the app can see and control the
other X11 apps of the same X server (not Wayland windows), read what is typed in them, and read what is copied in any app, at any time;
every start MUST say, in a shorter form, that it can see and control the other X11 apps and read what is copied in any app (Wayland windows
are not seen; they get input from an X11 app only when the compositor or a portal
allows it after asking; THREAT-MODEL.md §3). `convert` declares the permission for every conversion (§7.9, "X11 and Wayland"). It is a
signed concession to review before distributing the converted package.

With `x11 = "fallback"` the app gets X11, all that `true` gives, only in a session without Wayland. The runtime decides once, at the start,
before it reads the permissions, and the inner stub gets the answer. A session has Wayland when `WAYLAND_DISPLAY` is not empty and names a
socket that is there: an absolute path, or a name in `$XDG_RUNTIME_DIR`. A value that names nothing does not count. The runtime MUST NOT connect
to it. With Wayland the app gets nothing of X11 from this permission (a socket in `sockets_allow` is still given), and `DISPLAY` and `XAUTHORITY` are taken out of its environment. A manifest with
`"fallback"` whose `[host].display` does not name `wayland` is refused, by `pack` too. Another word is refused with `PANPAK-E0002`. `install` and the page
of the app show the row of `x11` in a session of X11 and nothing with Wayland; `inspect` says the rule where X11 is not given. An update from
`"fallback"` to `true` MUST ask, whatever the session; the opposite asks nothing.

- App tree: Landlock read+execute, never write. After materialization,
  tree and blob files and dirs lose their write bits (`chmod a-w`,
  marker `trees/<hash>.readonly`): blobs are shared across trees and
  apps, a write would alter them everywhere.
- Writable: the two app roots of §9.1, the `rw` home paths (§3.1.2) and
  `/tmp`, all EXCEPT `Refer` (from ABI V2 `from_all` would include it: it
  would allow hardlinks to tree files; without it, same-dir renames stay
  possible). `~/.local/share/<id>` is no longer writable.
- Read-only: the user's theme, font and icon files listed in §9.1 and the
  `ro` home paths.
- Read-only: `/usr` `/lib` `/lib64` `/etc` `/proc` `/sys` `/run`. With `inner_sandbox`, `/proc` of the view
  also gets `WriteFile` and `Truncate` (§9.10).
  On Landlock below V9 this also lets an app connect to any Unix socket
  under `/run`, including the D-Bus session bus (THREAT-MODEL.md §3).
- `/dev`: only nodes `null`, `zero`, `full`, `urandom`, `random`, `tty`
  + dirs `dri`, `shm`, and the pseudo-terminals: `ptmx` and `pts` (see below); with the category `camera` of `devices`, the capture
  nodes of §3.1.5 (read and write), and inside the view the listing of `/dev`. Explicit fallback (with warning) to whole
  `/dev` if the kernel rejects per-file rules; privileged nodes stay
  protected by DAC/capabilities. From Landlock V5 the device ioctl right
  (`IoctlDev`) is granted only on `tty` (termios, window size), on `dri` (the GPU) and, with the category `camera`, on the capture nodes of §3.1.5;
  an ioctl on any other device the app opens is refused with `EACCES`, whole-`/dev` fallback
  included. Descriptors the app inherited (its standard streams) are not affected.
  *Pseudo-terminals.* Every app can open a pty (a terminal emulator, an editor or IDE with a terminal, a program that
  uses `openpty`), so there is no permission for it. The isolated view has a devpts of its own (a new instance, with its own `ptmx`),
  never the host's, so the ptys an app can see are its own and not the terminals of the user. `ptmx` and `pts` get read, write
  and the device ioctls (window size, session, job control); `TIOCSTI` and `TIOCLINUX` stay refused by the system call filter (§9.8).
- Read-only: the system caches of §9.9 (`/var/cache/fontconfig`), mounted into the view and given
  one Landlock rule each.
- TCP networking: denied by default (`network = false`). With
  `network = true` and no port listed, the app has the whole network: the
  runtime MUST NOT filter TCP, and MUST NOT refuse the start on a kernel
  without Landlock V4 (there is nothing to filter). With `network = true`
  and ports, only the manifest-allowlisted ports pass (`network_allow_tcp`
  for connect, `network_bind_tcp` for listen). Landlock filters the TCP
  port, not the address: a granted port is open to every address,
  loopback or not. The filter of ports needs Landlock V4 (kernel 6.7 or later). On kernels without
  Landlock V4 the network is not filterable: the runtime MUST refuse
  by default, and MAY start ONLY with `--network-unfiltered` from the
  CLI (never from the manifest), with a warning at every start; ports
  listed with `network = true` are always refused there. Landlock
  never filters UDP; in the isolated view (§9.2) an app that asks for no network has no
  network but the loopback interface.
- Landlock ABI: highest supported detected with HardRequirement (kernel 7.0:
  V8; kernel 7.2.7: V9). Minimum: V1 (kernel 5.13).
- Fail-closed self-test after `restrict`: `/dev/null` MUST open and
  creating a file in the tree MUST fail, otherwise hard error.
- If Landlock is not applicable: hard error, NEVER silent fallback.
- A seccomp filter is installed as the last step before the app is executed (§9.8); if the kernel cannot
  install it the start fails with `PANPAK-E3002`.

### 9.1 Private folders and environment [NORMATIVE]

Before the sandbox is applied, and after the manifest has been verified, the
runtime creates these folders with mode 0700 (an existing folder is kept; a symbolic link
or a file in its place is an error):

| Folder | Path |
|---|---|
| private home | `$XDG_DATA_HOME/panpak/userdata/<id>` (default `~/.local/share/...`): the only folder of the data of the app |
| config, data, state | `.config`, `.local/share`, `.local/state` below the private home |
| cache | `$XDG_CACHE_HOME/panpak/<id>` (default `~/.cache/...`); `tmp` below it is for large temporary files without the view |
| temporary files of the view | `$XDG_CACHE_HOME/panpak/.tmp/<id>`: the large temporary files in the view (§9.4), outside the cache, in a folder that no app in the view sees |

They are not inside the store. The private home is the home of the app. With the isolated view (§9.2) it is mounted at the
path of the real home folder, so that `$HOME` is the same path as for every other program and the app writes where it
expects to: `~/.config`, `~/.local/share`, `~/.local/state` and any other file or folder it makes in its home. The cache is
mounted at `/panpak/cache`, and `~/.cache` in the private home is a link to it (§9.2, "Mount points"). Without the view (a system where bubblewrap cannot run) `HOME` is the private home itself, the
cache is `$XDG_CACHE_HOME/panpak/<id>`, and the rules of the earlier format apply to the environment of the user (below,
"Without the view"). The runtime sets, for the app:

| Variable | Value |
|---|---|
| `HOME` | unchanged in the view; the private home without it |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` | `~/.config`, `~/.local/share`, `~/.local/state` (the folders of the private home) |
| `XDG_CACHE_HOME` | `~/.cache` in the view (a link to the cache folder, mounted at `/panpak/cache`); the cache folder without it |
| `TMPDIR`, `SQLITE_TMPDIR` | a folder on disk, emptied when the last copy ends: in the view the folder of the temporary files of the view (above), mounted at `/var/tmp` (a tmpfs of the copy when the shared folders could not be prepared, §9.4), and `TMPDIR` is `/var/tmp`, a short path whatever the home is; without the view the folder `tmp` of the cache of the app itself; `/tmp` of the view is in memory (§9.4); the placeholder `${TMPDIR}` in `[launch]` means the same |
| `XDG_CONFIG_DIRS`, `XDG_DATA_DIRS` | the existing value, or the XDG default (`/etc/xdg`; `/usr/local/share:/usr/share`); without the view then the user's real config or data folder. `XDG_DATA_DIRS` also gets the tree's `usr/share` first when it is a real folder of the tree, with neither `usr` nor `usr/share` a link (the layout of an AppImage; as Flatpak puts `/app/share` first); an equal entry of the existing value is dropped. The `[env]` list of the manifest (§3.1.6) goes in front of that, and a record of a start script (§7.5) puts its own entries in front at the starts that use it; the same folder can then appear twice, which changes nothing |
| `GTK_THEME` | see below |
| `CUPS_SERVER` | `/run/cups/cups.sock` in the view with `permissions.printing` when the user's environment names a path (the print socket, §3.1.5); unchanged otherwise |
| `PULSE_SERVER` | `unix:$XDG_RUNTIME_DIR/pulse/native` in the view with `audio = true` when that socket exists (the socket of the sound server of Panpak when it answers, §9.2), in place of any value of the user's environment (a client configuration that names another server would send the app past the view, as Flatpak also sets it); unchanged otherwise. A value of `[launch]` `env` comes after it |
| `GIO_USE_VFS` | `local` in the view when the app cannot reach GVfs: no `permissions.gvfs` and no session bus in `sockets_allow` (§3.1.5), in place of any value of the user's environment; a value of `[launch]` `env` replaces it; unchanged otherwise |
| `SSH_AUTH_SOCK`, `GPG_AGENT_INFO`, `SSH_AGENT_PID` | removed |
| `DBUS_SESSION_BUS_ADDRESS`, `DBUS_SYSTEM_BUS_ADDRESS` | `disabled:`, an address no D-Bus library can use, unless `sockets_allow` lists that bus (a socket named `system_bus_socket` is the system bus, any other D-Bus socket the session bus); then unchanged |
| from `[launch]` | `env` values, and `args` before the user's arguments |

`XDG_RUNTIME_DIR` is not changed. Hiding the agent and bus variables is hygiene, not a barrier: without the view an app can still open the bus or an agent socket by its path (§9.2, layer 3). Libdbus, GDBus and sd-bus do not look for the bus when the address is `disabled:` (tested with a private bus). The app can write only in the private home (with the cache),
the `rw` home paths and `/tmp`. Everything the isolated view shows in the home (a granted folder, the tree of the
app, the environment below) is mounted outside the private home and reached through a link that the runtime makes there (§9.2, "Mount points");
a link stays when the grant ends, leads to nothing at the starts without the grant, and is not data of the app. A folder of the user that is not granted is never there. There
is no migration from the folders of the earlier layout (`config`, `data`, `state`, `tmp` below the persistent root); they
are not read.

*The environment of the user.* The app sees the same fonts, themes, icons, cursors and toolkit settings as every other
program, at the real paths, inside its home (through the links of §9.2, "Mount points"). Each of these folders is mounted **read-only**, as it is (a bind mount of the
user's folder, `--ro-bind`), with any bubblewrap: nothing is copied and nothing depends on a version of bubblewrap or of the
kernel. A change the user makes meanwhile (another theme, a new font) shows in a running app; the app cannot change these
files (a write fails with "read-only file system"). An app can put a file of its own in the place of the link to one of them (Qt and KDE save
`kdeglobals` by writing a new file and renaming it over the old one); it sees its own file until its next start. At every start the runtime puts the
link back, so the user's file wins, and sets the app's file aside as `<name>.panpak-moved` in the same folder (a file replaces the file set aside before;
a folder is moved aside to `<name>.panpak-moved` or `<name>.panpak-moved-<n>`, at most 9 of them, after which that link is not made, which the runtime
says on standard error): as before, a write of the app to the environment of the user does not stay. A start without the view makes no links: what the
view left in the private home leads to nothing there, so the app finds no environment of the user, as before, when it found empty folders. For the entries that exist:

- `~/.config`: `fontconfig`, `gtk-3.0`, `gtk-4.0`, `qt5ct`, `qt6ct` (folders); `kdeglobals` and `Trolltech.conf` (files);
- `~/.local/share`: `fonts`, `themes`, `mime`, and each theme folder of `icons` except `hicolor` (folders);
- `~`: `.fonts`, and each theme folder of `.icons` except `hicolor` (folders).

A mounted folder shows what is in it now, files that are added or replaced included. A mounted *file* is the file that was there when
the app started: a program that replaces it by a rename (KDE writes `kdeglobals` that way) is not seen until the next start.

In those folders, `gtk-3.0/bookmarks`, `gtk-3.0/servers` and `gtk-4.0/bookmarks` are empty files (they list what the user has
been doing), and the user's `hicolor` icon theme (`~/.local/share/icons/hicolor`, `~/.icons/hicolor`) is not in the view, which is why the icon folders are mounted theme by theme. It is the folder where `install` puts the menu icons of the apps (§3.1.3), which the app has no use for, and it has no
`icon-theme.cache`, so Qt looks up each icon name file by file in every size folder: 40,247 failed `access()` calls and
about 100 ms more before the window of QOwnNotes appeared; mounting the whole `icons` folder with an empty `hicolor` was measured too and cost 170 ms (the user's `hicolor` cannot be hidden inside a folder that is mounted whole). The list of recent files is the app's own, in its private
home; the file dialog of the portal shows the real one. The user's `mimeapps.list` and `user-dirs.dirs` are not mounted:
the runtime writes the ones of the app (the opener, the granted folders) into the private config folder.

*Without the view.* `HOME` is the private home, the environment of the user is read from the real folders (Landlock
read-only rules for the same entries, and `hicolor` is not readable), found through `XDG_CONFIG_DIRS` and `XDG_DATA_DIRS`,
and fonts are found through a `fonts.conf` that the runtime writes at every start into
`$XDG_CONFIG_HOME/fontconfig/fonts.conf` (it includes, with `ignore_missing`, the real `fonts.conf` and `conf.d` of the user, and adds as `<dir>` the real
font folder and `~/.fonts`; it carries the marker `X-Panpak-Generated`, and a file without the marker is the user's). `panpak doctor` says so.

*Dark theme.* GTK3 reads the dark preference from dconf, which the app cannot reach
with a private config folder. If `GTK_THEME` is not set and `gsettings` is at `/usr/bin/gsettings` or `/bin/gsettings` (never searched in `PATH`),
the runtime reads `org.gnome.desktop.interface` `color-scheme` and `gtk-theme` before
the sandbox, waiting at most 200 ms in total. If the scheme is `prefer-dark`, it sets
`GTK_THEME=<gtk-theme>:dark` (`Adwaita:dark` when `gtk-theme` is empty). Any failure
is ignored. An app that carries libadwaita (a SONAME `libadwaita-1.so` in the signed index) gets none: it follows the desktop by itself, through the settings portal, and with the variable it leaves its own style out. Without the isolated view it has no portal, and is light.
The value is read once at start: the theme does not follow changes while
the app is open. The settings portal is planned to replace this.

Landlock binds each rule to the folder opened when the rules are built, so a later
replacement of a path by a link does not extend the access.

### 9.2 Isolation layers and the isolated view [NORMATIVE for the policy; the mechanism is INFORMATIVE]

The runtime keeps an app away from local Unix sockets (D-Bus, systemd of the user, gpg-agent,
ssh-agent, audio servers) with independent layers, and uses every layer the machine offers:

1. *Isolated view.* If `bwrap` of the system exists and works, the app runs in a view built by
   bubblewrap. The runtime MUST take bubblewrap, and every other program it runs outside the sandbox, only from `/usr/bin`, `/bin`,
   `/usr/sbin`, `/sbin` and `/run/current-system/sw/bin` (never from `PATH` or from a running process), and only when the file, after its
   links, belongs to root and neither its group nor others can write it, in folders of root that others cannot write or that have the
   sticky bit (THREAT-MODEL.md §2.7). The view has: a new tmpfs as `/`, made read-only,
   with only these of the host put in it read-only: `/usr`, `/etc`, `/sys` (the folders Landlock lets the app read), `/nix/store` and
   `/gnu/store` when they exist, and the symbolic links at the top of the host's `/` (`/bin`, `/lib`, `/lib64`, and
   `/home` where the homes are in `/var/home`). Nothing else of the host's `/` is in the view: not `/var`
   (a new, empty tmpfs that holds only the links `/var/run` and `/var/lock` to the new `/run`), `/opt`, `/srv`,
   `/mnt`, `/media`, `/root`, `/boot`, `/snap`, nor the part of `/nix` and `/gnu` that is not the store, because a
   folder of the host can hold a socket that a Landlock below V9 does not stop the app from using. A path
   that the runtime must give to the app (a granted folder, an opened file) is mounted at its own place wherever it is. `/dev` is a new
   minimal one (the nodes of §9, a devpts of its own, the GPU folder `dri` of the host, and with the category `camera` of `devices` the capture nodes of the host of §3.1.5); a new `/proc`; a new tmpfs for `/run`; `/tmp` and `/dev/shm` as in §9.4; the private home of the app (§9.1) mounted at `$HOME` (writable),
   with the cache of the app as `~/.cache` (see "Mount points" below), the `home_paths` as declared, the environment of the user listed in §9.1 (read-only), the Xauthority file with `x11 = true`, a file opened with
   `panpak open` as granted, and from the store the tree, the library folder `farms/<root>`, the loader and
   the stub (read-only); the link `/t` to the tree of the app, for every app (§7.4; a link of the host's `/` with that name is not put in the view); a new tmpfs for `$XDG_RUNTIME_DIR`
   with only the sockets of the policy below and, with `permissions.gvfs`, the FUSE tree of GVfs (§3.1.5) as a bind mount; with `permissions.printing`, the folder of the print socket of the router at `/run/cups` (read-only, §3.1.5); for an app with network (`network = true` or a TCP port) the folder in `/run` that holds the target of `/etc/resolv.conf` and the folder of systemd-resolved, read-only (name resolution), and for an app without network only that target file: the folder of systemd-resolved holds the socket of the resolver, which MUST NOT be in the view of an app without network unless its manifest names it in `sockets_allow`;
   the X11 socket of `$DISPLAY` only with `x11 = true` (through it the app also reaches the clipboard and the primary selection of the
   session, which Xwayland passes between X11 and Wayland apps: THREAT-MODEL.md §3). A folder of the system is hidden (an empty read-only tmpfs over it) only by this closed
   rule: where the farm of the app links the package's `libenchant-2.so.2` (§7.7) and the package does not include a glibc (§7), the folders of the providers of Enchant,
   `/usr/lib/x86_64-linux-gnu/enchant-2`, `/usr/lib64/enchant-2` and `/usr/lib/enchant-2`. Each is resolved on the system first and hidden at
   its real path, once, only when that is a folder inside `/usr`; a link in its path is never given to bubblewrap, and one whose target is not a
   folder inside `/usr` is left as it is. Where the farm links the system's copy, or none, the runtime reads that one link and mounts nothing. The view uses its own user, PID and mount
   namespaces, and its own IPC namespace unless `x11 = true`. It shares the network namespace of the host when the
   manifest asks for network (`network = true`, `network_allow_tcp` or `network_bind_tcp`) and has a network
   namespace of its own, with only the loopback interface, when it does not; the resolver socket is
   in the view only in the first case, or when `sockets_allow` names it. The app
   is in a new session and ends with the runtime. Inside, `TMPDIR` and `SQLITE_TMPDIR` are `/var/tmp` (§9.4).
2. *Landlock*, as in §9, applied inside the view when there is one. With Landlock V9 (path
   sockets) the sockets of the policy get a `ResolveUnix` rule and every other path socket is denied outside the folders the app may
   write; without the view these include the shared /tmp (layer 3).
3. *None*: only a package converted from an AppImage starts on this layer, after the person allowed it (§7.9), at the level Not
   isolated: the runtime starts it with Landlock and the seccomp filter, and promises nothing about what it keeps out. What they still
   do there is described in THREAT-MODEL.md, KL-4, as a fact and not as a promise. An app to which the person gave full access (§3.1.14) starts with neither, here as elsewhere. Any other package, and an app with `inner_sandbox`
   (§9.10) that does not go on without it (§3.1.13), MUST NOT start on this layer (`PANPAK-E2009`). The one exception is the socket probe (`PANPAK_SOCKET_PROBE`,
   docs/SOCKET-PROBE.md), a measurement mode that the person turns on: on a system where the view works it runs a package without it,
   converted or not, with Landlock and the seccomp filter and without the question, except one with `inner_sandbox` that does not go on without it or with programs
   under `/t`, which it refuses as above (THREAT-MODEL.md KL-20). The technical lines say what Panpak does, not what the kernel blocks:
   `install`, `update` and `inspect` print "session bus: not filtered (no isolated view)", and `doctor` "local sockets: not filtered (no
   isolated view)". The state "Partial on this computer" is only for the view on a kernel below Landlock V6, and the line under it says what is
   missing.

**Mount points.** Bubblewrap makes the mount point of each mount of the view, and follows a symbolic link that it finds on the way. A runtime MUST make every
mount point of the view in a tree that no app can have changed: a file system that bubblewrap makes new in the same call (the root of the view, `/run`,
`/tmp` when it is not shared, `/var`, the runtime folder) or a read-only folder of the system, never strictly below `/var/tmp` or `/dev/shm` of the view (folders of the host that
the copies of the app write). A shared `/tmp` (§9.4) is a folder of the host that the running copies of the app and the programs of the person outside
the sandbox write: its only mount point MUST be `/tmp/.X11-unix`, and a view that would make another one there, by its names or through a link of the
host, MUST keep a `/tmp` of its own. It MUST NOT make one inside the private home or the cache of the app, which the app
and its running copies can change, nor strictly inside a folder that the app may write by a grant (that folder already shows what is there). So every mount
that the app finds in its home (a granted folder, a file opened with `panpak open`, the environment of the user, the tree, the farm and the stub when the
store is in the home folder, a socket) is made at the same path below `/panpak/home`, and the cache at `/panpak/cache`; the root of the view is made
read-only at the end, so no app changes `/panpak`, and a folder of the host's `/` with that name is not put in the view. At each start, before bubblewrap
runs, the runtime makes in the private home a symbolic link to each of those mounts at its usual place (and `~/.cache` to the cache), through descriptors:
a folder on the way that is a link or a file is never entered (that link is not made, which the runtime says on standard error), and nothing is created,
opened or removed through a link. What is at the place first: an empty file or folder (the mount point of an earlier runtime) is removed; another link is
replaced; a file or folder of the app is moved aside to `<name>.panpak-moved` (or `<name>.panpak-moved-<n>`), which the runtime says on standard error, or,
at the place of the environment of the user, set aside as §9.1 says. A link stays in the private home after the start: at a later start without that
mount it leads to nothing, so the app finds nothing at that place (an earlier runtime left an empty folder or file there). The runtime, bubblewrap and
the runtime inside the view MUST NOT go through those
links: they start the runtime inside the view, read the tree, run the program and make the Landlock rules from the paths below `/panpak`, which get the
rights that the home has (§9); a path of the private home that is not a mount gets no rule of its own (the home covers it). The source of each mount is a
path of the user or of the store, or a folder that the runtime keeps for this app, never one of another app (a socket of `sockets_allow` is
mounted from its own path, wherever it is): the temporary files of the view have a
folder of their own (§9.1). The runtime refuses (`PANPAK-E5001`; the person copies the file to another folder) a file given to `panpak open` that is in
the folders that it keeps for the apps (`$XDG_DATA_HOME/panpak/userdata`, `$XDG_CACHE_HOME/panpak`, `/dev/shm/panpak-<uid>`, `/dev/shm/panpak-<uid>-tmp`, `$XDG_RUNTIME_DIR/panpak`),
with or without the view and the document portal, and a folder for renaming that is in them or holds them. It also refuses a file that the view mounts by
its path (without the document portal), or the folder of a file opened for renaming, strictly below `/var/tmp` or `/dev/shm`, or that is or holds a place
that the view makes itself, checked on the path that the view mounts. Before it makes the links of the home and runs bubblewrap (the probe of §7.5, when there is one, makes the links of its own view first), the runtime refuses to start
(the reason on standard error) when the home is below `/panpak`; when a mount or a link that replaces what the host has at a place (the session bus, the
folder of the proxy, the Wayland socket, the opener) would be inside a folder that the app may write by a grant; when a granted folder is, or holds, a place
that the view makes itself (`/`, `/tmp`, `/run`, `/var`, `/var/tmp`, `/dev`, `/dev/shm`, `/proc`, `/panpak`, `/t`, the runtime folder by its name and by
its real path); when a mount would be strictly below `/var/tmp` or `/dev/shm` of the view; when the walk to the place of a mount outside the home, made
as the kernel makes it, one name at a time (a link replaced by its text, read from the folder it is in, also when it leads nowhere on the host), goes
through the home or below `/var/tmp` or `/dev/shm` (a link on the way counts, also one directly in them), goes through more than 40 links or 4096 steps, meets a name that cannot be looked up for another reason than being absent or not a folder, or has `..` after an
absent name; when a `..` of a place (also one below the runtime folder) or of the runtime folder goes above `/`; and when the walk to the runtime folder does any of that (a place below the runtime folder, a new file system of the view, is not
looked up on the host). A place that is not walked (below the home or the runtime folder, or any place without a private home) is refused when it has a `..`. The walks are made when the view has a private home; without one only the names are checked: a place or the runtime folder with a `..`, or below `/var/tmp` or `/dev/shm`, is refused. When `/tmp` would be shared (§9.4), the places, the home and the runtime folder are walked with or without a private home, to keep `/tmp` private when one leads into it. The home is known by its canonical path and by the name that `HOME` gives it (`/home/<user>`
where `/home` is a link). A runtime folder that is in the home or below `/var/tmp` or `/dev/shm`, by its name or by the walk, MUST be refused with
`PANPAK-E3003`, whose text says that the runtime folder of the session is where the view cannot make it and how to move it; `panpak doctor` MUST
name the case (THREAT-MODEL.md KL-47 (7)). The folder of an app in the runtime folder, `$XDG_RUNTIME_DIR/panpak/<h>`, holds the sockets of its
starts, the lock of its copies and its notes; `<h>` is the first 32 hex digits of the SHA-256 of `panpak app runtime folder`, a zero byte and the app
id, so that its length does not depend on the id. The first start of the app in the view writes the id in the file `id` of that folder; a start
whose id is not the one written there MUST be refused, so that two apps never share the router or the sockets of the folder. The path of a socket has at most 107 bytes: a start whose longest socket there would not fit
(`/cups-<8 hex>/.cups.sock` with `printing`, else `/proxy-<8 hex>/real`, for the D-Bus layer, which a start makes when the session has a bus that the
app does not get whole; `/wayland-<pid>` when the compositor's socket is there) MUST be refused before anything is made, with `PANPAK-E3004`, whose
text names the runtime folder and how to set a shorter one. That is a runtime folder of more than 42 bytes with the D-Bus layer and `printing`, of more
than 47 with the D-Bus layer without it, of more than 51 with only Wayland. The socket of the opener of addresses is not counted: when it does not fit, only that channel is off. Inside the view the tree, a program and the libraries of the store have paths below `/panpak/home` when the store is in the
home, and so do the variables that point into the tree (`[env]`, §3.1.6, and the folders of the tree in `XDG_DATA_DIRS`): a program that reads its own path (`/proc/self/exe`, `realpath`) sees that one. THREAT-MODEL.md, "Mount points of the view", gives the reason and
the limits.

On top of the view there is an optional fourth layer, the filtered session bus (§9.5). Without it the app
has no session bus, as before.

The sockets of the policy are the `sockets_allow` entries and these, when they exist: the Wayland
socket named by `WAYLAND_DISPLAY`, the journal sockets `/run/systemd/journal/socket` and
`/run/systemd/journal/dev-log`, the resolver socket `/run/systemd/resolve/io.systemd.Resolve` (only for an app with network), and, with
`audio = true`, `$XDG_RUNTIME_DIR/pulse/native`, the socket of the PulseAudio protocol (served by pipewire-pulse or by PulseAudio).
That protocol carries no video: pipewire-pulse makes no object for a video node, so `audio` gives no camera and no stream of screen
sharing. In the view, when that socket exists, the runtime sets `PULSE_SERVER` to `unix:` and its path (§9.1).

The sound server of Panpak [NORMATIVE for what the app gets; the mechanism is INFORMATIVE]. A client of the PulseAudio socket of the session
can change the volume and the output of every program and make the sound server, outside the sandbox, load modules (THREAT-MODEL.md
KL-30). In the view, when the sound server of the session is pipewire-pulse, the runtime folder has the bus of the user's systemd and
`pw-config` (a tool of PipeWire, from 0.3.70) is installed, an app with `audio` MUST get instead the socket of a sound server of Panpak, and
not the socket of the session:

- one server for the session, a second pipewire-pulse started by the first app with `audio` as the transient service `panpak-sound.service`
  of the user's systemd (the name keeps it to one; where `$XDG_RUNTIME_DIR` is not the folder of the login, `/run/user/<uid>`, the name has the hash of its path too,
  `panpak-sound-<16 hex>.service`; systemd restarts it after a failure, at most five times a minute, and the runtime makes the service at most once a minute), with
  `PIPEWIRE_CONFIG_NAME` set to its configuration (PipeWire reads that variable before its option `-c`) and the protections of systemd of
  the user's `pipewire-pulse.service`, read from the user's systemd, each at least as strict as in the unit that PipeWire ships (1.0.5 to
  1.6.11): `LockPersonality`, `MemoryDenyWriteExecute`, `NoNewPrivileges`, `RestrictNamespaces`, `SystemCallArchitectures=native` and
  `SystemCallFilter=@system-service`, and the ones of a short list (`RestrictRealtime`, `RestrictSUIDSGID`, `ProtectClock`, the three
  `ProtectKernel*`, `PrivateDevices`, `PrivateNetwork`) that the user's unit sets;
- it behaves as the user's pipewire-pulse: its configuration, written by the runtime at each start in `$XDG_RUNTIME_DIR/panpak-sound/state/`
  (mode 0700, with its pid file), is made of the sections of the configuration of pipewire-pulse that `pw-config` merges, the shipped file
  and the folders `pipewire-pulse.conf.d` of the distribution, of `/etc` and of the user, as pipewire-pulse merges them: the properties of
  the context, of the streams and of the pulse layer with their rules, the quirks of `pulse.rules`, the names of the SPA libraries, and of
  the modules only the six of the shipped file (the native protocol, rt, client-node, adapter, metadata and the pulse layer), the first
  entry of each with its arguments;
- it differs from it only in what keeps its clients apart: one socket, `$XDG_RUNTIME_DIR/panpak-sound/socket/native`, whose clients have
  the access `restricted` (the access of a Flatpak app: WirePlumber gives them read and execute access to the objects of other clients, so
  they see them and can end them, but not change them), no name on the
  bus, and `pulse.allow-module-loading = false`, which pipewire-pulse reads from PipeWire 1.1.81 (an older one ignores it: see the filter
  below). The runtime sets these values where pipewire-pulse applies them last: in `pulse.properties`, in a rule after the
  rules of the configuration whose match holds whatever the configuration sets, and at the end of `vm.overrides` (which a server on a
  virtual machine applies after the rules) in both, so a file of the user cannot change them. A last rule of `pulse.rules` sets the access `restricted` again for every
  client after the properties that the client sends: below PipeWire 1.6.12 pipewire-pulse takes `pipewire.client.access` from them, and
  WirePlumber gives a client the access it names there. `pulse.cmd` and `context.exec` are left out, and so are the modules that the
  configuration adds: the server of the session already runs them, and a second copy would add outputs, inputs or programs that other
  programs see. Nothing is written in the configuration of PipeWire, of the user or of the system;
- when the process that listens on that socket has a libpipewire below 1.1.81, or its version cannot be read, as while the server is still starting, the app MUST NOT reach that
  socket: the view shows instead the folder of a filter, one process of the runtime for each copy of the app, with no rights of its own. The
  commands of the protocol that load and unload a module (51 and 52) MUST NOT reach the server with those numbers: the filter changes them
  into one that the server has nothing to run for (1), so the server answers with an error and the connection goes on. A command that does
  not begin with the type `L` and a number MUST end its connection. Everything else passes unchanged, except descriptors and credentials,
  which are dropped. When the filter does not start or ends, the app has no sound and its page says so (below); it MUST NOT get
  the socket of the server or of the session;
- the view mounts the folder of the socket, read-only, at `$XDG_RUNTIME_DIR/pulse`, so `PULSE_SERVER` and the place where the client
  library looks are the same as before, and with Landlock V9 the app may connect to the sockets in that folder (and do nothing else
  there), so that it finds a server that restarted with a new socket. The folder of the configuration is never in the view;
- the start of an app does not wait for the server. It decides once whether this system has the server of Panpak (the next paragraph); when the server does not answer, a process of
  the runtime starts it: it holds a lock in the folder of the state, so that one works at a time, opens the bus of the user's systemd, runs `pw-config` once for each section, all at
  the same time, for at most ten seconds in all, and waits for the socket for at most five. It asks once more which sound server the session has, and starts nothing when that is PulseAudio, or while there is none. The decision asks the bus only when no sound server runs yet, with half a second for each answer (a limit on each, not on the whole), or when
  there is no `$XDG_RUNTIME_DIR/systemd/private`; an error or no answer there means that the server is expected, and never gives the app the socket of the session. So does a session with no
  sound server while the one of Panpak is being started or tried again: the one of the session is restarting;
- a start that prepares the view before the server answers puts the filter there, with any PipeWire, for the whole life of the copy. The filter holds what the app asks for at most
  0.9 seconds from the first connection that found no server, 64 connections at once, has the server started again, and then closes them; until the server is there it closes
  each new one at once. The count starts again after a connection that reached the server, and after a minute, so a server that stopped is started again by the next one, unless the service was made less than a minute before: then it comes back
  after that minute. Nothing waits
  when the server is known not to come: the last try that ended failed in a way that the next moment does not change (its configuration cannot be made, or its service, made less than a minute before, stopped, and no other is made in that minute), and no other one has begun. This is known for
  a minute. A slow bus, a login that is not complete or a slow computer is not such a failure, and neither is anything that is not known. (Many apps open no window until
  the sound server answers, and take a closed connection as an answer.) A copy without the filter talks to the server itself, and nobody starts it again for it;
- a copy whose last connection was closed this way, or that gave it up while it waited, or whose filter did not start or ended, has a mark in the folder of the state, locked while the copy lives. While it is there, the page of
  the app in the Panpak app says "Sound not available", or, once the server answers, "To hear sound, close the app and open it again.", and `panpak doctor` names the app with the
  reason. There is no notification. While there is such a copy, one process for each runtime folder tries to start the server again, after 2, 5 and 10 seconds and then every 30. When the
  folder of the server itself cannot be made, the app has no sound, and only the standard error says so.

The server of Panpak talks only to the PipeWire daemon of the session, through its socket `pipewire-0` (where the user's systemd starts the
daemon at the first connection, that connection starts it). The runtime knows that the sound of the session is pipewire-pulse by a process
of that name of the user in the runtime's own mount namespace (an app in the view runs in another one, so it cannot pass for it), or, when no PulseAudio runs, by `pipewire-pulse.socket` listening in the user's systemd (pipewire-pulse often waits for its
first client: the runtime asks, and starts nothing). It runs `pipewire` and `pw-config` of the system, found as every program that Panpak
runs outside the sandbox (THREAT-MODEL.md §2.7), never the program of a running process or one found in `PATH`. When the sound server of the session
is PulseAudio, there is no user systemd (no `$XDG_RUNTIME_DIR/systemd/private`, which it makes when it starts, and no bus there or
nobody with the name of systemd on it; with `systemd/private` the server is expected, also at login before systemd is on its bus), `pipewire` is not among the programs of the system, or `pw-config` is not installed (PipeWire before 0.3.70, which only systems with a
glibc older than the one Panpak needs have, or a distribution that ships it in a package of tools, `pipewire-utils` on Fedora), the app gets
the socket of the session, and `panpak doctor` says so. `inspect` explains the row of `audio` for what the app gets there: the socket of the
session or the server of Panpak (`install` shows the rows without their
explanations).
`sockets_allow` is accepted when at least one of Landlock V9 and the view is available. An entry of `sockets_allow` MUST name a socket
itself: the runtime puts an entry in the view and gives it a Landlock rule only when its last part, not followed if it is a link, is a
socket. A folder (which would open every socket under it), a link or a file is left out with a warning, and the app does not get it. In the view the
rule is made at the place where the view mounts the socket, by the same test; a socket inside a folder that the app may write by a grant is not mounted
on its own and gets no rule of its own (the grant gives it).
Links in earlier parts of the path are followed (`/var/run` is a link on most systems), so the rows go by the file name, which is the
socket's own: an entry whose last part is `native`, the name of the PulseAudio socket, is shown with the row of `audio`, once. Only
`audio = true` gets the sound server of Panpak: such an entry alone is the socket of the session, and the row and the list of what the app
cannot do say what that socket allows. An update that goes from `audio = true` to such an entry alone MUST count it as new. An entry `/tmp/.X11-unix/X<number>` is shown with the
row of `x11`, once; an update that goes from it to `x11 = true` or `"fallback"` MUST count that as new, and so MUST one that adds the socket of
another X server. The one exception is an update from `x11 = true`, with no such entry, to one entry alone: it is taken as the server that the app had.

The native socket of PipeWire (`$XDG_RUNTIME_DIR/pipewire-0`) is not part of `audio`: PipeWire takes an app of Panpak for a program of the
host and shows it every node of the session, the cameras and the streams of other apps included (THREAT-MODEL.md, KL-30). An app that needs
it (one that uses libpipewire or JACK directly) names it in `sockets_allow`, as an app of Flatpak names `xdg-run/pipewire-0`. An entry of
`sockets_allow` whose file name starts with `pipewire-` is such a socket (`pipewire-0`, `pipewire-0-manager`, or another name with that
start that `PIPEWIRE_REMOTE` gives; a name without it is a plain local service). `install` and `update` MUST show it as a permission of its own, at the level High risk, with the sentence "It can see
and record every sound and video stream, cameras and shared screens included, without asking." under the name "Session sound and video", once however many such entries there are, and not as a plain local service; an update
that adds it counts it as new.
The runtime reports the active layers (`panpak doctor`, `install`, `update`). Abstract Unix sockets are
not hidden by the view; they are blocked only by the Landlock scope, which `x11 = true` turns off when the system's libxcb, or a copy of
libxcb in the tree, cannot reach the display by its path (§9).
The outer runtime verifies the package; the inner one, which Landlock then restricts, receives the
decisions of the outer one and does not verify the package again (THREAT-MODEL.md §3).

### 9.3 Opening addresses [NORMATIVE for the policy; the mechanism is INFORMATIVE]

An app (or a library in it: Qt `QDesktopServices`, GIO `g_app_info_launch_default_for_uri`, Electron
`shell.openExternal`) opens a link by running `xdg-open`, or by starting the default handler found in
`mimeapps.list`, or by calling the OpenURI portal over D-Bus. In the isolated view (§9.2) the runtime
MUST make these go to one channel, and MUST NOT start a browser inside the sandbox for them:

- The stub is `xdg-open` (also `gnome-open`, `kde-open`, `kde-open5`, `kde-open6`): a link of that name
  in a folder first in `PATH` and in `BROWSER`, and mounted over every `xdg-open` found in the `PATH` of
  the outer runtime outside the home folder, so that a full path is covered too.
- GIO: the private `mimeapps.list` (marker `X-Panpak-Generated`) names a private desktop entry whose
  `Exec` is that `xdg-open`, for `x-scheme-handler/http`, `https`, `mailto` and `text/html`.
- The OpenURI portal is not reachable: the router answers its calls and passes the address here (§9.5).
- The outer runtime keeps running while the app runs. For each start it creates a Unix socket
  `$XDG_RUNTIME_DIR/panpak/<h>/open.<pid>.sock` (§9.2; folder 0700, file 0600; one socket per start, so
  that copies of an app do not depend on each other), mounted in the view as
  `$XDG_RUNTIME_DIR/panpak/open.sock`, and removes it at the end. Sockets of runtimes that are gone are removed.
- The socket is served by a process of its own, the receiver (§9.7, "The resident stub in two pieces"),
  which serves one connection at a time with 2 s of read and write time; the request is
  the line `OPEN <address>` of at most 2056 bytes and the reply is `OK` or `ERR <reason>`.
- Of the addresses, an app MUST NOT have more than 10 opened at once, and then one every 6 seconds (the runtime cannot know whether a person asked for one, and a browser may download what is there
  without a question). The count is one for the app, for all its copies and for both ways of asking (the channel and the portal): it is in the file `opened` of the runtime folder of the app, which
  the view does not have. This is the one rule on how many. At most 10 processes that open an address are alive in each copy, and an address over that is refused in the same way, without using a place; the router keeps at most 32 addresses waiting for each connection, more than the rule lets pass. The app gets an error for the others, and the person is told, at most once every ten minutes in each start. This does not hold for an app without the view, with the whole session bus or with full access.
- The receiver checks the address and the outer runtime (the actor) MUST accept only an address that passes all of
  these, whatever the receiver checked:
  at most 2048 bytes of printable ASCII %x21-7E without `"`, `\`, `<`, `>`, `` ` ``; the scheme
  (compared in lowercase) is `http`, `https` or `mailto`, never `file`; an `http` or `https`
  address has `//` and a host; a `mailto` address has an address part or fields, and the fields (after `?`,
  separated by `&`) are only `to`, `cc`, `bcc`, `subject` and `body`, each once, compared as written
  (a field name is not percent-decoded), with no second `?`, no `#`, no `;`; every `%` is followed by two hex
  digits; `%00` and other control codes are refused, and line breaks (`%0A`, `%0D`) only in `body`.
- It then runs `xdg-open` of the system (THREAT-MODEL.md §2.7, found by the outer runtime at start, never in `PATH`), with the address as the only
  argument, no shell, no input and no output, in its own process group, with the environment of the outer
  runtime and nothing from the app. At most 10 such processes live at once in each copy. The process is detached from the
  runtime and from the app: it leads a session of its own (`setsid`), every descriptor above 2 is closed
  before it starts, its input and output are `/dev/null`, and nobody waits for it in the request (a thread
  reaps it). It lives on when the app and the outer runtime end, so a browser it starts stays open.
  The outer runtime uses little memory while it waits (about 3 MB of resident memory, 3 threads).
- The destination is one function (a `Target`); a later version MAY replace it with the OpenURI portal
  without changing the channel or the rules.

Without the isolated view only a converted app runs (§7.9), with Landlock and the seccomp filter, and nothing intercepts `xdg-open`.

### 9.4 Copies of the same app [NORMATIVE for the policy; the mechanism is INFORMATIVE]

In the isolated view, what copies of one app need to share is in three folders, which no other app in the view sees. `/tmp` is the
folder `/dev/shm/panpak-<uid>-tmp/<id>` of the system's own `/dev/shm` (0700, as the folder above it): the single-instance pipes and sockets
that programs make in `/tmp` by name (LibreOffice, for one) meet there, as they do without the view. It is memory with the size of the
system's `/dev/shm`, as the `/dev/shm` of the app below. When that folder cannot be used (`/dev/shm` is not there, or the folder or the
one above it is not a private folder of the person, for example because another user made it first), each copy has a new tmpfs of its own, and two copies do not meet in `/tmp`, with a size cap (256 MiB: an app that fills it
gets "no space left on device" instead of taking the memory of the machine), never a folder of `$XDG_RUNTIME_DIR`, which is small and
holds the sockets of the session. The other two are `TMPDIR`, a folder on disk (in the view `$XDG_CACHE_HOME/panpak/.tmp/<id>`, outside the cache of the
app, §9.1, mounted at `/var/tmp`, and `TMPDIR` is that path: Chromium makes its single-instance socket in `TMPDIR`, and a Unix socket path holds 107 bytes, so a path below a long home would stop the app. Without bubblewrap there is no view: `TMPDIR` is the folder `tmp` of the cache of the app, `$XDG_CACHE_HOME/panpak/<id>/tmp`, a long path, and an app that makes a socket there fails when the home is over about 60 bytes), for the large and the shared temporary files (the
local sockets and lock files of Qt and Electron use `TMPDIR`), and `/dev/shm`, the folder `/dev/shm/panpak-<uid>/<id>` of the system's own `/dev/shm`
(the runtime folder if that cannot be used: it is not there, or the folder is not ours), instead of the whole `/dev/shm`. It is on the file system of the
system's `/dev/shm`, with its size (Chromium fails with a small one, as in a container with 64 MB), and not in `$XDG_RUNTIME_DIR`, which is small and holds the sockets of the session.
While the app runs the outer stub looks at `/tmp` every two seconds; when less than 2 percent is free it says so once, in the log and in a notification of the desktop, in plain words (with the size of the file system: the cap of the tmpfs, or the system's `/dev/shm`, which other programs use too). Each copy says it for itself: when the system's `/dev/shm` is full, each running copy of each app in the view says it once.
The running copies can change what is in the shared `/tmp`, so the view makes only one mount point in it: the X11 sockets go in a small
tmpfs of each copy at `/tmp/.X11-unix`, mounted at every start before the app runs (empty for an app without X11), so that no copy can put
a link at that name; a view that mounts anything else below
`/tmp` (a socket of `sockets_allow`, a granted folder there, a file opened for writing with `panpak open` there), or at a place that the
host reaches through a link that leads into `/tmp` (walked as in §9.2, "Mount points", outside the home and the runtime folder), keeps a
`/tmp` of its own.
The client opens these folders, checks them and empties them through descriptors, never following a link; what it cannot remove (a tree
deeper than 512 levels, for example) is moved aside as `.left-<pid>-<name>` (`<name>` is the folder: the app id, or `shm` for the
folder in the runtime folder), never used again as a shared folder, and a later start tries again. In the system's
`/dev/shm` `panpak remove` tries again too, and what still cannot be removed stays until a restart; a folder moved aside from the folder of
the large temporary files stays in `$XDG_CACHE_HOME/panpak/.tmp`, which no view shows; a later start, the end of the last copy and `panpak
remove` try again, and a tree deeper than 512 levels stays until the person removes it (`panpak remove` reports it, `PANPAK-E2003`).
After a partial removal, when four such folders are already aside for that folder, the start uses folders of its own, and a copy of an
installed app that was alone keeps the lock of the app exclusive until it ends, so the next copies wait. When the folder in the system's `/dev/shm`
cannot be used, `/tmp` is a tmpfs of the copy with the cap. Without a folder prepared that way,
`/var/tmp` is a tmpfs of the copy with the cap of 256 MiB. What a copy that was killed left in `/tmp` stays in memory until the next start
of the app, `panpak remove`, or a restart of the computer. The programs of the person outside the sandbox, and so an app
without the view (a converted app the person allowed, §7.9), can write the system's `/dev/shm`, so they reach the shared `/tmp` and
`/dev/shm` of the apps in the view at their known paths (THREAT-MODEL.md KL-13). Each runtime holds a shared `flock` on `panpak/<h>/lock` in the runtime folder (§9.2) while it runs. A runtime
that gets the exclusive lock (no copy is alive) first empties the folders without following links, and the last copy to end
empties `/tmp` and `TMPDIR` again, so what an app forgot does not stay in memory or on disk. A runtime that cannot empty them keeps the exclusive
lock until its copy ends, so that no other copy shares folders that were not emptied. Each wait of a start for the shared lock MUST end
after 10 seconds: the start then ends with `PANPAK-E2012`, which says that another copy of the app holds it or that Panpak
is updating, repairing or removing it, and what to do; a start from the desktop is told in a notification, like any start that Panpak stopped. This does not make two copies see each other's System V
IPC objects: that depends on the IPC namespace (§9.2). With `x11 = true` the namespace is shared and,
for example, a Qt single-instance guard works; without it each copy has its own and both start (known limit).

Process ids start again at 1 in every view, so a lock file that stores a process id and was left by a
copy that was killed would look alive to the next copy. A runtime that holds the exclusive lock (no copy is
alive) and the last run of the app did not end normally MUST therefore remove the stale lock files of the app before it
starts it, and MUST NOT remove them while another copy is alive. The runtime makes a mark `userdata/<id>.in-use`
(beside the app folder, so the app cannot see it; on disk, because the runtime folder is gone after a shutdown) at
every start and removes it when the last copy ends normally (exit status 0, or a signal that the runtime passed on);
without the mark at the next start nothing is searched. The search is made at two moments. At the start, as above. And when a copy
ends: the runtime that stays until the app is gone MUST then try to take the exclusive lock, which fails while another copy is alive; if it gets it, it
is the last copy and MUST search for stale lock files in the private folders and remove them *before* it removes the mark, whatever way the app
ended (a Qt application that gets `SIGTERM` or exits with status 0 does not always remove its `QLockFile`, and the next start would take the file for
a live copy). It removes the mark only after a normal end; after any other end the mark stays and the next start searches too. A copy that is not the last one touches
no lock file. The cost is paid at exit (0.4 to 3.7 ms on the 15 test apps), not at start. It recognises them by content, with no list in the manifest: a link
`SingletonLock` to `<host>-<pid>` (Chromium and Electron; the links `SingletonSocket` and `SingletonCookie`
in the same folder go too), a link `lock` to `<ip>:+<pid>` (Firefox), and a regular file of at most 512 bytes
whose name contains `lock` and whose lines are a process id, an application name and a host name (Qt
`QLockFile`, for example `lockfile` or `*.lock`). Only the private folders of the app are searched (`.config`,
`.local/share`, `.local/state` of the private home and the cache folder), to a depth of 3 below each, without entering the usual cache folders
(`Cache`, `Code Cache`, `GPUCache`, `node_modules` and similar). Never `xdg_dirs`, `home_paths` or documents. Links are not followed: a
link is removed itself and never its target, and every step is relative to the descriptor of the folder.
`panpak data unlock <id>` does the same by hand and refuses while a copy is alive; `panpak doctor` points to it
when it finds such files. A lock with a process id in a format not listed here is left alone: that is the
case for `data unlock` to be extended, or for the user to remove the file. Without a usable runtime folder
there is no lock and nothing is removed.

### 9.5 The filtered session bus [NORMATIVE for the policy; the mechanism is INFORMATIVE]

Without a bus the app has no portals (appearance, inhibit), no notifications and no tray icon. The runtime
gives it a filtered bus when all of these hold: the isolated view is used; the manifest does not list the session
bus in `sockets_allow` (then the app has the whole bus and nothing is filtered); a systemd user manager is
reachable on `$XDG_RUNTIME_DIR/bus`; the session bus socket exists; and `xdg-dbus-proxy` 0.1.5 or newer is a program
of the system, found as every program that Panpak runs outside the sandbox (THREAT-MODEL.md §2.7; never from `PATH`, as for bubblewrap).
When one is missing the app is given no bus and `doctor` says which. Without the isolated view the bus is not filtered (§9.2, layer 3): the
app may reach the whole bus by its socket path (THREAT-MODEL.md KL-4, KL-5). For diagnosis, `PANPAK_DBUS_LOG=<absolute file>` in the environment of the outer runtime makes the proxy log what it forwards and filters (the app cannot set it). A failure of the user's systemd or of the proxy
that is not a missing component MUST be printed at the start.

*Identity.* The outer runtime MUST move itself into a new transient scope named
`app-panpak.<id>-<n>.scope` (`StartTransientUnit` on the user bus, property `PIDs`, slice `app.slice`), where `<id>` is
`app.id` with each `-` written `\x2d` and `<n>` is eight lower-case hex digits chosen for this start, even when it was started
from a terminal that has its own scope. The portal reads the scope of the caller and parses the id with
`^app-(?:[[:alnum:]]+\-)?(.+?)(?:\-[[:alnum:]]*)(?:\.scope|\.slice)$`, so it knows the app as `panpak.<id>` if
`panpak.<id>.desktop` exists (§3.1.5); the runtime MUST NOT let the app call `org.freedesktop.host.portal.Registry`.
The id never equals the id of a Flatpak or of the distribution entry of the same upstream app.

*Order.* The portal sees the connection of the proxy, not the app's, so the outer runtime MUST be in a scope that gives the app
its identity before the proxy is started (a proxy outside such a scope makes the app known by the id of the terminal), and
bubblewrap, the app and everything it starts MUST start in the same scope, so that systemd-oomd and the user see one unit for
the whole app. Two cases. If the user unit of the outer runtime (the one `sd_pid_get_user_unit` returns: after `user@<uid>.service`,
the first component of the cgroup that is not a slice) is a **scope** (`.scope`) whose name the portal reads as `panpak.<id>`, no scope is made. A service or a slice never qualifies, even when
the portal of the machine would read it: a portal older than 1.21 may not read services and would see the app under the identity of
the unit's launcher, so the runtime makes its scope as it does from a terminal. The portal
reads a unit name with two expressions, the first for `.scope` and `.slice` (above) and, when it does not match, the second for services,
`^app-(?:[[:alnum:]]+\-)?(.+?)(?:@[[:alnum:]]*|\-autostart)?\.service$` (xdg-desktop-portal, `shared/xdp-app-info-host.c`,
`_xdp_app_info_host_parse_app_id_from_unit_name`, called from `get_app_from_pid`), and unescapes `\xHH` in the id; the runtime applies the
same rules by hand (`panpak-core/src/unitname.rs`) and takes the shortcut only for a scope whose id it reads as exactly `panpak.<id>`. So
the names `app-gnome-panpak.<id>-<n>.scope` (GNOME) and `app-panpak.<id>-<n>.scope` qualify; `app-gnome-panpak.<id>@<n>.service`, a slice,
anything else, or a name the portal would read differently, gets the scope of the paragraph above, with no error. Otherwise the scope above is made and the start
waits for systemd before bubblewrap is started (the proxy is started at once and the view is built while systemd works).
*When the desktop moves the runtime after the start* (GNOME starts its own scope for the process it started, 30-50 ms after the start): the
runtime MUST NOT wait for the desktop before it starts the app, and after its scope is made it MUST accept any unit that the portal reads as
`panpak.<id>`, so that such a move never leaves the app without a bus. How Panpak keeps the app one unit then is in docs/DESKTOP-INTEGRATION.md §6.
The proxy's folder is mounted in the view, `$XDG_RUNTIME_DIR/bus` there is a link into it, and the inner runtime MUST wait
(up to 10 s, before Landlock) until a connection to the proxy's socket succeeds, so an app never connects too early.
If the scope or the proxy fails the outer runtime leaves a file `failed` in the folder, the inner runtime stops waiting, removes
the link and the app gets no bus (`DBUS_SESSION_BUS_ADDRESS=disabled:`), as when there is no layer.

*Proxy.* One `xdg-dbus-proxy` per start, started by the outer runtime in the same scope with a clean environment, filtering
(`--filter`). Its socket is in a private folder (0700) of the runtime folder and is mounted in the view as
`$XDG_RUNTIME_DIR/bus`; `DBUS_SESSION_BUS_ADDRESS` points there. With Landlock V9 the socket has a `ResolveUnix` rule. The proxy ends when the
outer runtime ends (the runtime holds the read end of the pipe given with `--fd`, and the proxy is killed
when the runtime stops waiting for the app). The runtime also sets `GTK_USE_PORTAL=1`, `IBUS_USE_PORTAL=1` (so that the client of IBus
reaches the input method through its portal name on the bus), and
`QT_QPA_PLATFORMTHEME=xdgdesktopportal` unless the manifest sets it in `[launch.env]`.

*Rules.* The portal is reached only through `--call` rules for named interfaces, never `--talk`. The interfaces are in three closed lists.

1. **Open to every app, with no key:** `org.freedesktop.portal.Settings` (and its signal `SettingChanged`), `Inhibit` (and `StateChanged`),
   `Print` and `ScreenCast`, with `Request` (signal `Response`) and `Session` (signal `Closed`) on their own object paths
   (`/org/freedesktop/portal/desktop`, `.../request/*`, `.../session/*`); `OpenURI` and `FileChooser`, which the router serves (below); and
   the two input method names: `org.freedesktop.portal.IBus` (the interfaces `org.freedesktop.IBus.Portal`, `org.freedesktop.IBus.InputContext`
   and `org.freedesktop.IBus.Service` on its own objects) and `org.freedesktop.portal.Fcitx` (`org.fcitx.Fcitx.InputMethod1` and
   `org.fcitx.Fcitx.InputContext1` on its own objects), with `org.freedesktop.DBus.Properties` on the input context objects of those two
   names (the client of IBus sets the type of the content there), and two calls that the clients make when they start, each only on its own
   object: `org.freedesktop.DBus.Peer.Ping` on `/org/freedesktop/IBus` (the IBus client pings the portal before it asks for an input context, and
   gives up if the ping fails) and `org.freedesktop.DBus.Introspectable.Introspect` on the Fcitx input context objects (the Fcitx client for Qt
   reads there which calls the context supports). `Peer.GetMachineId` stays closed. A rule of the proxy on the objects below a path also reaches
   the object of the path itself: `Properties` reaches the main object `/org/freedesktop/IBus` of the IBus portal (which has no properties), and
   the two Fcitx rules reach the node `/org/freedesktop/portal/inputcontext` above the Fcitx contexts, which the router closes. In each interface
   of this list the person chooses in a window of the system (and may let the system remember the choice), or the app gets nothing that belongs to
   another app. The input method portals do not fully bind an input context to the app that made it, so the router does. A connection of the app
   reaches only the input contexts it made, and only on the portal that made them: the router learns them from the answers to its
   `CreateInputContext`, and sends every call on them to the unique name of the portal that answered, whatever name the call was addressed to.
   Every other call to a path below `/org/freedesktop/IBus/`, to `/org/freedesktop/portal/inputcontext` or below it is refused with
   `org.freedesktop.DBus.Error.AccessDenied`. An app outside Panpak is not bound in this way (THREAT-MODEL.md KL-43).
2. **Open with a permission of the manifest:** `Notification` with `notifications`; `Camera` with the category `camera` of `devices`;
   `RemoteDesktop` with `remote_desktop` (§3.1.5).
3. **Closed:** every other interface of the portal (`Location`, `Background`, `Screenshot`, `Secret`, `Account`, `InputCapture`, `Clipboard`
   and the rest), `org.freedesktop.portal.Documents`, `org.freedesktop.secrets`, `org.freedesktop.systemd1`, `Introspectable` (except on the
   input context objects of Fcitx that the app made, list 1; never on their node `/org/freedesktop/portal/inputcontext`), and every other
   interface, method and name.

*Properties.* `org.freedesktop.DBus.Properties.Get` and `GetAll` on the object of the portal are answered only for an interface of list 1 or
2 that is open to this connection at that moment (a permission it has, and the identity rule below); `Set` never (the rules of the proxy
open only `Get` and `GetAll` there). The router decides by the interface named in the call and refuses the others itself: the proxy cannot
select a call by its arguments, so the router is the only layer that does. It MUST refuse, and never pass on, a call to `Properties` of the
portal whose body it cannot read, whose signature is not the one of the method, or whose interface name is empty, and a call to the portal
with no interface field and the member `Get`, `GetAll` or `Set`; while the answer to `Register` has not arrived, such a call waits as the
calls of the identity rule do. The router answers `OpenURI` and
`FileChooser` itself (the private bus, below); their properties never reach the host. Without the properties GTK 4 does not use a portal
outside Flatpak, not even `Settings` for the theme.

The calls and their options pass unchanged: a request to remember a choice (`persist_mode`, `restore_token` of `ScreenCast` and
`RemoteDesktop`) is decided by the portal and the person, as for an app of Flatpak.

No socket of PipeWire is put in the view for `Camera` or `ScreenCast`: the app receives a descriptor from `OpenPipeWireRemote`.

*What is open now:* today the proxy opens `Settings`, `Inhibit`, `Request`, `Session`, `Print`, `ScreenCast`, the two input method names
(`org.freedesktop.portal.IBus`, `org.freedesktop.portal.Fcitx`) and `Properties.Get`/`GetAll` on the portal object, with `notifications`
`Notification`, and with the category `camera` of `devices` `Camera`; the router serves `OpenURI` and `FileChooser` and answers their `version`, and applies the rule *Properties* (deciding by the
interface named in the body), and keeps the input contexts of each connection apart (list 1); `IBUS_USE_PORTAL` is set. Still to come: list 2's `RemoteDesktop` (with `remote_desktop`), with the code of its
permission.

*Stability.* What is open to every app (list 1) MUST NOT be put behind a permission later, and the permission that opens an interface of
list 2 MUST NOT change. An interface of list 3 MAY be opened later, to every app or with a new permission: that is a new runtime policy or a
new critical key (§2.1, §3.1.9). The app may own and talk to its own `app.id` (single instance across copies; since step 13p on its private
bus). `tray` and `gvfs` add the rules of §3.1.5. The rules MUST come from one function that the tests also use (`panpak dbus-rules <package>`
prints them).

*The private bus (step 13p) [NORMATIVE for the policy].* The names of the app (its `app.id` and any name it takes) MUST NOT be on the host bus.
The app has a bus of its own: one router process per app, shared by all copies of that app, started by the first copy and ended after the last one
(1.5 s after the last copy detached; 10 s to wait for a first copy). Each copy has its own `xdg-dbus-proxy` in front of the host bus, as above, whose
listening socket is NOT in the view; the app's socket (`$XDG_RUNTIME_DIR/bus`) is the router's, which reads the headers of the messages (and a body only for
the calls below and the `Properties` calls on the portal object) and passes each one on unchanged, except as below, to the proxy of the copy, or answers
it from the state it keeps:

- `RequestName`, `ReleaseName`, `GetNameOwner`, `NameHasOwner`, `ListQueuedOwners`, `StartServiceByName`, `AddMatch`, `RemoveMatch` for names that are not the host's,
  and `GetNameOwner`, `NameHasOwner` and `StartServiceByName` for `org.freedesktop.portal.Documents` where it serves the file dialog, with the calls of
  `org.freedesktop.portal.FileTransfer` to it, whose body it reads (*Files dropped on the app*, below);
  delivery of calls, replies and signals between the connections of all copies (a second launch finds the first by the app's id);
- the identity: after `Hello` the router calls `org.freedesktop.host.portal.Registry.Register("panpak.<id>", {})` on that connection, as the first call, and
  keeps the reply from the app. A call of the app to that interface MUST be refused (`AccessDenied`). The portal accepts the identity only when
  `panpak.<id>.desktop` exists and can be loaded (portal 1.21 and later). The router reads the answer. When the portal accepts, nothing changes. When it
  refuses the identity (any error other than "the portal does not have the call": `UnknownMethod`, `UnknownInterface`, `UnknownObject`, `ServiceUnknown`,
  `NameHasNoOwner`, which mean a portal that does not have the call and knows the app by its scope), the connection is without identity and the router answers every
  call to an `org.freedesktop.portal.*` interface other than `Settings`, `Inhibit`, `OpenURI`, `FileChooser`, `Request` and `Session` with
  `org.freedesktop.portal.Error.NotAllowed` and does not pass it on (`Notification`, `Print`, `ScreenCast`, `Camera`, `RemoteDesktop` and every portal that is added later; the documents portal, which has
  its own rule, is not part of this; a call with no interface field counts as one of the closed interfaces), and refuses the properties of those interfaces (*Properties*, above). The input method
  names are not `org.freedesktop.portal.*` interfaces and are not part of this rule. From `Hello` until the answer to `Register` has arrived, such a call waits (at most 16 per connection and 1 MiB, none with
  file descriptors; the next is refused) and is decided when the answer comes. The router MUST recognise the answer to `Register` by the number the call had on its way to the host (not by the number of the app, which is put back on other
  replies); a message of the app whose serial is 0x40000001 or more (the range of the router's own messages) MUST end the connection. Calls behind a waiting call, to any
  destination, wait behind it in order; a call with no interface field to any destination other than the bus daemon counts as closed. A refusal is written to the log of the router (`PANPAK_DEBUG`);
- `org.freedesktop.portal.OpenURI` goes to the address-opening channel (§9.3) and the router builds the method return and the `Response` (code 0 when the
  address was opened, 2 when it was refused or could not be opened, with the reason on the channel);
- with `permissions.gvfs`, the proxy of the host bus lets the names `org.gtk.vfs` and `org.gtk.vfs.*` through (`--talk=org.gtk.vfs.*`), and nothing else of GVfs is added; the router forwards the app's calls to them as it does for any host name that the proxy allows;
- with `permissions.mpris`, one alias on the host bus, taken with `DO_NOT_QUEUE`; the rules of the proxy allow `--own` for that one name only;
- the input contexts of the input method portals (list 1): the router notes each `CreateInputContext` of `org.freedesktop.IBus.Portal` and
  `org.fcitx.Fcitx.InputMethod1` and MUST recognise its answer by the number the call had on its way to the host. It keeps the path of the answer, when it
  is where that portal keeps its contexts, with the unique name of the portal that answered. A call to a path below `/org/freedesktop/IBus/`, to
  `/org/freedesktop/portal/inputcontext` or below it MUST be refused (`AccessDenied`) unless the path is a context of that connection or the call is for a
  name or connection of the app. A call on a context of the connection goes to the unique name of the portal that made it, with that name in its
  destination field, and a call on it addressed to another unique name MUST be refused. When the app closes one of its contexts, the router forgets it.
- with `permissions.notifications`, the older notification service (`org.freedesktop.Notifications`): an app reaches only the notifications it made, in any of its
  copies. The router keeps the numbers of the answers to `Notify`, each answer recognised by the number the call had on its way to the host, with the unique name of
  the service that gave them. `CloseNotification` of another number MUST be refused (`AccessDenied`); in a `Notify` with another `replaces_id` the router MUST write 0, so a
  new notification is made; a call to one of the two with arguments of another shape MUST be refused. A call about a notification of the app goes to the unique name of the
  service that gave the number: after the service started again the numbers are of nobody, and the first change of an old notification can fail. The numbers are
  forgotten when the last copy of the app has ended: the next start does not change a notification of the one before.

The router MUST NOT have privileges: no new privileges, no dump, `RLIMIT_NPROC` 0, Landlock with no rule, a seccomp allow list of the calls it needs
(sockets, poll, read, write, memory, exit), limits on messages (16 MiB), names (32 per connection), rules (64), open requests (8), input contexts (256
per connection), notifications (1024, the oldest forgotten) and calls that make one of the two and wait for their answer (64 per connection). It does not open or connect a path: the stub of each copy passes it the
descriptors. The parser of the router is fuzzed (`fuzz_router`).

*Printing.* With `permissions.printing` the stub of the copy also passes the router the listening socket of the print socket of the view (§3.1.5). For each
connection of the app there, the router asks the stub for a connection to cupsd, and the filter of §3.1.5 stands between them; the router connects to nothing
itself. At most 32 print connections are open at once for an app (one more is answered with HTTP 503 and closed); bytes waiting in one direction (1 MiB) stop the reading of the other side until they are written. The
reader of the requests is fuzzed (`fuzz_print`).

*Accessibility.* The runtime asks the host for the address of the accessibility bus (`org.a11y.Bus.GetAddress`) and starts a second proxy for it with
the rules of Flatpak's `flatpak_run_add_a11y_dbus_env`, without `NotifyListenersSync` and `NotifyListenersAsync` (the app registers and is read by the screen reader but
cannot read or command other applications); `AT_SPI_BUS_ADDRESS` points to it. If it cannot be made the variable is removed.

*Rules, since 13p.* The proxy rules no longer include `--own` or `--talk` for the app's own names. They add `--call` for
`org.freedesktop.host.portal.Registry.Register` (for the router only). `org.freedesktop.DBus.Properties` on the portal follows the rule
*Properties* above.

*Documents.* When `$XDG_RUNTIME_DIR/doc/by-app` exists the runtime mounts `$XDG_RUNTIME_DIR/doc/by-app/panpak.<id>` in the
view as `$XDG_RUNTIME_DIR/doc`, from the start, read-write. The Landlock rule for the runtime folder covers
documents added later. The app never reaches the document portal of the host on the bus (the router answers for it and serves only
`RetrieveFiles`, *Files dropped on the app*, below) and never gets another folder of `doc`: the outer runtime grants a file with
`Documents.AddFull` for the app id `panpak.<id>`.

*Files dropped on the app.* A toolkit takes the files of a drag and drop with `RetrieveFiles` of `org.freedesktop.portal.FileTransfer` on the
document portal, with the key that the drop gave it. Where the router serves the file dialog (the folder `by-app` exists), it serves that one
call too, and answers for the document portal on the bus: `NameHasOwner`, `GetNameOwner` (a name of its own, `:panpak.documents`) and
`StartServiceByName` for `org.freedesktop.portal.Documents`, so that a toolkit that checks for the portal finds it. The router MUST refuse every
other call to that interface (`StartTransfer`, `AddFiles`, `StopTransfer`: the app cannot start a drag through the portal), a key that is
not 1 to 64 letters, digits or `_`, a call with descriptors, and more than 4 calls of one connection waiting. It passes the key to the actor
(kind 4, below), which retrieves the files on the host as a host caller and gives each to the app as the file dialog does: a file under a
folder the app can write as its own path, any other as a document of `panpak.<id>` for the session (`AddFull` with `reuse_existing`, without
`persistent`), `read`, and `write` where the user can write the file. The portal does not tell a host caller whether the sender opened the
transfer for writing (GTK does, and Qt from 6.12; Chromium and the apps of KDE Frameworks, such as Dolphin, do not), so a read-only transfer is given as
writable too (THREAT-MODEL.md, KL-7).

The portal gives the path of what the sender opened, as the kernel shows it, with no link in it. The actor MUST open that path with no link
followed at any step, and MUST give nothing of the drag when it finds a link there (one put in place after the sender offered the file). It
MUST decide from the destination, on the object it has opened. For a file or folder that the app does not reach in a folder it can write, it
MUST give nothing of the drag, and SHOULD say why in a notification, when the destination:

- is a place of the system: `/proc`, `/sys`, `/dev`, the runtime folder of the user (`$XDG_RUNTIME_DIR`, and `/run/user/<uid>`), the rest of
  `/run` apart from `/run/media`, or a folder of the user in `/tmp` or `/var/tmp` that holds a socket (read through the descriptor that was
  checked; a folder that cannot be read, or holds more than 4096 entries, counts as one);
- has a name that starts with `.` anywhere in its path (a hidden file or folder, or anything inside one, at any depth, on drives and shares
  too);
- is where programs keep their settings and data, or inside it: `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME`,
  `GNUPGHOME` and `PASSWORD_STORE_DIR` (or their default places), wherever they are, and `~/.var/app`;
- is in a folder of programs that the system runs: a folder of the home on the `PATH` of the session, `~/bin`, `~/.local/bin` or
  `~/Applications`; or is a `.desktop` file directly in the desktop folder (`XDG_DESKTOP_DIR`, also when it names the home folder; when
  `user-dirs.dirs` is there but cannot be read whole, the home folder and every folder directly in it), a launcher that the desktop runs;
- is the home folder or a folder that holds it (both `$HOME` and the home of the password database);
- is one of the main folders as a whole (`DESKTOP`, `DOCUMENTS`, `DOWNLOAD`, `MUSIC`, `PICTURES`, `VIDEOS` of `user-dirs.dirs`, wherever the
  file puts them, or their default names when it does not name them; when the file is there but cannot be read whole, every folder directly in
  the home folder);
- is, as a whole, a folder that holds far more than one task needs: `/tmp`, `/var/tmp`, `/media`, `/media/<user>`, `/mnt`, `/run/media`,
  `/run/media/<user>`, `/etc`, `/usr`, `/opt`, `/snap`, `/boot`, `/srv`, `/var`, `/nix`, `/nix/store`, `/sysroot`, `/ostree`, each also as it
  is resolved (on atomic systems `/mnt`, `/opt` and `/srv` are links into `/var`), or the root of a share;
- is a folder that holds, below its top, a main folder, a folder of programs of the PATH rule above or a folder of program data (a disk with
  the music folder on it, a project with a folder on the `PATH`).

The work folders of File Roller (`.fr-` and six characters, directly in the cache folder, a home folder or `/tmp`, where it puts the files
taken out of an archive to be dragged) pass whatever the rules above say, apart from hidden names inside them.

A tree of shares (GVfs in `$XDG_RUNTIME_DIR/gvfs` or `~/.gvfs`, kio-fuse in `$XDG_RUNTIME_DIR/kio-fuse-*`) counts only when the table of
mounts shows it as a FUSE mount of the user at that folder (for GVfs, of type `fuse.gvfsd-fuse`); the folder itself is not touched. Its files and
folders pass; the tree itself is a place of the system, the root of each share (`<mount>` of GVfs, `<protocol>/<host>` of kio-fuse,
`smb/<host>/<share>` for SMB) is too wide, and hidden names are refused at any depth. A share of this machine is refused with all it
holds, as any user and on any port: the share follows links on the other side without showing them, so its paths do not say where they lead,
and the same files can be dragged from their own folder. It is an sftp share of GVfs, or an sftp, fish or `file` share of kio-fuse, whose
host is `localhost` or a name below `.localhost`, another name of the loopback address (`localhost4`, `localhost6`, each also with its
`localdomain`, `ip6-localhost`, `ip6-loopback`), a name of the machine, a loopback or unspecified address (also as `::ffff:a.b.c.d` and in the short forms of inet_aton, `127.1`), or an address of an interface of the machine, read at the
drag. The names of the machine are compared whole, with no regard to case or to a final dot: the host name, whole and up to its first dot;
that short name in `.local`; when the host name has no dot, that name in each search domain of `/etc/resolv.conf`; and the names that
`/etc/hosts` gives to an address of the machine (one of these two files that is not text, or is over 1 MiB, gives no names). The values of a GVfs mount name are decoded first (`%XX`). An `admin` share is a place of the system. A document of the portal stands for its real file:
the tree of documents counts when the table of mounts shows `$XDG_RUNTIME_DIR/doc` as a FUSE mount of the user of type `fuse.portal`, and a file
on its device is a document only below `doc/<id>/` or `doc/by-app/<app>/<id>/` (the folders of the tree itself are places of the system: the portal
would name for them the folder that holds the file). The actor MUST read the real path from the attribute `user.document-portal.host-path` of the
node (xdg-desktop-portal 1.19 and later), open it with no link followed, refuse it when it is in the tree of documents again, judge it as any
other destination, and give it read only. Without that attribute it MUST give nothing. Without a known home folder, name of the user or runtime
folder it MUST give nothing. A drag that gives nothing for another reason (more than 4096 files, a file deleted, moved or that the user cannot
read meanwhile, a folder with a portal that cannot pass folders, an error or no answer of the portal) SHOULD also be told in a notification;
a key that the portal does not know is not. At most 4096 files per drag; the actor shares 16 descriptors per call, as GTK sends them. The
same key works once when the sender starts the transfer with `autostop` (GTK, Chromium, Qt from 6.12): the first caller that retrieves the
files ends it. KDE Frameworks starts it without, and ends it when the data of the drag or of the clipboard goes away.

The runtime reports the state of this layer in `doctor`.

### 9.6 Listing and removing apps [NORMATIVE for the policy; the mechanism is INFORMATIVE]

`panpak list` shows every app of the store: id, name and version of the installed package, the disk space of
its packages and unpacked trees, the space of its settings, data and cache, and a status (`ok`, `incomplete` with the
missing parts, or `data-only` for an id that has data and no installation). A tree shared with another app is counted
for both. `panpak list --json` is for a front end (docs/JSON.md): it has no sizes, which `panpak sizes --json <app-id>`
gives for one app.

`panpak remove [--purge-data] [--yes] <app-id>` removes an installed app. The runtime MUST:

1. refuse while a copy of the app is alive (the lock of §9.4 is held), with `PANPAK-E2002` and no option to force it.
   It holds the exclusive lock until it ends. A start of an installed app MUST take the shared lock before it opens
   anything of `apps/<id>` (waiting at most 10 seconds, then `PANPAK-E2012`, §9.4) and, once it has it, check that the app is still installed; if not it ends with `PANPAK-E2004`;
2. remove the launcher, the desktop entries `panpak.<id>.desktop` and `<id>.desktop` only when they carry the
   marker of §3.1.5 for this app, and the icon files `panpak.<id>.png` of the app (regular files only), and leave anything else (a file of the user, a link) alone and say so; then refresh the
   desktop database;
3. move `apps/<id>` into `removing/<id>.<n>/app` with one rename, after writing a journal (`panpak-removal 1`, the
   app id, the package file names of the app, the tree roots it used and, when its data go too, the lines `data <space>` and `owner <key>`) beside it. From the rename on, an interrupted
   removal is finished by the next `panpak` command that uses the store, from the journal alone, the data included: by the rules of step 6, and not when the app was installed again or a package file used them meanwhile (an install, and the start of a package file, put a file `used` in the folder of the removal, under the lock of the app or of its copies), nor when the owner that §6.11 keeps is not the one of the journal. When something holds the app or the data a later command does it. Of an app that is installed again a client MUST NOT delete the packages that the journal names. A journal is checked
   name by name before anything is deleted: package names are plain file names ending in `.panpak`, roots are 64
   lower-case hex digits;
4. delete the packages of the app (those whose manifest has the id) and the trees and farms of its roots, except the
   roots that a package left in the store still uses;
5. delete the shared `/dev/shm` of the app, its shared `/tmp` (`/dev/shm/panpak-<uid>-tmp/<id>`), the folder for large temporary files (`$XDG_CACHE_HOME/panpak/.tmp/<id>`, §9.4), what was moved aside for them (`.left-<pid>-<id>`, §9.4; a tree deeper than 512 levels is reported, and stays until a restart in `/dev/shm`) and the mark "in use";
6. write the key and the floor of the app beside its data before step 3 (§6.11), and keep the settings, data and cache unless `--purge-data` is given, and print where they are and what they weigh. With
   `--purge-data` it MUST ask for a yes (or take `--yes`) before any removal. A data or cache folder that is a link or
   a file is not followed and not removed: the exit status is `PANPAK-E2003` and the message names it.
   **The files that look like documents MUST stay where they are**, with the folders that lead to them and the note on whose the data are (§6.11): the private home is seen by the app at the path of the real one, so a person can have saved there what they believe to be in their home.
   Such a file is a regular file that is not empty, in the private home, with no part of its path below it that begins with a dot. It is never known by its name or by the app. Links are removed and not followed. That some of them stayed is said after, with a way to them; how many MAY be said too, and a count that gives up says no number.
   What stays does not depend on it. `panpak data clear` deletes them too, and says so first;

*Menu action.* The desktop entry of an app has the action `Uninstall` (`Actions=Uninstall;` and a group
`[Desktop Action Uninstall]`, with at least the names in English and Italian) whose `Exec` is `<store>/bin/panpak remove --ask <id>` (the stable copy of §6, never the path of the `panpak` that
happened to run `install`). If that file does not exist when the entry is written, the entry has no action.
`panpak remove --ask <id>` asks in a dialog (`zenity` or `kdialog`, from fixed folders, never from `PATH`) with the name of the
app, what is removed, that the settings and data are kept (with their size) and that a new install finds them; no command and no folder path (they are in the output of `panpak remove`); the texts are in the language of the system
(`po/<language>.po`, §3.1.4 of the translations). Only a yes starts the removal, which never deletes data. A `remove` that finds itself in the scope `app-*panpak.<id>-*.scope` of the app (the scope that the shell makes for the
action) first moves into a scope of its own, because the document portal takes the caller of such a scope for the app and refuses it to revoke the app's documents. It ends with a notification (`notify-send` or `gdbus`, if present). Without a window tool the question is a notification with two buttons (§6.10) that waits 5 minutes and is then withdrawn; with no answer nothing is removed. With neither it removes nothing, explains the
terminal command by notification and ends with `PANPAK-E5004`. `--ask` takes no other option.

The runtime and the shared blobs and chunks stay. Every step below the store, the data, the cache and the runtime
folder uses descriptors of folders and `O_NOFOLLOW`; a link met inside is removed itself and its target is never
entered; a walk does not cross to another file system and stops at 512 levels, leaving the rest and saying so.
`panpak remove` of an id that was half removed by hand (no launcher, no entry, no package) finishes the work without
error; an id with nothing at all is `PANPAK-E2004` ("not installed: nothing to remove"), and so is an id with only data left when
`--purge-data` is not given (the message names the data and the command that deletes it). A removal that succeeds prints
`removed <id> <version>: freed <size>`, where the size is the packages, the trees that no other app's package uses and, with
`--purge-data`, the data and cache but for the documents that stay; the shared blobs are not counted. It then lists what went (launcher, entry, icons, store
folder), what was kept and where the data is. Not done yet (step 8): the removal of unused entries of the resolution cache and of blobs and chunks that no tree
uses (garbage collection of the store). `panpak remove` takes back the documents that the document portal of the desktop gave the app, and
what the permission store remembers that it may do, from every table that names it, also when the data stay (§6.11; THREAT-MODEL.md, "Removal"): an app that is installed again asks again. When the
store cannot forget it, or it is not known which data are of the app, the app is removed all the same, what is left stays, and the output says so.

### 9.7 The resident stub in two pieces [NORMATIVE for the policy and the frames; the mechanism is INFORMATIVE]

The outer runtime is the one part of a start that stays alive and can run programs as the user, and it
used to read the bytes of the app itself. It is now two pieces:

- The **receiver** is a process of its own: the stub executed again with `--panpak-receiver`, with the
  listening socket on descriptor 3 and a socket to the actor on descriptor 4 and nothing else (every other
  descriptor is closed at the `exec`). Before it reads anything it MUST: set `PR_SET_DUMPABLE` to 0 and the
  parent-death signal to `SIGKILL`; set `RLIMIT_NOFILE` to 32, `RLIMIT_AS` to 128 MiB, `RLIMIT_CPU` to 600 s,
  `RLIMIT_CORE` and `RLIMIT_NPROC` to 0; apply a Landlock ruleset that handles every file system right, every
  network right and every scope the kernel has, with **no rule** (no path, no port); check that a file cannot be
  opened, a folder cannot be listed and (V4 and later) a TCP connection is refused; set `no_new_privs`; install a
  seccomp **allow list** (`accept4`, `poll`, `recvfrom`, `sendto`, `close`, `setsockopt`, `clock_gettime`,
  `mmap`, `munmap`, `mremap`, `brk`, `madvise`, `rt_sigprocmask`, `read`, `write`, `exit`, `exit_group`) under
  which any other call, any other architecture and x32 end the process. If any of this fails the receiver ends and the
  channel is off. It ends when the actor closes its side. It reads the request line, applies the shape check and the address check
  of §9.3, and passes a valid address on as a frame.
- The **actor** is the outer runtime. It reads frames from the receiver, checks each one again as if the
  receiver could not be trusted (the address check, and how many may be opened, §9.3), and acts. It never sees the app's bytes.
  A frame that is not a frame (bad magic or version, a length over the limit) ends the conversation.

A request frame is `"PKRQ"`, a version byte (1), a kind byte, a 16-bit length in big-endian order (at most 4096, 32772 for kind 2) and
that many bytes. Kind 1 is "open an address" (the payload is the address). Kind 2 is "show a file dialog": the payload is a token of
the router (4 bytes) and the call of the app (`OpenFile`, `SaveFile` or `SaveFiles` of `org.freedesktop.portal.FileChooser`) as a D-Bus message of at
most 32 KiB; the actor parses it again and keeps only the options it knows, each within the limit of its kind (docs/FILE-CHOOSER.md §3). For a larger call the payload has, after the token, the words `the call of the app is too large`, and the actor refuses it. Kind 3 (browser for a sign-in) is reserved and
answered `unsupported` until it is defined; every kind other than 1, 2 and 4 is `unsupported`, and so is a kind 2 or 4 whose payload has no token. A response frame
is `"PKRS"`, the version, a status byte (0 done, 1 refused, 2 failed, 3 unsupported, 4 file dialog), a 16-bit length (at most 256, and at most
60000 for status 4) and printable ASCII text. Kind 4 is "the files of a drag": the payload is a token of the router and the key of the transfer;
the answer is the one of a file dialog. An answer of either kind comes in several frames when the files do not fit one: each frame but the last has the code 3 and a part of
the addresses (at most 64), the last has the code 0 and what else is in the answer, and the router answers the app only after it, with at most 4096 files. The actor serves one drag of a copy at a
time and at most 20 a minute, apart from the file dialogs. The actor answers each request of kind 1 with one response, in order. The answer to a file dialog is
status 4, sent when the user has chosen (so out of order), and its text is `<token> <code> [<hex>]`: the token of the request, the code of the
`Response` (0 done, 1 the user closed the dialog, 2 anything else; the router tells the app 1 with `uris` = an empty list for every code but 0) and, for code 0 and code 3, the `a{sv}` of the answer in D-Bus encoding as hexadecimal
digits (the document addresses, and `choices` and `current_filter` when the portal gave them). The router checks the dictionary again. No frame carries a descriptor.

### 9.8 System calls (seccomp) [NORMATIVE for the policy; the program is INFORMATIVE]

The inner runtime (and the runtime itself without the view) MUST install a seccomp filter in the last step before it
executes the app, after Landlock, with `no_new_privs` set, on all threads. Nothing runs between the filter and the `exec`.
The filter is a deny list: every system call passes except the ones below, which return an error number; the app is not killed.

- A call with an architecture other than the native one (the 32-bit ABIs) returns `EPERM`, and on x86-64 so does a number
  with the x32 bit (`0x40000000`).
- `clone`, `unshare` and `clone3`: a user namespace, or any other new namespace, cannot be created (for an app with `inner_sandbox`, except
  the shapes of §9.10). `clone` and `unshare`
  return `EPERM` when the flags ask for one, except the shapes of §9.10 for an app with `inner_sandbox`. `clone3` returns `ENOSYS` without condition (its flags are in memory that a
  filter cannot read); glibc and musl fall back to `clone` only on `ENOSYS`, so threads and `fork` keep working.
- `ENOSYS` is also the answer for `io_uring` and for the new mount API (its eight calls: `fsopen`, `fsconfig`, `fsmount`, `fspick`,
  `move_mount`, `open_tree`, `open_tree_attr` and `mount_setattr`), so that a program that probes for them goes on
  without them.
- `ioctl` returns `EPERM` for `TIOCSTI` and `TIOCLINUX` (input injection into a terminal); `personality` returns `EPERM`
  unless the value is 0, 8, `0x20000`, `0x20008` or `0xffffffff` (the query).
- `socket` and `socketpair` return `EAFNOSUPPORT` unless the family (the first argument, as the kernel reads it, an int) is `AF_UNIX`, `AF_INET`, `AF_INET6` or
  `AF_NETLINK`, and for `AF_NETLINK` the protocol (the third argument, an int) must be `NETLINK_ROUTE` (the list of interfaces and routes that `getifaddrs` reads), or `NETLINK_KOBJECT_UEVENT` with any category of `permissions.devices`; otherwise `EPROTONOSUPPORT`. With `inner_sandbox`, the types `SOCK_RAW` and `SOCK_PACKET` of `AF_INET` and `AF_INET6` return `EPERM` (§9.10). The other families (vsock, alg, bluetooth, packet, key, xdp, nfc, tipc, rds, can, ...) are a large kernel surface that no app of the desktop needs, and
  a program that probes for one is told that it is not supported. This, and the shapes of §9.10 for an app with `inner_sandbox`, are the places where the filter is a list of what passes and not of what is refused.
- Calls that are left open on purpose: `seccomp` (Chromium and Firefox add their own filters), `landlock_*`,
  `memfd_create`, `modify_ldt` (Wine).

| Call | Returns | Why |
|---|---|---|
| `io_uring_setup` | ENOSYS | io_uring: a large, fast-changing kernel surface that bypasses the other filters of file and network calls |
| `io_uring_enter` | ENOSYS | io_uring |
| `io_uring_register` | ENOSYS | io_uring |
| `bpf` | EPERM | loads programs into the kernel |
| `userfaultfd` | EPERM | lets an attacker stop the kernel in the middle of a copy; a tool of race exploits |
| `perf_event_open` | EPERM | a large surface and a source of side-channel data |
| `keyctl` | EPERM | the kernel key ring is shared by processes of the user, outside the file system |
| `add_key` | EPERM | kernel key ring |
| `request_key` | EPERM | kernel key ring |
| `ptrace` | EPERM | reads and writes the memory of other processes of the user |
| `process_vm_readv` | EPERM | reads the memory of another process |
| `process_vm_writev` | EPERM | writes the memory of another process |
| `pidfd_getfd` | EPERM | takes a file descriptor out of another process |
| `kcmp` | EPERM | compares the descriptors of other processes (an information leak between processes) |
| `kexec_load` | EPERM | replaces the kernel |
| `kexec_file_load` | EPERM | replaces the kernel |
| `init_module` | EPERM | loads kernel code |
| `finit_module` | EPERM | loads kernel code |
| `delete_module` | EPERM | unloads kernel code |
| `syslog` | EPERM | reads the kernel log (addresses and hardware data) |
| `acct` | EPERM | process accounting writes a file as root |
| `swapon` | EPERM | machine-wide |
| `swapoff` | EPERM | machine-wide |
| `reboot` | EPERM | machine-wide |
| `mount` | EPERM | the view of the app is fixed before it starts |
| `umount2` | EPERM | mounts |
| `pivot_root` | EPERM | mounts |
| `chroot` | EPERM (allowed with `inner_sandbox`, §9.10) | a way to leave the paths that the view sets |
| `fsopen` | ENOSYS | new mount API |
| `fsconfig` | ENOSYS | new mount API |
| `fsmount` | ENOSYS | new mount API |
| `fspick` | ENOSYS | new mount API |
| `move_mount` | ENOSYS | new mount API |
| `open_tree` | ENOSYS | new mount API (also clones a mount tree) |
| `mount_setattr` | ENOSYS | new mount API |
| `open_tree_attr` | ENOSYS | new mount API (`open_tree` that also sets the attributes of the copy, Linux 6.15) |
| `setns` | EPERM | enters the namespaces of another process |
| `unshare` | EPERM when a new namespace is asked (the shapes of §9.10 pass with `inner_sandbox`) | a new user namespace gives a program the capabilities of its own that open the rest of the kernel |
| `clone` | EPERM when a new namespace is asked (the shapes of §9.10 pass with `inner_sandbox`) | the same, through clone |
| `clone3` | ENOSYS | its flags are in memory that a filter cannot read; ENOSYS makes the C library use clone, which is filtered |
| `open_by_handle_at` | EPERM | opens a file by a handle, outside every path rule |
| `ioctl` | EPERM for `TIOCSTI`, `TIOCLINUX` | TIOCSTI and TIOCLINUX put keystrokes into the terminal of the user |
| `socket` | EAFNOSUPPORT unless the family is local, IPv4, IPv6 or netlink (EPROTONOSUPPORT unless NETLINK_ROUTE, or NETLINK_KOBJECT_UEVENT with `permissions.devices`); with `inner_sandbox`, EPERM for `SOCK_RAW` and `SOCK_PACKET` of IPv4 and IPv6 (§9.10) | only the families that programs use: local, IPv4, IPv6, netlink; the others are kernel surface that nothing of the desktop needs |
| `socketpair` | EAFNOSUPPORT unless the family is local, IPv4, IPv6 or netlink | the same family list |
| `setsockopt` | EPERM for the netfilter options of §9.10, only with `inner_sandbox` | the app owns a network namespace of its own, whose firewall it could change |
| `personality` | EPERM unless the value is a plain Linux one | READ_IMPLIES_EXEC, no randomisation, page zero: they weaken the memory protections |
| `iopl` | EPERM | direct access to the hardware ports |
| `ioperm` | EPERM | direct access to the hardware ports |
| `uselib` | EPERM | obsolete: loads a library by a path, outside the loader |
| `ustat` | EPERM | obsolete |
| `sysfs` | EPERM | obsolete |
| `_sysctl` | EPERM | obsolete and removed from the kernel |
| `nfsservctl` | EPERM | obsolete and removed from the kernel |

Without kernel support for seccomp filters, or on an architecture the filter does not cover, the start MUST fail
(`PANPAK-E3002`). A runtime MUST NOT offer a way to turn the filter off.

### 9.9 System caches and the Wayland socket [NORMATIVE for the policy; the mechanism is INFORMATIVE]

- `/var/cache/fontconfig`, if the host has it, is mounted read-only into the view and readable by Landlock. The view
  has an empty `/var`, and without the system font cache the first start of an app (whose private cache is empty)
  scans every font file.
- **Wayland security context.** If the app has a Wayland display (`WAYLAND_DISPLAY`) and the compositor offers
  `wp_security_context_manager_v1`, the outer runtime MUST register a context before the view is made: it binds a Unix socket
  `$XDG_RUNTIME_DIR/panpak/<h>/wayland-<pid>` (§9.2; the folder is 0700, the file 0600; a file left there under that name goes first) and listens on it, makes a
  pipe, and sends `create_listener` with the socket and the read end of the pipe, `set_sandbox_engine("io.github.panpak")`,
  `set_app_id("panpak.<id>")`, `set_instance_id("<pid>-<nanoseconds>")` and `commit`, then waits for a round trip to learn of a
  protocol error. The new socket is mounted in the view at the path of the compositor's own socket, which is not mounted.
  The write end of the pipe is held by the outer runtime, which stays until the app ends; the socket file is removed then.
  Everything read from the compositor has a limit: 4096 bytes a message, 256 KiB in total, 1 s for the whole exchange.
- If the compositor does not offer the protocol (GNOME's Mutter does not, in the versions checked), the app gets the
  compositor's own socket as before, and `panpak doctor` says so. If it offers the protocol and the exchange fails,
  the app gets the normal socket and the runtime prints a warning.
- The audio permission gives the PulseAudio socket of the session. The server treats playing and recording as the same client, so an app
  with `audio = true` can record from the microphone and capture what other apps are playing (the monitors of the outputs). `install` says so.
  The native socket of PipeWire is a permission of its own (§9.2). The PulseAudio protocol also lets a client load modules into the sound
  server, outside the sandbox: the server of Panpak keeps the apps from it (§9.2); the one of the session needs a setting on the host
  (THREAT-MODEL.md KL-30, CVE-2026-5674).

### 9.10 Apps with their own sandbox [NORMATIVE for the policy; the program is INFORMATIVE]

In the code the values of `permissions.inner_sandbox` (§3.1.13) are *profiles*: each one names its shapes, its right on `/proc`, the
namespaces of its test child and the processes that the verification checks, and the mechanism is the same for all of them, so a new value
is a new profile. The decision, its measures
and its costs are in `docs/decisions/0010-chromium-keeps-its-own-sandbox-in-the-view.md`.

*The view first.* An app with `inner_sandbox` MUST NOT start without the isolated view (§9.2), except a converted app that goes on without its own sandbox (*Converted apps that go on without it*, below): without it the permission opens nothing, and
the filter and the Landlock rules would be those of every app. It also does not start where the view cannot give the app's sandbox what it
needs: on Ubuntu 24.04 and later (the restriction of unprivileged user namespaces by AppArmor, `kernel.apparmor_restrict_unprivileged_userns
= 1`) without the sandbox helper and its profiles (below). There the user namespace is made, but the capabilities in it are refused. In both
cases the cause is a permission of the system, and the person is told as for a package that needs the view (§7.4): `PANPAK-E2009` at the
start, and a dialog that asks for the permission of the system (below, *Ubuntu*). The runtime finds the cause before the app starts: the view
is missing, or a test child in the view cannot make a user namespace and, in it, the kinds of namespace that the sandbox of the app makes
there (for `"chromium"` a PID and a network namespace; the second step needs the capabilities that the child has in its own user namespace,
which a security module can take away after letting the namespace be made: under the AppArmor restriction of Ubuntu the namespace is made,
and then `setgroups` (EACCES), `uid_map`, `gid_map` and `chroot` (EPERM) are refused, and so is `clone` with
`CLONE_NEWUSER|CLONE_NEWPID|CLONE_NEWNET` (EPERM; measured on 24.04 and 26.04, decision 0010)).

*Converted apps that go on without it.* An app whose `inner_sandbox_else` is `"as-it-is"` or `"no-sandbox"` (§3.1.13) is not refused and not asked in these cases, since the
original file starts there: without the view, without the sandbox helper that Ubuntu needs, or when the test child fails, the runtime takes the permission out for that start (no shape, no
right on `/proc`), and with `"no-sandbox"` adds that argument before those of the person. The verification below does not close it. Where the sandbox can come on, the runtime does not pass
`QTWEBENGINE_DISABLE_SANDBOX`, from the session or from the recorded environment of the start script (§7.5), to a converted app with `inner_sandbox_else`; a script that runs again at that start may still set it.

*The view of such an app* MUST keep `/proc/sys` read-only (a read-only bind mount over the `/proc` of the view, as the view of every app has today): the rights on `/proc` below do
not reach the settings of the kernel.

*Shapes of `"chromium"`.* With the view, and only for that app, the filter of §9.8 lets these through, and nothing more:

| Shape | Who makes it in Chromium |
|---|---|
| `clone` whose `CLONE_NEW*` bits are none (as for every app) | the browser, the zygote, the helpers |
| `clone` with exactly `CLONE_NEWUSER` | the test before the sandbox (`CanCreateProcessInNewUserNS`) |
| `clone` with exactly `CLONE_NEWUSER\|CLONE_NEWPID\|CLONE_NEWNET` | the browser, to start the zygote |
| `clone` with exactly `CLONE_NEWPID` | the zygote, one PID namespace for each child |
| `unshare` with exactly `CLONE_NEWUSER`, or with no namespace bit (as for every app) | the engaging of the sandbox (`MoveToNewUserNS`) |
| `chroot` | the short-lived child that does `ChrootToSafeEmptyDir` |
| Landlock: `WriteFile` and `Truncate` on the whole `/proc` of the view (never the right to make files) | the maps of the user namespaces (`uid_map`, `gid_map`, `setgroups`) and `oom_score_adj` of the children |

The filter reads the low 32 bits of the flags, as the kernel does. Everything else stays refused: `mount`, `pivot_root`, `setns`,
`CLONE_NEWNS`, `CLONE_NEWCGROUP`, `CLONE_NEWIPC`, `CLONE_NEWUTS`, `CLONE_NEWTIME`, every other combination of the bits (`CLONE_NEWUSER|CLONE_NEWNET`
without `CLONE_NEWPID`, for example), and `clone3` with `ENOSYS`. Because the app owns a network namespace of its own, the filter of such an
app also refuses what it allows to the others: raw IPv4 and IPv6 sockets (`SOCK_RAW`), the packet sockets that the kernel makes from
`AF_INET` with the type `SOCK_PACKET` (they would open the packet family that §9.8 refuses), and the administration options of netfilter at
`setsockopt` (level IP: 64, 65, 96, 97, 128, 129, and 1152 to 1167, the options of IPVS; level IPv6: 64, 65). The type of a socket is compared after the flags `SOCK_NONBLOCK` and
`SOCK_CLOEXEC` are taken away, so that `SOCK_RAW|SOCK_CLOEXEC` is refused too. Chromium's sandbox needs none of these. Each shape and each refused neighbour has a test of the filter: the
shape passes with the permission and is refused without it.

*`chroot`.* Its argument is a pointer, so the filter cannot bound its path. The code of Panpak on the host MUST NOT trust `/proc/<pid>/root`
of a process of the app: no decision about security is taken from it, and no file is opened for reading or writing through it, nor through
a path resolved under it.

*Verification.* Whether the sandbox is on is read by Panpak from `/proc` (the seccomp filters and `NSpid` that the kernel reports in
`/proc/<pid>/status`, the place of each process in the tree, and its arguments), never from a message of the app. With `"chromium"` the
protection is **on** when at least one renderer is seen before the time runs out, and every renderer is in a PID namespace below the
browser's and has at least one seccomp filter more than the browser. The
code says which processes it takes as renderers and why; a process that it cannot place counts against "on". When the check cannot read the
state, runs out of time, or finds a case it cannot place, the protection is **not on** (fail closed): the app is closed and the window below is shown; it never starts as "on".
The time is 20 seconds from the start of the view; a process that cannot be placed counts as "not on" when it stays so for one second
(a child between its `clone` and its `exec` still has the arguments of its parent), or when the time runs out; a state that cannot be read
is "not on" at once. The check reads the processes every 100 ms, from the outer stub, which stays next to
`bwrap` for such an app, and closes the app by ending the view. With `"chromium"`, a renderer is a process with the argument `--type=renderer` (the arguments are
split at NUL; a `cmdline` with no NUL but the last and with whitespace in it is also split at the whitespace, since Chromium rewrites the
arguments of its children into one string); below
the browser's PID namespace only renderers, zygotes (`--type=zygote`) and the utility processes with their own
sandbox (`--type=utility`, started by the zygote; each MUST have a seccomp filter more than the browser, as a renderer) are placed, and the browser is placed by the structure of the
view, not by what it writes: process 2 of the view, the child of the init of `bwrap`, with a seccomp filter more than that init (a process
that leaves its parent goes to the init and is never taken for the browser). The app turned its own sandbox off when the browser or a renderer has `--no-sandbox` (or `-no-sandbox`, alone or with `=value`); in a browser whose `cmdline` was split at the
whitespace the parts may come from the person's arguments (a file name with spaces), so there only a renderer counts. Such an app is left open, except one with `inner_sandbox_else = "ask"`, for which
it counts as "not on". `inspect` reads the same
state from the running copies of the app; nothing is saved. A copy is the first process of a view, placed as above (for a converted app that has a process of Panpak above it, §7.9, that process), whose init has, in the environment that
the stub gave `bwrap`, the id of the app (`PANPAK_APP_ID`): the environment of the browser is not read, since Chromium rewrites its area
for its process title. A copy with full access (§3.1.14) has no view: it is a process outside any view whose program is a file of the installed version, without `--type=` and with a child that has it; of the processes below it only
those that the engine started count, through parents with `--type=`, so that a browser started from the shell of a terminal does not. It shows one line, and for some states a detail under it:

| State | Line | Detail |
|---|---|---|
| on | "Web page protection: on" | none |
| some pages have the whole sandbox, or all have a part of it (a filter and no namespace of their own) | "Web page protection: only in part" | "Some pages of the app have only a part of it, or do not have it." |
| no page has it: the system does not let it come on, or the app does not say why | "Web page protection: not on" | "Its web pages have only Panpak's protection." |
| the app turned its own sandbox off | "Web page protection: off, turned off by the app" | "The app turned its own sandbox off: its web pages have only Panpak's protection." |
| no page has it, in a copy with full access | "Web page protection: not on" | "The app has full access to the computer: its web pages have no protection." |
| the app turned it off, in a copy with full access | "Web page protection: off, turned off by the app" | "The app turned its own sandbox off, and it has full access to the computer: its web pages have no protection." |
| a copy with full access could not be read | "Web page protection: cannot be read for a copy of the app that is open" | none |
| the person chose "Start without protection" | "Web page protection: off, turned off by you" | "You started it without its own sandbox. The question comes back at the next start." |
| the system permission is missing (Ubuntu, below), and no copy is open or none has it | "Web page protection: off on this computer" | "It needs a system permission: panpak doctor explains how to give it." |
| no copy of the app is open | "Web page protection: cannot be checked while the app is closed. Open the app and run this command again." | none |

For an installed app without `inner_sandbox` that a conversion of today would give it (§7.9, "The app's own sandbox"), `inspect` also says: "Converted with an earlier Panpak. Convert it again to have
web page protection, if the app uses it. Your data stays; permissions that you chose yourself must be given again." It looks at the installed files with the rule of `convert`, so it says the same of a
conversion whose file of permissions left `inner_sandbox` out. The category `WebBrowser` is not in the package: an Electron app that is a browser only by it, with no sign, has no such line.

For this the pages are the renderers and the content processes of Firefox (`-contentproc`, with `tab` as the last argument). A page has the whole sandbox when it is in a PID
namespace below the first process of the view and has a seccomp filter more than it. An app without `inner_sandbox` has these lines too, but only while it is open and one of its processes says something of them.
With several copies open, each state found has its line; a copy with no page yet adds no line, nor does an app whose page processes keep the arguments of the process they come from (VSCodium, Wave: `--type=zygote`). `panpak doctor` says whether the protection can be on here: "Web page
protection for apps that have their own sandbox: available", or "not available" with the cause (no isolated view; where AppArmor restricts
user namespaces, the sandbox helper is not installed, its profiles are not loaded, or this account cannot use it, with the `setfacl` command
that allows it; or the system does not allow a user namespace in the view, found by the test child in a view of its own). Wherever the
folder of the sandbox helper is there, a second line lists the accounts that may run it: "Sandbox helper, accounts that can use it: root,
..." (below).

*What the verification is, and is not.* The rights of the profile come from the signed key and from the row that the person accepted at
install; the verification does not take them away from an app that runs. It finds an app whose own sandbox did not come on (the system
stopped it, a flag of its authors or of the person turned part of it off) and closes it before its pages run without that protection. It is no
boundary against a hostile package: the arguments are written by the processes themselves, a process can add seccomp filters to itself, and
the shapes let it make PID namespaces, so such a package can make the check say "on", or "off" with one argument. It is one check at the
start, not a watch over the whole run. What `inspect` shows is read the same way, from the processes of the app, and is as much the app's own.

*When the sandbox does not come on.* If the view and the system permission are there but the sandbox of the app does not come on, the app
does not start: a window says "Web page protection for {name} is not active. To turn it on, Panpak needs an update.", with the buttons
"Cancel" (the default) and "Start without protection". The second one is valid for that start only: the app is started again with
`--no-sandbox` and with the filter and the Landlock rules of an app without `inner_sandbox` (no shape, no right to write `/proc`; the view
stays whole and the app gets nothing more). The terminal says "{name} started without its web page protection, for this start only."; when no window
could be shown, "Panpak closed {name}: it could not turn on web page protection." The choice is not
remembered: the window comes back at every start while the sandbox does not come on. An app that turns its own sandbox off (its authors set
`sandbox: false` or `--no-sandbox`) starts with no question, and its shapes are then open for nothing; a converted browser (`"ask"`) is closed and asked as here.

*Ubuntu.* The way is the same code as on every system, with one program in front of bubblewrap. Panpak's system package installs the
sandbox helper, `/usr/libexec/panpak/sandbox-helper` (the program `panpak-sandbox-helper` of the build), and the AppArmor profiles of
`/etc/apparmor.d/panpak-sandbox-helper` (the file `data/apparmor/panpak-sandbox-helper` of the sources, the text of decision 0010):
`panpak-sandbox-helper` (the sandbox helper), `panpak-bwrap` (bubblewrap started by it) and `panpak-inner` (every program that bubblewrap
starts: the stub, the app; only the capabilities `sys_admin` and `sys_chroot`, no mount rule, `sys_ptrace` refused). Every rule that
changes the profile at `exec` names the whole label, so that a profile that the system attaches to a path never joins it. The sandbox
helper sets `no_new_privs`, installs a seccomp filter, checks `/usr/bin/bwrap` (a path fixed in the program) as Panpak checks every program
of the system that it runs (THREAT-MODEL.md §2.7), and executes it with its own arguments and environment; it fails when the file does not
pass. Its filter returns `ENOSYS` for the eight calls of the new mount API (§9.8) and for the same numbers with the x32 bit, `EPERM`
for a call of another architecture, and lets every other call pass. The filter stays on every process below it, bubblewrap and the app
included, before the filter of the app is added. The sandbox helper first checks that it runs from its own path (the profile attaches by path) and fails otherwise. The sandbox helper is needed because AppArmor does not mediate the new mount API
(`fsopen`, `fsconfig`, `fsmount`, `fspick`, `open_tree`, `open_tree_attr`, `mount_setattr`): with `sys_admin` in `panpak-inner` these calls
would make file systems and change mounts. bubblewrap MUST fall back to `mount(2)` when `mount_setattr` returns `ENOSYS`: releases before 0.13 do
not call `mount_setattr`, and 0.13 or later falls back unless it is built with `-Dassume_kernel` 5.12 or higher (bubblewrap `NEWS.md`,
0.13.0, #756 and #785; measured with bubblewrap main 10041dc, decision 0010, F10).

The sandbox helper MUST be executable only by root and the accounts given the permission. Its folder, `/usr/libexec/panpak/`, is owned by
root with mode 0700, and the sandbox helper in it is owned by root with mode 0700. Both have one entry of POSIX access control list (ACL)
for each such account with the search or execute right only (`u:<account>:--x`), the same entries on both, so that their mask is `--x`
and the group of root has no right on them. The entry on the folder keeps
other accounts from reaching the file; the entry on the file keeps them from running it through a descriptor that an account with an entry
opened and passed to them (`execveat` does not look at the folder), and makes the removal of an entry close such a descriptor too. The
package manager replaces the file at each update, which drops the ACL of the file, and keeps a folder that already exists with its ACL;
so the system package MUST copy the ACL of the folder to the file after each update (measured with `dpkg` on Ubuntu 26.04, decision
0010). The system package makes the folder; the entries of a person are added with `setfacl` by the dialog of the system permission (one
password), by the command that `panpak doctor` gives (`setfacl` with the mask `--x`, so that no entry gets back more than `--x`), or by the system package for the account that installs it with `sudo`
(`SUDO_USER`). A new entry counts at the next start, with no new login, and so does the removal of an entry. An entry names the number
of an account: when an account is deleted its entry stays and would serve a later account with the same number, so `panpak doctor`, which
lists the accounts that the ACL lets through, names such an entry as an account that no longer exists. Where the file system has no ACLs,
`setfacl` fails, the step stops with that error, and the state stays the one of an account without an entry. What the sandbox helper gives to an account with an entry, and what the ACL does not close, is in THREAT-MODEL.md,
KL-41. The runtime finds the sandbox helper as it finds every program of the system that it runs (THREAT-MODEL.md §2.7), with one more
folder that is looked in only for the programs of Panpak that root installs, `/usr/libexec/panpak`: the file, not a link, owned by root and
writable by no other account, in that folder, which no other account may write either (not even with the sticky bit), and in folders up to
`/` that pass the checks of §2.7. The stub and `panpak doctor` use the same search. The runtime
starts the view of an app with `inner_sandbox` through the sandbox helper only when the file passes, the three profiles are loaded in enforce
mode (read from `/sys/kernel/security/apparmor/policy/profiles/`), and this account may run the file. Every other app, and that app without
them, uses `bwrap` of the system. A build for the tests with the feature `test-fake-programs` takes the sandbox helper only from the folder of
fake programs when one is given, never the installed one; the build that users run has no such feature (`scripts/check-no-fake-programs.sh`). The
system package is the recommended way. Without it, the dialog of the system permission installs the same files after one password
request (`pkexec`). The step that runs as root runs no program of Panpak, only programs of the system (`mktemp`, `head`, `sha256sum`, `install`,
`chown`, `stat`, `getfacl`, `setfacl`, `mv`, `rm`, `apparmor_parser`). `pkexec` is found by the same search as every program of the system (THREAT-MODEL.md §2.7). One password covers its steps because `pkexec` runs one program,
`/bin/sh`, which passes the same checks at that path and is run by that name, with a script of fixed text whose only values are the lengths and the hashes of the two files. Where the sandbox helper and its
profile file are already there, owned by root and not links (the system package, or an earlier "Allow"), the step only gives the entry and
loads the profiles from the file that is there: the files of the user's account are not used. Each ACL is set in one call, with the mask
`--x` and no right for the group and the other accounts, the folder first: a step that fails leaves every entry at `--x` at most. Otherwise the files reach the
script on its standard input, and root writes them into a
folder of its own made with `mktemp -d`: root never opens a path of the user's account, so a link or a file that is not regular cannot be
given to it. The account that gets the entry is the one that `pkexec` names in `PKEXEC_UID` (THREAT-MODEL.md, KL-42). The sandbox helper
comes from the file `panpak-sandbox-helper` beside the `panpak` of the store, which a release and `panpak install` put there; the profiles
are in `panpak`. Where the sandbox helper is not installed and that `panpak` does not have the file beside it, the copy is not whole: "Allow" could install nothing and MUST NOT be offered. The
window then says that the installation of Panpak is incomplete and to install Panpak again (`panpak doctor` names the file), with the buttons "Cancel" (the default) and "Start without protection", which does what it does below. A
release MUST have the file: `panpak release` stops without it, and the same build of Panpak installed again puts it back beside the `panpak` of the store: never the file of another build. A `panpak` that takes the place of the one in the store without the file takes the old file away. Which dialog comes:

| State of the system | Example | Dialog | What "Allow" installs |
|---|---|---|---|
| the view does not work | Ubuntu 24.04 as shipped (no profile for `bwrap`) | the dialog of a missing system permission (approved on 2026-12-06 for the apps that need the view, not written in this specification) | the profile for `/usr/bin/bwrap` and the sandbox helper with its profiles, and the entry for the person, with one password |
| the view works, the sandbox helper or its profiles are missing | Ubuntu 26.04 as shipped | the variant below | the sandbox helper with its profiles, and the entry for the person |
| the view works, the sandbox helper is there, this account has no entry | a second account of the machine; the system package installed without `sudo` | the variant below | the entry for the person |
| the view and the sandbox helper are there, the app's sandbox does not come on | | the window of *When the sandbox does not come on* | |

The variant (approved on 2026-12-10; its second sentence changed the same day, so that the password is not promised only once, and again
on 2026-12-15: the authorization is for the person's account, the ACL above). Without the permission the app can start here, without its
own sandbox, so the dialog offers it:

- Title: "{app} needs a permission to protect its web pages"
- Text: "{app} protects the web pages it opens with a protection of its own. On Ubuntu, it needs an authorization from the system for
  your account to work inside Panpak: you will be asked for your password."
- Below: "Without it, {app} can start only without that protection: its web pages have Panpak's protection alone. "Start without
  protection" is for this start only."
- Buttons: "Cancel" (the default), "Allow" and "Start without protection".

"Start without protection" does what it does in the window above: `--no-sandbox` and the filter of an app without `inner_sandbox`, for that
start only, with nothing saved; `inspect` then says "Web page protection: off, turned off by you". Closing the dialog does not start the
app. When the password is given, the profiles are loaded and the start goes on through the sandbox helper, with no second click; when it is
cancelled or wrong, the app does not start, and the dialog comes back at the next start while the permission is missing. The files that the
dialog installs are not updated by the package manager: when a newer `panpak` brings a different sandbox helper or different profiles, the
dialog comes back, and "Allow" replaces them; the step that replaces the file copies the ACL of the folder to it, as the system package
does, so that the entries of the other accounts stay. An account without an entry cannot see the file in the folder: the runtime knows the
third row of the table by the folder of root, the profiles loaded, and the file that this account cannot reach or run. Not implemented
yet: the dialog of the first row, and the return of the dialog when a newer `panpak` brings a different sandbox helper or different
profiles (an account with an entry may run the file but not read it).

### 9.11 The window of Panpak [NORMATIVE for the policy; the mechanism is INFORMATIVE]

The Panpak app manages the other apps, so a runtime MUST know it from any app that takes its name. It is the app of a start for which all of this holds:
- it is installed, its id is `org.panpak.Panpak`, and it is not a conversion;
- it is the installed version (`current`), and its verified manifest has the key and the recovery commitment that were built into the runtime, or a key that the signed steps of the package lead to from that key and its recovery
  commitment (§3.2). The record of the key of the installed app does not count: it accepts two keys while an update changes them;
- its verified manifest asks neither for full access nor for the internet, whoever signed it;
- this start is in the isolated view, and the app is not in protected mode.

It is asked again at every start. A runtime without a built-in key knows no such app: the answer is no, never "any app with that id". No command and no file on the
computer of the person changes the key. A package signed with the key of before a recovery is still taken by a runtime that has that key inside, until the runtime is
updated. In this implementation the key is in `panpak-core/panpak-app-key.txt`, empty until the official key exists, and `PANPAK_APP_KEY` at build time gives another
(docs/SOURCE-BUILD.md).

**The channel.** Only that app gets a way to ask `panpak`, and the runtime MUST take what it asks as coming from a hostile program: it shows names and pictures of other packages. In this implementation:
- It is a socket pair with no name, made at the start. The window inherits one end; no other program of the start has it. `PANPAK_WINDOW` holds its number. An app with the id of the window that gets none has `old` there in
  protected mode (`old-by-hand` when `background.updates` is off) and `copy` in every other case (another key, or none in this build; opened from its file); any other app has no such variable.
- A request is a line of at most 4096 bytes: `<contract> <number> <operation> [<app id>] [<offer>]`, one space between the words. The operations are a closed list: `version`, `list`, `inspect`, `sizes`, `icon`, `protected`, `start` (not of the
  window itself), `check` (it looks for a new version and downloads it, and never puts it in place), `cancel` (of the `check` of this window), `update` with the offer that the list gave, `remove` (not of the window itself; it only makes `panpak` ask the person, see below), `show-documents` (it opens, in the file manager of the desktop, the folder of the files that look like the person's of an app that is not installed, as they stay after a removal: `panpak` finds the folder, and no answer says where it is), and `link` with the name of a page of Panpak. Never an option, a path, an address or a text.
- Each line of an answer starts with the number and a space; a line with nothing after them ends the answer. The rest of the line is a document of `docs/JSON.md`.
- The lines are read by a process with no rights, as for the addresses (§9.3), which passes on only what is a request and ends at the third line that is not, or at once at a line that is too long. The outer stub reads them again and runs the `panpak` of the store, with the arguments apart
  and in a session of its own: an update that began goes on when the window is closed.
- Limits for each person, whatever the number of windows: one operation that changes something at a time, one start at a time for each app (a second one is refused with the class `opening`, so that the window can say it), ten starts in a minute, and one `check` in a minute for each app (ten seconds after one that had no answer or did not begin because something else was at work). For each window: one page or folder opened in three seconds, eight requests at a time, and a document of at most 4 MiB.
- The window has no other way to open an address: neither `xdg-open` nor the portal does it for this app.
- **The window of a question.** The removal that the main window asks for is confirmed in a second start of the same app, which `panpak` makes, and never in the main window. It MUST NOT read a file, a folder or a variable that the main window can write, and the answer MUST NOT go through the channel of the main window.
  In this implementation that start has a home, a cache and a runtime folder of its own, new and empty, in the runtime folder of the person; `/tmp`, `/dev/shm` and `/var/tmp` of its view alone; another name for the portals (for the compositor it has the id of the app, so that its name and picture are right); and from
  its caller only the variables of a closed list, besides the ones of the language and of Panpak. Of the appearance of the person it sees the fonts, neither the style of GTK nor the themes. When a folder cannot be made new, or the start is not the app of this section, no
  window opens. The folders go when the window ends; what a killed one left goes at the next question, or with the session. On X11 the main window can still press the keys of the other one.
  `panpak` speaks with it on a socket pair that the main window does not have. It sends the question with a random number, the window says `ready`, is told `show`, says `shown` and answers `answer <number> <word>`, with a word
  that the question gave. The first answer holds, and anything else is a no. After fifteen seconds without `shown` the window is ended, and it is no answer of the person. A yes can be pressed only while that window is the active one, and from a second after it became so. Before it does what the person said, `panpak` checks under
  the lock of the app that the installed version, by the hash that its author signed, and the data are the ones of the question, and that no copy is open. Data go only when it is certain whose they are; else the app goes and they stay. One question at a time for each person; after two noes in a row none for thirty seconds.
- `permissions.host` has no effect for this id. `pack` refuses it, and the internet too; a package made by hand that asks for the internet starts with `copy`.

## Appendix A — test vectors [NORMATIVE]

Minimal valid package (1 file `bin/hi` = `hi\n`, 3 bytes; fake stub of
21 bytes `PANPAKTEST-VECTOR-v1\0`; fixed test key — NEVER use in
production). Verified by both the independent verifier
(`conformance/verify.py`) and the Rust side (`panpak doctor`): both
MUST accept it and report the same values.

- total size: 987 bytes
- stub `[0, 21)`: `50414e50414b544553542d564543544f522d763100`
  (`PANPAKTEST-VECTOR-v1\0`)
- chunk 0 `[21, 37)`, zstd level 3 of `hi\n`:
  `28b52ffd045819000068690a343d5092` (16 compressed bytes, 3 raw)
- compressed index `[37, 136)` (99 bytes):
  `28b52ffd0458b502008404010000000b8b60248fad7ac6dfac221b7e01a8b91c772421a15b387dd1fb2d6a94aee438150010000000030000000262696e01ed010000060062696e2f686900ed010000000001000400b8520a3561e54a0f800ce9caefff`
- raw index (98 bytes, whose BLAKE3 is the root_hash below):
  `010000000b8b60248fad7ac6dfac221b7e01a8b91c772421a15b387dd1fb2d6a94aee4381500000000000000100000000300000002000000030062696e01ed010000060062696e2f686900ed01000003000000000000000100000000000000000000`
  (n_chunks=1: hash=`0b8b6024…f7e01`, off=21, comp=16, raw=3;
  n_entries=2: dir `bin`, file `bin/hi` mode 0755 size 3 chunk [0], flags 0, no extension area)
- root_hash = `BLAKE3(raw index)` =
  `5c0359291daee4146c9b3046df3d012672fe3c832e59aab5f9d8580c33d6b0f6`
- manifest TOML `[136, 835)` (699 bytes):
  `[app]\nid = "org.example.tv"\nname = "TV"\nversion = "1.0"\nentry = "bin/hi"\n[format]\nmin_panpak = 1\ncritical = ["release.channel", "release.floor", "release.revision", "release.security", "runtime.stub_hash", "trust.recovery", "trust.root", "trust.threshold"]\ncompression = "zstd"\nchunking = "fastcdc:16384:65536:262144"\npacked_by = "conformance generator"\n[release]\nrevision = 1\nfloor = 0\nsecurity = 0\nchannel = "stable"\n[runtime]\nstub_hash = "503da793bbca6afccdd883c02e32c139ef3a589894325916eddc2bf67b87520c"\n[trust]\nroot = ["ed25519:783e43d53f1193914442b4346eed8e69d537a4786ee74af8c878230faa875c72"]\nthreshold = 1\nrecovery = "blake3:a6595f111fb45d19c482a93774d53e0d33464174135b8d3f62c70a0b295ee465"\n`
  (the key is the public half of the fixed test key of `conformance/gen.py`; `critical` names `runtime.stub_hash` and the keys of `[release]` and `[trust]` that the manifest uses, because `[runtime]`, `[release]` and `[trust]` are critical sections, §3.1.9; the recovery commitment is the BLAKE3 hash of the public key of a second fixed test key)
- signature block `[835, 907)` (72 bytes: one entry, type 1, critical, 64 bytes of
  Ed25519 over the labeled message of §3.0, that is
  `"panpak/package/v1\0" || 01000000 || 00000000 || root_hash || manifest_toml`):
  `01000100400000003a0062d15d117a7163e4348eb4d4ad6a5b4c6ef081a0b78aa27ac94587001e47c3a5eed0eac09e63c9bd5126d01ecc028062bfa8eae013da23b3bf75ce19a108`
- footer `[907, 987)` (80 bytes):
  `50414e50000100000100000000000000250000000000000063000000000000008800000000000000bb020000000000005c0359291daee4146c9b3046df3d012672fe3c832e59aab5f9d8580c33d6b0f6`
  (magic `PANP\0\1\0\0`, version=1, flags=0, index_off=37, index_len=99,
  manifest_off=136, manifest_len=699, root_hash=see above)

Invalid vectors: the conformance suite (`conformance/fixtures/`,
wrong magic/version/flags, incoherent layout, tampered
signature/sizes/root/chunk, a signature over the old unlabeled message, signature blocks (an unknown
entry that is critical or not, two signatures, no signature, flags that are not defined, an extra byte,
over 64 KiB, the old bare 64 bytes), non-canonical paths, plus `unknown-magic.bin`:
a file whose magic is not exactly the one defined in this section MUST be rejected) with expected
outcome in `conformance/fixtures/expected.json`.

## Appendix B — conformance file index [INFORMATIVE]

- `conformance/verify.py`: independent verifier (pure BLAKE3 in
  `conformance/b3.py`, Ed25519 via `cryptography`, zstd via CLI).
  Reads only this specification.
- `conformance/mkpanpak.py`: package builder for tests.
- `conformance/gen.py`: generates `conformance/fixtures/*.panpak` +
  `expected.json` (valid and invalid manifests and files, each with its expected error, including the legacy one with old magic and the fixtures for `xdg_dirs` and `desktop.schemes`).
- `conformance/run.py`: runs the verifier over every fixture and
  compares against the expected; with `--rust` re-checks the valid
  ones with `panpak doctor` (agreement between implementations required).
- `fuzz/corpus/`: fuzzing corpus, including `real_panpak-*.panpak`
  (valid footers with current magic).

## Appendix C — resolved ambiguities and notes [INFORMATIVE]

Ambiguities found comparing the two implementations (fixed without
changing behavior):
- chunk record size: 48 bytes (32+8+4+4), not 44;
- file `size` MUST equal the sum of `raw_len` (§4);
- paths with `.` or empty/`//` segments rejected (canonical form, §4);
- `doctor` also verifies chunks, not just metadata.
Notes: on direct execution the kernel launches the stub before any
verification (trust comes from the §5.3 check, which precedes any use
of the contents); overlapping or duplicate chunks are structurally
allowed but verified one by one; symbol-version comparison
(`VERNEED`) is used only to choose between two copies of `libstdc++.so.6` or
`libgcc_s.so.1` (§7).

## Appendix D — licensing, embedded licenses and patents [INFORMATIVE]

**Embedded license texts.** `panpak pack` adds NOTICE and the license texts
(`LICENSE-MIT`, `LICENSE-APACHE`, `THIRD-PARTY-LICENSES`, `TOOLCHAIN-LICENSES`) to every package as
ordinary regular files under `.panpak/licenses/`, because the runtime stub is
redistributed inside third-party packages. This uses the normal tree and index
rules of §4 and changes nothing in the file format, the manifest or the
verification rules. The top-level name `.panpak` is reserved for what `pack` generates: the license texts in `.panpak/licenses/` and the cleaned
icons in `.panpak/icons/<side>.png` (§3.1.3). Only `pack` writes there; a tree that already contains `.panpak` is refused, and `convert`
never writes it either. Readers show the texts with
`<package> --panpak-licenses` (a stub flag, removed before the application's
arguments) or `panpak licenses <package>`.

**License of this specification.** This document and the other documentation
of the project are licensed under the Creative Commons Attribution 4.0
International license (CC BY 4.0, text in `LICENSE-DOCS`). The source code is
licensed under MIT OR Apache-2.0.

**Patents.** CC BY 4.0 does not license patent rights. To make independent
implementations safe, each contributor to this specification states that they
will not assert any patent claim they own or control against an implementation
that conforms to this specification, to the extent the claim is necessarily
infringed by implementing the normative parts of it. This statement is not a
patent license for anything beyond conforming implementations, and it does not
cover use of the name "Panpak" (see `TRADEMARKS.md`).
