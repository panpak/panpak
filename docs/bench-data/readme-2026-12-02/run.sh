#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# README PR (2026-12-02): the host rows of the README measured again on main ba52df6, the commands of the README, each in an isolated HOME or work folder,
# the background job of Panpak off (PANPAK_NO_BACKGROUND=1, as the harness, startup_budget.py and public_bench.py set it). Each step waits for a 1-minute
# load under 0.5 (LC_ALL=C) and writes it. Time to window: two --full runs of the harness (5 counted starts each, 10 per app).
export LC_ALL=C
export PANPAK_NO_BACKGROUND=1
W=<work>/wt-readme-ba52df6
R=<work>/results/readme-2-12
S=<work>/scratch/readme-2-12
mkdir -p $S
cd $W
quiet() { local k; for k in $(seq 1 180); do awk '{exit !($1<0.5)}' /proc/loadavg && break; sleep 10; done; echo "load before $1: $(cat /proc/loadavg) at $(date '+%F %T %Z')" >> $R/loads.txt; }
{ echo "main $(git log --oneline -1)"; echo "tree changes: $(git status --short | wc -l)"; sha256sum target/x86_64-unknown-linux-musl/release/panpak target/x86_64-unknown-linux-musl/release/panpak-stub | sed "s|$W/||"; } > $R/commit.txt
[ "$(git status --short | wc -l)" = 0 ] || { echo "dirty tree: stop" >> $R/commit.txt; exit 1; }
quiet budget-nobus; timeout 1800 python3 tests/startup_budget.py --runs 40 --advisory --work $S/b1 > $R/budget-nobus.txt 2>&1; echo "rc=$?" >> $R/budget-nobus.txt
quiet budget-terminal; timeout 1800 python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/b2 > $R/budget-terminal.txt 2>&1; echo "rc=$?" >> $R/budget-terminal.txt
quiet budget-menu; timeout 1800 systemd-run --user --scope --unit app-panpak.org.example.budget-00002c12.scope python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/b3 > $R/budget-menu.txt 2>&1; echo "rc=$?" >> $R/budget-menu.txt
quiet inputs; timeout 3600 python3 bench/inputs.py fetch > $R/inputs-fetch.txt 2>&1; echo "rc=$?" >> $R/inputs-fetch.txt
quiet public-start; timeout 3600 python3 bench/public_bench.py start --out $R > $R/public-start.txt 2>&1; echo "rc=$?" >> $R/public-start.txt
quiet harness-source-1; timeout 7200 python3 tests/apps/run.py --apps tests/apps/apps.example.toml --full --group source --work $S/harness-source --json $R/harness-source-1.json > $R/harness-source-1.txt 2>&1; echo "rc=$?" >> $R/harness-source-1.txt
quiet harness-source-2; timeout 7200 python3 tests/apps/run.py --apps tests/apps/apps.example.toml --full --group source --work $S/harness-source --json $R/harness-source-2.json > $R/harness-source-2.txt 2>&1; echo "rc=$?" >> $R/harness-source-2.txt
quiet harness-neovim; timeout 3600 python3 tests/apps/run.py --apps <work>/apps/apps.toml --full --work $S/harness-neovim --json $R/harness-neovim.json neovim > $R/harness-neovim.txt 2>&1; echo "rc=$?" >> $R/harness-neovim.txt
echo "done $(date '+%F %T %Z')" >> $R/loads.txt
