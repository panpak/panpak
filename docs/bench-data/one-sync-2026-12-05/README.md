# One `syncfs` per name instead of an `fsync` per file: the update of Kdenlive, before and after (2026-12-05)

**Commits:** "main" is main f8a1c17 (release binaries panpak `11819fa3...`, panpak-stub `d5b74a8b...`); "pr2" is commit 74a7023 of this pull request
(release binaries panpak `f4188bab...`, panpak-stub `d4a5cde7...`). Both are `cargo build --release --target x86_64-unknown-linux-musl` from a clean tree.
Each build had its own isolated home and store, so the update ran with that build's `panpak-stub`. Both machines use `syncfs` with 74a7023 (ext4 and btrfs,
Linux 7.0 and 7.3).

**What:** Kdenlive 26.08.2 to 26.08.3, packages converted on 2026-12-01 (the same as `../updates-2026-12-02/`), served over HTTPS from the host. The update
writes 2,354 new blobs (counted in `bench/silverblue/RESULTS.md`, the update profile) and a new tree. Five rounds for each build, alternated, then one round of each under `strace -f -c`.

| Machine | File system | Caches before each update |
|---|---|---|
| host: AMD Ryzen 7 7735HS, 16 threads; the root file system is on a USB SSD (Samsung T7 Shield), encrypted (LUKS) | ext4 | warm (no rule to drop them on the host) |
| VM A: Fedora Silverblue 45, kernel 7.3.4-300.fc45, 4 vCPU, a qcow2 disk on the same USB SSD of the host, reverted to its clean snapshot | btrfs | dropped |

Load average under 0.5 before each round (`load_before`, 0.34 to 0.49); 10 s (host) or 60 s (VM) of idle counted before the update.

| | ext4, main | ext4, pr2 | btrfs, main | btrfs, pr2 |
|---|---|---|---|---|
| time (s), 5 rounds | 5.7 5.6 5.7 5.6 5.6 | 5.8 5.7 5.8 5.9 5.7 | 6.8 6.2 6.6 6.1 6.4 | 4.9 4.6 4.7 4.6 4.9 |
| time, median (s) | 5.6 | 5.8 | 6.4 | 4.7 |
| system CPU, median (s) | 4.74 | 4.67 | 4.95 | 3.98 |
| user CPU, median (s) | 1.95 | 1.97 | 1.62 | 1.60 |
| bytes written, median | 586,244,096 | 586,244,096 | 669,503,488 | 619,122,688 |
| `fsync` / `sync_file_range` / `syncfs` (strace) | 3,297 / 2,354 / 0 | 23 / 2,354 / 2 | 3,297 / 2,354 / 0 | 23 / 2,354 / 2 |
| seconds inside `fsync` (strace) | 0.41 | 0.002 | 4.99 | 0.03 |

Every round ended with exit code 0. The rounds under strace are slower (10.2 to 13.0 s) and are only for the counts.

| File | What |
|---|---|
| `host.jsonl`, `vm.jsonl` | one row per round: `variant` (`main-N`, `pr2-N`, `strace-main`, `strace-pr2`), `wall_s`, `cpu_user_s`, `cpu_sys_s`, `written_bytes` (block output of the update and its children), `rx_bytes`, `reported_bytes`, `store_grew_bytes`, `load_before`, `caches_dropped`, `fs`; also `app`, `date`, `round`, `setup_rc`, `update_rc` (0 in every row), `idle_60s_bytes` (bytes received in the idle time before the update, 10 s on the host), `debug`, `patch_lines`, `one_sync` (null: the prototype option was not used) |
| `strace-*.txt` | `strace -f -c` of the update, one per machine and build (`-pr` is pr2) (the machines ran in another language: the numbers in these files use a decimal comma) |
| `psync.py` | the script that ran each round (a copy of `bench/silverblue/pclean.py` with `--no-drop` and `--idle`; its `--one-sync` option was for a prototype and was not used here) |

The fields `list_before`, `list_after` and `said` (text that Panpak printed, in Italian) are left out of the published rows. MB = 10^6 bytes.

`fs` is the name `stat -f` gives: `ext2/ext3` is its name for the ext4 file system of the host.
