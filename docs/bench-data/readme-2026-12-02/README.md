# Raw data of the measured numbers of the README (2026-12-02)

The host rows of the README section "Measured numbers" and of `docs/BENCHMARKS.md`, measured again on 2026-12-02 (17:32-18:04 CET) on the maintainer's
computer (AMD Ryzen 7 7735HS, 16 threads, 14 GiB, Ubuntu 26.04.1 LTS, kernel 7.0.0-44-generic, ext4, bubblewrap 0.11.1), virtual machines off.

**Commit: main ba52df6**, a clean tree (`commit.txt`: the commit, the count of changed files, 0, and the SHA-256 of the release binaries panpak
`245068949f24...` and panpak-stub `6d45dba6182d...`, built with `cargo build --locked --release --target x86_64-unknown-linux-musl`). The background job of
Panpak was off (`PANPAK_NO_BACKGROUND=1`, as the harness, `tests/startup_budget.py` and `bench/public_bench.py` set it). Each step started when the 1-minute
load was under 0.5 (`loads.txt`). The scripts are `run.sh` and `run2.sh`; paths are replaced on the same line (`<work>`, `/home/user`).

| File | What |
|---|---|
| `budget-nobus.txt`, `budget-terminal.txt`, `budget-menu.txt` | the fixed cost of a start, first run (40 runs each; no bus, from a terminal, from the menu) |
| `budget-csv-*.txt` | the same, second run; its rows are the last three of `../startup-budget.csv` |
| `inputs-fetch.txt`, `public-start.txt` | the inputs (pinned SHA-256) and `bench/public_bench.py start`, whose CSV is `../start.csv` |
| `public-delta.txt` | `bench/public_bench.py delta`, whose CSV is `../delta.csv` |
| `harness-source-1.*`, `harness-source-2.*` | time to window, apps built from source, two runs of `tests/apps/run.py --full` (five counted starts each; the median of each run) |
| `harness-neovim.*` | Neovim `--version` through the harness (the list of the maintainer; the AppImage was not checked against a hash, its SHA-256 is in the output) |
| `update-code-check.txt` | the code of updates at 5923f89 (the build of the update measures, `../updates-2026-12-02/`) and at ba52df6: the download, the patches, the apply and the collection are the same; the library resolution of the new tree changed (the libglvnd family) |
