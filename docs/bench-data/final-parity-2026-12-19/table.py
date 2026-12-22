#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Counts and table of the final parity measure from results.jsonl (python3 -I table.py)."""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
RUNS = [("silverblue45-74b45dc", "Silverblue"), ("bluefin44-74b45dc", "Bluefin")]


def state(r):
    if r is None:
        return "-"
    if r.get("install_rc", "0") != "0" or r.get("convert_rc", "0") != "0":
        return "not installed"
    if r.get("alive") != "yes":
        return "no"
    if r.get("wl_toplevels", "0") not in ("", "0"):
        return "window (Wayland)"
    if r.get("x11_new", "").strip():
        return "window (X11)"
    return "alive, no window"


rows = {}
for line in open(os.path.join(HERE, "results.jsonl")):
    r = json.loads(line)
    rows[(r["run"], r["app"], r["path"])] = r
apps = sorted({(r["app"], r["group"]) for r in rows.values()}, key=lambda a: ({"popular": 0, "hard": 1, "built": 2}[a[1]], a[0]))
print("| App | Group | " + " | ".join(f"{n} native | {n} Panpak" for _, n in RUNS) + " |")
print("|---|---|" + "---|---|" * len(RUNS))
for app, group in apps:
    cells = []
    for run, _ in RUNS:
        if group == "built":
            cells += ["-", state(rows.get((run, app, "panpak")))]
        else:
            cells += [state(rows.get((run, app, "native"))), state(rows.get((run, app, "panpak")))]
    print(f"| {app} | {group} | " + " | ".join(cells) + " |")
print()
for run, name in RUNS:
    for group in ("popular", "hard"):
        gs = [a for a, g in apps if g == group]
        n_alive = sum(rows.get((run, a, "native"), {}).get("alive") == "yes" for a in gs)
        p_alive = sum(rows.get((run, a, "panpak"), {}).get("alive") == "yes" for a in gs)
        p_win = sum(state(rows.get((run, a, "panpak"))).startswith("window") for a in gs)
        n_win = sum(state(rows.get((run, a, "native"))).startswith("window") for a in gs)
        below = [a for a in gs if rows.get((run, a, "native"), {}).get("alive") == "yes" and rows.get((run, a, "panpak"), {}).get("alive") != "yes"]
        print(f"{name} {group} ({len(gs)}): native alive {n_alive} (window {n_win}), Panpak alive {p_alive} (window {p_win}); below native: {' '.join(below) or 'none'}")
