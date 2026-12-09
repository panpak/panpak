#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# README round (2026-12-09): every row of the README section "Measured numbers" measured again on main 93ccf9a, with the method of 2026-12-02
# (readme-2026-12-02/run.sh and run2.sh), each command in an isolated HOME or work folder, the background job of Panpak off. Before each step
# tools/wait-load.sh waits for a 1-minute load under 0.5 (30 min at most; a step whose wait ends in time-out is written and skipped).
# Added to 2026-12-02: the memory of two versions (2026-11-16 in the README), the chunks of two GTK 4 apps (2026-11-09) and two builds of one recipe.
export LC_ALL=C
export PANPAK_NO_BACKGROUND=1
D=<work>
W=$D/wt-readme-93ccf9a
R=$D/results/readme-9-12
S=$D/scratch/readme-9-12
cd $W
quiet() { if $D/tools/wait-load.sh 0.5 30 >> $R/loads.txt 2>&1; then echo "load before $1: $(cat /proc/loadavg) at $(date '+%F %T %Z')" >> $R/loads.txt; return 0; fi
          echo "SKIPPED $1: load time-out at $(date '+%F %T %Z')" >> $R/loads.txt; return 1; }
{ echo "main $(git log --oneline -1)"; echo "tree changes: $(git status --short | wc -l)"; sha256sum target/x86_64-unknown-linux-musl/release/panpak target/x86_64-unknown-linux-musl/release/panpak-stub | sed "s|$W/||"; } > $R/commit.txt
[ "$(git status --short | wc -l)" = 0 ] || { echo "dirty tree: stop" >> $R/commit.txt; exit 1; }
quiet budget-nobus && { timeout 1800 python3 tests/startup_budget.py --runs 40 --advisory --work $S/b1 > $R/budget-nobus.txt 2>&1; echo "rc=$?" >> $R/budget-nobus.txt; }
quiet budget-terminal && { timeout 1800 python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/b2 > $R/budget-terminal.txt 2>&1; echo "rc=$?" >> $R/budget-terminal.txt; }
quiet budget-menu && { timeout 1800 systemd-run --user --scope --unit app-panpak.org.example.budget-00009c12.scope python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/b3 > $R/budget-menu.txt 2>&1; echo "rc=$?" >> $R/budget-menu.txt; }
C=$R/startup-budget-rows.csv
quiet budget-csv-nobus && { timeout 1800 python3 tests/startup_budget.py --runs 40 --advisory --work $S/c1 --csv $C --label "main 93ccf9a, no D-Bus" > $R/budget-csv-nobus.txt 2>&1; echo "rc=$?" >> $R/budget-csv-nobus.txt; }
quiet budget-csv-terminal && { timeout 1800 python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/c2 --csv $C --label "main 93ccf9a, D-Bus, from a terminal" > $R/budget-csv-terminal.txt 2>&1; echo "rc=$?" >> $R/budget-csv-terminal.txt; }
quiet budget-csv-menu && { timeout 1800 systemd-run --user --scope --unit app-panpak.org.example.budget-00009c13.scope python3 tests/startup_budget.py --runs 40 --dbus --advisory --work $S/c3 --csv $C --label "main 93ccf9a, D-Bus, from the menu" > $R/budget-csv-menu.txt 2>&1; echo "rc=$?" >> $R/budget-csv-menu.txt; }
quiet inputs && { timeout 3600 python3 bench/inputs.py fetch > $R/inputs-fetch.txt 2>&1; echo "rc=$?" >> $R/inputs-fetch.txt; }
quiet public-start && { timeout 3600 python3 bench/public_bench.py start --out $R > $R/public-start.txt 2>&1; echo "rc=$?" >> $R/public-start.txt; }
quiet public-delta && { timeout 3600 python3 bench/public_bench.py delta --out $R > $R/public-delta.txt 2>&1; echo "rc=$?" >> $R/public-delta.txt; }
quiet harness-source-1 && { timeout 7200 python3 tests/apps/run.py --apps tests/apps/apps.example.toml --full --group source --work $S/harness-source --json $R/harness-source-1.json > $R/harness-source-1.txt 2>&1; echo "rc=$?" >> $R/harness-source-1.txt; }
quiet harness-source-2 && { timeout 7200 python3 tests/apps/run.py --apps tests/apps/apps.example.toml --full --group source --work $S/harness-source --json $R/harness-source-2.json > $R/harness-source-2.txt 2>&1; echo "rc=$?" >> $R/harness-source-2.txt; }
quiet harness-neovim && { timeout 3600 python3 tests/apps/run.py --apps $D/apps/apps.toml --full --work $S/harness-neovim --json $R/harness-neovim.json neovim > $R/harness-neovim.txt 2>&1; echo "rc=$?" >> $R/harness-neovim.txt; }
quiet shared-memory && { timeout 3600 python3 bench/shared_memory.py --apps qownnotes --reps 5 --out $R > $R/shared-memory.txt 2>&1; echo "rc=$?" >> $R/shared-memory.txt; }
quiet shared-chunks && { timeout 1800 python3 bench/shared_chunks.py $S/harness-source/pkg/text-editor-*.panpak $S/harness-source/pkg/ghostty-*.panpak --work $S/chunks > $R/shared-chunks.txt 2>&1; echo "rc=$?" >> $R/shared-chunks.txt; }
echo "done $(date '+%F %T %Z')" >> $R/loads.txt
[ "$(git status --short | wc -l)" = 0 ] || echo "the tree changed during the run" >> $R/loads.txt
