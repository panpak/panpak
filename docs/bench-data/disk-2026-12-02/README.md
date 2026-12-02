# Disk space after an update, once the new version is proven (2026-12-02)

VM A (`silverblue-panpak`: Fedora Silverblue 45, 4 vCPU, reverted to its clean snapshot), 2026-12-02 22:40-22:53 CET, Kdenlive 26.08.2 -> 26.08.3, one session,
n = 1. **Commit of Panpak: ba52df6** (release binaries panpak `245068949f24...`, panpak-stub `6d45dba6182d...`). Flatpak 1.18.4, a user installation. Update
packages served by the host over HTTPS (the packages of `../updates-2026-12-02/`).

- Panpak keeps the previous version until the installed one is **proven**: 3 good starts (PANPAK-FORMAT.md section 6.10; a start of 20 s or more that no stop
  signal of the person or the system ended). Kdenlive was started from the menu and closed from its window by a person, three times; the job after the third
  exit collected the previous version: its record and its tree are gone, and the link `previous` stays, pointing to nothing (in `panpak.txt` it
  is still listed).
- Panpak: `du -sb ~/.local/share/panpak` (the whole data folder, app data included). With Kdenlive alone: 747,450,003 bytes after the install of 26.08.2 and
  1,279,966,103 after the update (+532,516,100, +532.5 MB). Then other apps were installed, so the last number is derived: the whole folder went from
  3,456,025,520 (before the first start) to 2,924,832,096 (after the third start and the collection), -531,193,424; 1,279,966,103 - 531,193,424 = 748,772,679,
  **+1,322,676 bytes (+1.3 MB)** against before the update. The other apps were not started between the two numbers. A second `panpak gc` found nothing.
- Flatpak: `du -sb ~/.local/share/flatpak` (the user installation, without `~/.var/app`; no start of the app): 2,992,024,391 before the update and
  2,994,058,477 after it, **+2,034,086 bytes (+2.0 MB)**. This is **not** the growth of a person who has only the previous version: here the newer version was
  installed first and then set back. A note of 2026-11-30, which is not published, found that in three ways of setting back and updating the objects of the
  newer commit stayed in the repository; this session did not look at them itself. The clean measure (a new user installation that holds only the previous
  commit; the repository folder alone) is the -5,963,353 bytes of `../updates-2026-12-02/` (3 rounds).

| File | What |
|---|---|
| `panpak.txt` | the numbers and the state of the store: install, update, after the first and the third good start (`starts`, `current`, `last_good`, `previous`) and the second collection |
| `flatpak.txt` | the install, the set back, the two sizes and the update of Flatpak |
