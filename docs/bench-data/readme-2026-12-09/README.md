# Raw data of the measured numbers of the README (2026-12-09)

Every row of the README section "Measured numbers" measured again, and three new rows against Flatpak, on 2026-12-09 (03:13-04:30 CET) on the
maintainer's computer (AMD Ryzen 7 7735HS, 16 threads, 14 GiB, Ubuntu 26.04.1 LTS, kernel 7.0.0-44-generic, ext4, bubblewrap 0.11.1, Flatpak 1.16.6),
virtual machines off, nobody at the computer.

**Commit: main 93ccf9a**, a clean tree before and after every script (`commit.txt`: the commit, 0 changed files, the SHA-256 of the release binaries
panpak `39aaf7c8476f...` and panpak-stub `bcd52da55f77...`, built with `build.sh` at 8 jobs). The background job of Panpak was off
(`PANPAK_NO_BACKGROUND=1`). Before each step `<work>/tools/wait-load.sh` (a loop on `/proc/loadavg`, at most 30 minutes) waited for a 1-minute load under 0.5 (`loads.txt`, `newrows-log.txt`). The method is the
one of 2026-12-02 (`docs/bench-data/readme-2026-12-02/run.sh`, `run2.sh`).

| File | What |
|---|---|
| `run.sh` | every row of the README table: the fixed cost (two runs), install and starts, update size, time to window (two harness runs), Neovim, memory, chunks |
| `budget-*.txt`, `startup-budget-rows.csv` | the fixed cost of a start, 40 runs each; first run `budget-nobus/terminal/menu`, second run `budget-csv-*` |
| `inputs-fetch.txt`, `public-start.txt`, `start.csv` | the inputs (pinned SHA-256) and `bench/public_bench.py start` |
| `public-delta.txt`, `delta.csv` | `bench/public_bench.py delta` |
| `harness-source-1.*`, `harness-source-2.*` | time to window of the apps built from source (5 counted starts each); the first run built the three packages |
| `harness-neovim.*` | Neovim `--version` through the harness |
| `run3.sh`, `shim/`, `shared-memory*.{txt,csv}` | memory of two versions of QOwnNotes. The first try in `run.sh` started nothing (every case ok=0): since fd17399 `tests/isolation.py` replaces `XDG_RUNTIME_DIR` and the session bus when it is imported, and `systemd-run --user` cannot reach the user manager. `run3.sh` ran it again with `shim/systemd-run` and `shim/systemctl` first in PATH, which give the real runtime folder and bus to those two commands only (the apps get `env -i`, as before) |
| `shared-chunks.txt` | chunks in common between Text Editor and Ghostty (the packages of `harness-source-1`); the first try failed because its work folder did not exist (`run3.sh` made it) |
| `repro-te.txt` | Text Editor built a second time (`--no-cache`, the same image and key): the two packages are identical (`cmp`) |
| `newrows.py`, `panpak-*.json`, `flatpak-*.json`, `flatpak-locale-remote-info.json`, `flatpak-system-list.txt` (read after the rounds), `newrows-log.txt` | the three new rows: disk, bytes downloaded and translations, Panpak against Flatpak (below) |

## The three new rows (`newrows.py`)

`newrows.py` is the script that ran, kept as it was (the work folder replaced by `<work>`). `bench/against_flatpak.py` is the same method
without the paths of this computer (the packages as arguments, the interface of the default route, the load wait inside the script).

- Apps: Text Editor and qBittorrent. Panpak: the packages that `harness-source-1` built on main 93ccf9a from `tests/apps/apps.example.toml` (Text Editor 48.3,
  57,128,873 bytes; qBittorrent 5.2.4, 60,990,096 bytes; both in the image `debian-13`). Flatpak: Flathub, Text Editor 51.0 (runtime org.gnome.Platform 51) and
  qBittorrent 5.3.1 (org.kde.Platform 6.11); Flatpak also installed org.freedesktop.Platform.GL.default 25.08 and 26.08 (each with `-extra`),
  codecs-extra 25.08 and 26.08 and org.kde.KStyle.Adwaita (`flatpak-1.json`, `list`). The versions are not the same on the two sides.
- Each side in a new isolated HOME per round, three rounds alternated, `LANG=it_IT.UTF-8` (the system has `LANG=it_IT.UTF-8`): Panpak wrote `en,it` beside
  each tree; Flatpak was set to `languages = en;it`.
- Panpak installs from an address (`tests/range_server.py` on 127.0.0.1); downloaded = the bodies the server sent (its log), the same number that
  `panpak install` prints. Flatpak installs from Flathub; downloaded = bytes received by `enp1s0` during the command (TLS and HTTP headers included); in an
  idle minute before each round the interface received 73-96 kB.
- The install ran with `LANG=it_IT.UTF-8`, so Panpak printed its summary in Italian; in the `output` fields of `panpak-*.json` those lines are replaced
  by a note that counts them (the repository is in English). The other lines are as printed.
- Disk: `du -sb` of the whole HOME (apparent bytes, each hard link once); `du -sB1` (allocated) is in the JSON too.

| | Panpak (3 rounds) | Flatpak (3 rounds) |
|---|---|---|
| downloaded, first app (Text Editor) | 44,053,517 bytes each round (77% of the package) | 599.3, 605.5, 601.4 MB, plus 1.86-1.88 MB to add Flathub |
| downloaded, second app (qBittorrent) | 24,718,022 bytes each round (40.5% of the package; 139 files were already on this computer) | 564.9, 565.1, 557.1 MB |
| disk after the two apps (HOME) | 208,370,779 bytes | 3,204,761,085 bytes |
| translations installed, en and it | 26 `.mo`, 1,106,832 bytes, in the two trees | Locale extensions 23.8 MB (GNOME 51: 11.5 MB, KDE 6.11: 12.3 MB, Text Editor: 24 kB) |
| translations, every language | 668 `.mo`, 27,357,109 bytes (one round, `translations.languages "*"`): Text Editor downloads 51,849,729 bytes (+7.8 MB), HOME 234.6 MB (+26.3 MB) | as Flathub gives it (`remote-info`, not installed): GNOME 51 Locale 1.6 GB installed (392.0 MB download), KDE 6.11 Locale 1.6 GB (402.4 MB), Text Editor Locale 1.4 MB |

Limits: one computer and one network; Flatpak's two apps use two different runtimes, so the second app downloads a second runtime: a second GNOME app
would download only itself (Text Editor itself is 2.5 MB installed, the `list` of `flatpak-1.json`). Flatpak's Locale extensions also carry the locale data of the runtime's libraries; Panpak carries only
the `.mo` files of the domains the app's files use. qBittorrent keeps its own translations inside its program on both sides (not counted).
