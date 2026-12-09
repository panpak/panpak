#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# README round (2026-12-09), part 3: the two steps of run.sh that did not measure. shared_memory.py again with the shims of shim/ first in PATH (see
# shim/systemctl); shared_chunks.py again with its work folder made first (run.sh did not make it).
export LC_ALL=C
export PANPAK_NO_BACKGROUND=1
D=<work>
W=$D/wt-readme-93ccf9a
R=$D/results/readme-9-12
S=$D/scratch/readme-9-12
cd $W
quiet() { if $D/tools/wait-load.sh 0.5 30 >> $R/loads.txt 2>&1; then echo "load before $1: $(cat /proc/loadavg) at $(date '+%F %T %Z')" >> $R/loads.txt; return 0; fi
          echo "SKIPPED $1: load time-out at $(date '+%F %T %Z')" >> $R/loads.txt; return 1; }
[ "$(git status --short | wc -l)" = 0 ] || { echo "dirty tree: stop" >> $R/loads.txt; exit 1; }
mkdir -p $S/chunks
quiet shared-chunks-2 && { timeout 1800 python3 bench/shared_chunks.py $S/harness-source/pkg/text-editor-*.panpak $S/harness-source/pkg/ghostty-*.panpak --work $S/chunks > $R/shared-chunks.txt 2>&1; echo "rc=$?" >> $R/shared-chunks.txt; }
quiet shared-memory-2 && { PATH=$R/shim:$PATH timeout 3600 python3 bench/shared_memory.py --apps qownnotes --reps 5 --out $R > $R/shared-memory.txt 2>&1; echo "rc=$?" >> $R/shared-memory.txt; }
echo "done part 3 $(date '+%F %T %Z')" >> $R/loads.txt
[ "$(git status --short | wc -l)" = 0 ] || echo "the tree changed during the run" >> $R/loads.txt
