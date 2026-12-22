#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Fedora 45 KDE, part 3, after a restart and the automatic login: did the session manager run the restart command of V1?
set -u
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
run date -Is
run uptime
run ls -la --time-style=full-iso $HOME/DN6-PROOF-H0 $HOME/DN6-PROOF-V1 $HOME/DN6-PROOF-V2
[ -f $HOME/DN6-PROOF-V1 ] && { echo '$ cat ~/DN6-PROOF-V1'; cat $HOME/DN6-PROOF-V1; }
echo '$ is any Panpak process running? (ps, read only)'
ps -eo pid,args | grep -E '[p]anpak-stub|[.]local/share/panpak|[i]cev.py' || echo "(none)"
