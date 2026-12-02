#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# README PR, second part (2026-12-02): the fixed cost again with --csv (the rows of docs/bench-data/startup-budget.csv, the same build as run.sh) and the
# update size (bench/public_bench.py delta). The same worktree, background job off, a 1-minute load under 0.5 before each step.
export LC_ALL=C
export PANPAK_NO_BACKGROUND=1
W=<work>/wt-readme-ba52df6
R=<work>/results/readme-2-12
S=<work>/scratch/readme-2-12
cd $W
quiet() { local k; for k in $(seq 1 180); do awk '{exit !($1<0.5)}' /proc/loadavg && break; sleep 10; done; echo "load before $1: $(cat /proc/loadavg) at $(date '+%F %T %Z')" >> $R/loads.txt; }
[ "$(git status --short | wc -l)" = 0 ] || { echo "dirty tree: stop" >> $R/loads.txt; exit 1; }
C=$R/startup-budget-rows.csv
quiet budget-csv-nobus; timeout 1800 python3 tests/startup_budget.py --runs 40 --advisory --work $S/c1 --csv $C --label "main ba52df6, no D-Bus" > $R/budget-csv-nobus.txt 2>&1; echo "rc=$?" >> $R/budget-csv-nobus.txt
quiet budget-csv-terminal; timeout 1800 python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/c2 --csv $C --label "main ba52df6, D-Bus, from a terminal" > $R/budget-csv-terminal.txt 2>&1; echo "rc=$?" >> $R/budget-csv-terminal.txt
quiet budget-csv-menu; timeout 1800 systemd-run --user --scope --unit app-panpak.org.example.budget-00002c13.scope python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/c3 --csv $C --label "main ba52df6, D-Bus, from the menu" > $R/budget-csv-menu.txt 2>&1; echo "rc=$?" >> $R/budget-csv-menu.txt
quiet public-delta; timeout 3600 python3 bench/public_bench.py delta --out $R > $R/public-delta.txt 2>&1; echo "rc=$?" >> $R/public-delta.txt
echo "done part 2 $(date '+%F %T %Z')" >> $R/loads.txt
