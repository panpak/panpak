# Bytes that `panpak convert` unpacks from a DwarFS image (2026-12-19)

For the limit of the bytes unpacked (third_party/dwarfs/patches/0007-count-the-bytes-unpacked.patch, PANPAK-FORMAT.md §7.9): how many
bytes of blocks the reader unpacks for a real image, against the bytes of its files.

Build: branch convert/parity-model at d09863e plus the working copy of the limit (the commit 7cc9694 without one line that printed
`img.unpacked_bytes()` after the write loop of `convert`; the line was removed before the commit), release musl, on the development
machine (Ubuntu 26.04, kernel 7.0.0-48-generic, x86_64). `panpak convert <AppImage> --id ... --stub ... --secret-file ...` in an isolated
home, run under `/usr/bin/time -f "%e s, max rss %M KB"`.

| AppImage | sha256 of the file | bytes of the files | bytes of blocks unpacked | ratio | time | max RSS |
|---|---|---|---|---|---|---|
| VSCodium 1.143.17232 (GitHub release of VSCodium) | 6f4e6192624f345c6f8f7fe543e6c98c6c928da63a32f3d48e4a49c2a44f2c95 | 842,644,512 | 738,197,504 | 0.88 | 5.59 s | 707,644 KB |
| RPCS3 0.0.44 (GitHub rpcs3-binaries-linux, build-253dc1f6cf3a…) | 7a110a7bf53c4b1282b2535bccc8cc961977f3026ef73dd97d778fee4cfe89ec | 305,054,649 | 335,544,320 | 1.10 | 2.03 s | 641,796 KB |

Raw output (the two lines of each run):

```
MEASURE-UNPACKED files=842644512 unpacked=738197504
vscodium 5.59 s, max rss 707644 KB
MEASURE-UNPACKED files=305054649 unpacked=335544320
rpcs3 2.03 s, max rss 641796 KB
```

The limit set: four times the bytes of the files plus 1 GiB.
