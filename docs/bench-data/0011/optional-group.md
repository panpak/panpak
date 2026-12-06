# The optional group (design of 2026-12-05, night; no code)

Translated from the maintainer's design notes. It was written before decision 0011 fixed the rule of D1: here the family is skipped where the
system's glibc is at least `glibc_carried` (the newer glibc wins); with D1 it would be skipped wherever the system's glibc is at least
`[host].glibc`. The numbers do not change. Decision 0011 postpones this design (D6).

**What is in the group.** In prototype F the glibc family in the package is 17 files and 4 741 176 bytes (without the gconv modules, which are not
needed). The Wayland family is 4 files and 229 168 bytes. The package of Text Editor grows from 51 162 561 to 53 329 828 bytes (+2 167 267,
+4.2 %; `farm/sizes.txt`). The optional group therefore saves about **2 MB of download per app**, and only on the systems where the family does
not win, that is almost all of them. The other numbers are to be read against this.

**Proposal: the group is the glibc only.** Wayland always stays in the package (229 KB). Choosing the side of Wayland needs the symbols exported by
the package's copy, so the file; if it were optional, the choice would need a signed summary of the symbols, a field more to save 0.1 MB.

## The rule in the format

- The files under `.panpak/glibc/` form the **group `glibc`**. The prefix is reserved: `pack` refuses other files there, and a file of the group is
  not a library of the app (no `abi.needs`, no report of the modules: as in the prototype). The rule is in the path, so no new entry in the
  extension area and no bit of `flags`.
- `[host].glibc_carried` (a critical key, already in the prototype) is the version of the family, read by `pack` in its `libc.so.6`. It must be at
  least `[host].glibc`. `pack` refuses a group without `libc.so.6` or without the loader.
- A Reader **MAY** not download and not write the files of the group where the family does not win. The rest of the tree does not change.
- The decision is taken from the version: the version of the family against the highest version defined by the system's `libc.so.6`. The file of
  the group is not needed to decide.
- The files of the group are **not** written in the tree, but in a folder of the store outside the trees, `families/<h>/`. `<h>` is the BLAKE3 of
  the list (path, name of the blob) of the files of the group. The folder is shared by the apps built on the same image: one download per store.
  A tree stays immutable, and `.complete` means "complete but for the group". The farm points to `families/<h>/` (`../../families/<h>/libc.so.6`,
  `loader`), as it points to the tree today.
  - Three checks of the index against the tree change: `repair`, the rotating check and `doctor`. They take the files of the group from
    `families/<h>/` when it is there, and otherwise count them as "not downloaded", not as missing.
  - The view must show `families/` read-only. Today it shows the trees and the farms. [DEDUCED: how the view mounts the store was not read.]
- `min_runtime` goes up: an old runtime knows neither `/t/.farm/loader` nor the group.

## What `install` (and `update`) does

1. It reads `glibc_carried` and the version of the system's glibc.
2. The family does not win: it skips the blocks of the files of the group. From a URL it does not ask for them (range requests). From a local
   file it does not write them.
3. The family wins: it writes `families/<h>/`. It prepares it like a tree: lock, a `.partial` folder, one `rename`, every blob checked against the
   signed index. Then it makes the resolution, which links `loader` and the family. If `families/<h>/` is already there, it reuses it.
4. `update`: the same rule on the new version. The same `<h>` (same image): nothing to download.
5. `gc` keeps every `families/<h>` named by an installed version (`current`, `previous`, `pending`).

**A simpler variant, to decide with the data.** From a local file, always write the group: the bytes are already there and it costs only disk
(4.7 MB per store and per image, not per app). It makes harmless the case of the system that goes back, when the app comes from a file. From a URL
the rule of point 2 stays.

## The case "the system goes back"

It happens when a home folder is copied to an older system, when a backup of the operating system is restored with the newer home folder, or when
one goes back from 26.04 to 24.04.

- **How it is seen.** At the start the key of the cache of the resolution changes, because the identity of `/etc/ld.so.cache` changes. The rule
  now wants the family, and `families/<h>/` may be missing. In the prototype the same chain (key, choice, farm) worked in the opposite direction:
  Fedora chose the system and Ubuntu 24.04 the family, with the same package.
- **First way out, without network and without download.** If the system is still at least `[host].glibc` (what the files really ask), the system
  is used even if it is older than the family. The case stays only when the system's glibc is below what the files ask. (Decision 0011 makes this
  the rule for every package: D1.)
- **With the network.** The stub does not download at the start, and that is not to change. The start stops with an error that says what to do:
  `panpak repair <id>`. Today `repair` takes the blocks from the update URL and is refused if the URL serves another version. For the group it
  would be enough to accept another version too, if it has the same `<h>` (the blobs are the same, checked against the signed index of the
  installed version). Otherwise the way is `panpak update`, which brings the new version and its group.
- **Without network.** It cannot start. The same error says to connect again, or to install from the package file (`repair --from <file>` exists).
- **Not worse than main.** On main the same package, on that system, is refused at install and at start (`PANPAK-E2005`, the system's glibc is
  too old). The group takes away no function: in the worst case it goes back to the behaviour of today. In the normal case (network, or a package
  from a file with the variant) the app starts again.

The case is **not complicated**, but it adds a new error at the start and a new folder in the store, with `gc`, `repair`, the rotating check and the
view to touch. Against 2 MB per app downloaded less.

## Estimate of the lines [estimate, not measured]

| part | lines |
|---|---|
| reserved prefix, `glibc_carried`, checks of `pack` (partly in the prototype already) | 30-50 |
| `install`/`update`: skipping or writing the blocks of the group, `families/<h>/` with lock and `rename` | 120-170 |
| farm towards `families/<h>/`, read-only view, `gc` | 40-60 |
| `repair` for the group (same `<h>`), error at the start, `doctor`, rotating check | 80-120 |
| specification (§4, §6, §7), THREAT-MODEL | text |
| tests (unit, and `tests/` with two fake glibc versions) | 120-180 |
| **total code** | **390-580** |

**Judgement.** With Wayland always carried, the group is worth about 2 MB per app and costs 400-600 lines and a new folder of the store. The gain
is small. Advice: not now. First form F with the family always in the package (+4.2 % on the package of Text Editor), then the group if packages
become many or a future family weighs more.
