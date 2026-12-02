# Raw data of the updates, Panpak and Flatpak (2026-12-02)

VM A (`silverblue-panpak`: Fedora Silverblue 45, kernel 7.3.4-300.fc45, 4 vCPU), reverted to its clean snapshot, 2026-12-02 01:17-02:24 CET; Flatpak 1.18.4.
**Commit of Panpak: main 5923f89** (release binaries panpak `568ba86d...`, panpak-stub `2285c113...`). Between it and main ba52df6 the download, the
patches, the apply and the collection of the store are the same; the library resolution of the new tree (`panpak-stub prepare`, module `abi`) changed for
the libglvnd family (`../readme-2026-12-02/update-code-check.txt`). Flatpak: Flathub, Kdenlive `b1fc34ac...` to `9e2b378f...`, ONLYOFFICE `5806f472...` to `bcff77b3...`.
Panpak: Kdenlive 26.08.2 to 26.08.3 and ONLYOFFICE 9.4.0 to 10.0.0, packages converted on 2026-12-01 with patches, served over HTTPS from the host
(`<host>`). Each app ran Panpak and Flatpak alternated, three rounds each.

Each round: the previous version installed (Panpak from the server; Flatpak in a new user installation that holds only the previous commit), the caches of the
machine dropped, the load under 0.5, 60 s of idle counted, then the update, timed. `pclean.py` and `fpclean.py` are the local copies of the scripts of
`bench/silverblue/` used that night: they add the CPU time and the bytes written of the update command and its children (`getrusage(RUSAGE_CHILDREN)`), and
`fpclean.py` drops the caches before each round as `pclean.py` does (lines 88-91 of `fpclean.py`; its docstring, line 14, still says the caches are not
dropped: that line is from before the change).

| File | What |
|---|---|
| `panpak.jsonl` | one row per Panpak round: `rx_bytes` (received by the network interface), `reported_bytes` (what panpak says it downloaded), `store_grew_bytes`, `written_bytes`, `cpu_user_s`, `cpu_sys_s`, `wall_s`, `load_before` |
| `flatpak-kd-r*.jsonl`, `flatpak-oo-r*.jsonl` | one row per Flatpak round: the same fields, `repo_grew_bytes`, the commits, the files and delta parts fetched |

The machine ran in Italian: the fields `list_before`, `list_after` and `said` (the text that `panpak list` and `panpak update` printed) are left out of the
published rows; the numbers are as measured. MB = 10^6 bytes.
