# Raw data of the app harness

`check-window-timing-2026-12-02.txt` and `.json`: the check of the time to the window against a known delay
(`tests/apps/check_window_timing.py`, `docs/APP-HARNESS.md`, "Check of the time to the window"), run on the maintainer's computer
(Linux 7.0.0-44, the harness's headless Sway 1.11) on the commit that the first lines name (d45d8f8, the branch of PR #148, now in main), with a clean tree. The `.txt` is the command, the date, the
1-minute load before the run and the output; the `.json` has every time, by method (`event`, `poll`) and delay, in seconds.
