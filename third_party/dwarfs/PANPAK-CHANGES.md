# The pinned copy of dwarfs 0.2.1

`panpak convert` reads the DwarFS image of some AppImages (PANPAK-FORMAT.md §7.9) with this copy of the crate
[dwarfs](https://github.com/oxalica/dwarfs-rs) 0.2.1, by Oxalica, under MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`).
Only `panpak convert` uses it: not the runtime, not `panpak-core`.

Source: `https://static.crates.io/crates/dwarfs/dwarfs-0.2.1.crate`, sha256
`6f3693d0282f0db67b1a113d74ea641e530fbe7b5e535c200b6ebcba5e6b2ab5` (the sum of the crates.io index), tag `dwarfs-0.2.1` of the repository.

## What differs from the published crate

1. **Six fixes (`src/archive.rs`, `src/metadata.rs`, `src/metadata/de_frozen.rs`, `src/metadata/de_thrift.rs`), a limit of the bytes unpacked (`src/archive.rs`) and
   one change for fuzzing (`src/section.rs`)**, one file each in `patches/`, each with what it changes and why. Applied in order to the published files, they give the files here.
   - `0001-unpack-the-packed-shared-files-table.patch`: a packed `shared_files_table` was unpacked in a wrong way, so files read the content of
     other files or the image was refused ([issue #6](https://github.com/oxalica/dwarfs-rs/issues/6)).
   - `0002-refuse-names-that-are-not-utf-8.patch`: a name or a link target that is not UTF-8 made the reader panic; such an image is now refused
     with an error ([issue #5](https://github.com/oxalica/dwarfs-rs/issues/5)).
   - `0003-check-that-range-tables-are-sorted.patch`: three tables that the reader takes as ranges are checked to be sorted, so a malformed
     image cannot give a range that ends before it starts. Found by reading the code; no issue upstream.
   - `0004-skip-the-fast-checksum-in-a-fuzz-build.patch`: with `--cfg fuzzing` (set by cargo-fuzz, never in a shipped build) the checksum of
     a section is not checked, so that the fuzzer reaches the parsers. For Panpak only.
   - `0005-check-the-lengths-and-positions-of-the-metadata.patch`: the metadata gives the length of each list and map; with elements of
     0 bits the length alone decided the memory spent (a fuzzed image of 1269 bytes asked for 24 GB). A collection longer than 4,194,304
     elements, or whose elements do not fit in the metadata, is refused, and two maps no longer reserve their room from that length. A
     schema with a field 0 is refused, and positions in bits are added with checks. Found by the fuzz target `fuzz_dwarfs`; the inputs
     are `fuzz/corpus/fuzz_dwarfs/regress-long-collection` and `regress-field-zero`.
   - `0006-do-not-trust-the-size-of-a-file.patch`: reading a whole file reserved its size, which comes from the image (a reserve that
     cannot be met aborts the process); it reserves at most 1 MiB ahead, and chunks that do not add up to the size are an error instead of
     an assertion. An empty index of compressed names no longer stops on an assertion. Found by `fuzz_dwarfs`; the inputs are
     `regress-short-chunks` and `regress-empty-name-index`.
   - `0007-count-the-bytes-unpacked.patch`: the archive counts the bytes of the blocks it unpacks and refuses a block past a limit that
     the caller sets (none by default): chunks of one byte that go back and forth between two blocks of 256 MiB would make it unpack a
     whole block for each byte. Panpak sets four times the bytes of the files plus 1 GiB. Found by the security review of Panpak.
   - `0008-the-lowest-field-id-does-not-overflow.patch`: a field id of -32768 in the schema went below 16 bits: a build with checks stopped, a
     shipped one took a field id that nothing has. Found by `fuzz_dwarfs`; the input is `regress-lowest-field-id`.
   Patches 0005 to 0008 are not reported upstream yet.
   Each place that a patch changes carries a comment that starts with `// Panpak:`.
2. **`Cargo.toml`**, written for this copy:
   - `cfg(fuzzing)` declared, for patch 0004;
   - one feature, `zstd` (the only compression of the DwarFS AppImages measured, PANPAK-FORMAT.md §7.9); the features `log`, `lz4`, `lzma`
     and `serialize` are gone, and their code is left in place, never compiled (`src/metadata/ser_frozen.rs` and `ser_thrift.rs` are
     compiled only with `serialize`);
   - `zstd-safe` 8 (the one of zstd 0.14, used by the rest of Panpak) instead of 7; the function used, `zstd_safe::decompress`, is the same;
   - `bstr` without its default features (the crate uses only its `BString` type);
   - `lru` 0.19 instead of 0.14, whose `IterMut` was unsound (GHSA-rhfx-m35p-ff5j; the crate never uses it). The code that uses `lru` is the same, and
     it brings the `hashbrown` that Panpak has already.
3. Not copied: `Cargo.lock`, `Cargo.toml.orig`, `.cargo_vcs_info.json`.

## On top of the copy, in Panpak

`panpak/src/image.rs` runs every step of the reader inside `catch_unwind`: if a malformed image still makes it panic, `convert` stops with an
error that says the image is malformed, and the half-written tree goes away with its temporary folder. It also gives the reader its limits
(64 MiB of metadata, 256 MiB of unpacked blocks kept, four times the bytes of the files plus 1 GiB unpacked in all), bounds the walk of the index while it lists it (1,000,000 entries, 128 names or 4096
bytes in a path or a link target, 256 MiB of paths in all, 2^24 chunks counted for the sizes of the files), refuses an entry whose name is not one plain name, and refuses a folder found in two
places (a loop). The fuzz target `fuzz_dwarfs` walks images with the same steps of the reader and the limits of the metadata and of the cache
(64 MiB, 256 MiB), and reads at most 16 MiB of each file; it does not call `image.rs`, which is part of the `panpak` program, so the bounds
of the walk and the limit of the bytes unpacked are tested there, by unit tests.

## Updating

To take a newer release: check its sum against the crates.io index, copy its `src/` and licence files, apply the patches that are still
needed (drop those that the release has), keep `Cargo.toml` as described above, and run the tests of convert and the fuzz target on its seeds.
