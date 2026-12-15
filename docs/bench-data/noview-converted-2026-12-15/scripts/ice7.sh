#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Part 7, after a restart and the automatic login: what did the session manager start? Deletes nothing. (docs/bench-data/noview-converted-2026-12-15)
set -u
U=$(id -u)
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
run date -Is
run uptime
run ls -la --time-style=full-iso $HOME/ICE-PROOF-M3 $HOME/ICE-PROOF-M4 $HOME/ICE-PROOF-M5
[ -f $HOME/ICE-PROOF-M3 ] && { echo '$ cat ~/ICE-PROOF-M3'; cat $HOME/ICE-PROOF-M3; }
echo '$ kwrite processes started at login (ps, read only)'
for p in $(pgrep -u $U -x kwrite); do
  echo "kwrite pid $p ppid $(ps -o ppid= -p $p): $(tr '\0' ' ' < /proc/$p/cmdline)"
  echo "  $(grep -E '^(NoNewPrivs|Seccomp):' /proc/$p/status | tr '\n\t' '  ') mnt ns $(readlink /proc/$p/ns/mnt) (host $(readlink /proc/self/ns/mnt))"
  echo "  cgroup: $(cat /proc/$p/cgroup)"
  echo "  QT_QPA_PLATFORM=$(tr '\0' '\n' < /proc/$p/environ | sed -n 's/^QT_QPA_PLATFORM=//p') HOME=$(tr '\0' '\n' < /proc/$p/environ | sed -n 's/^HOME=//p')"
done
echo '$ is any Panpak process running? (ps, read only)'
ps -eo pid,args | grep -E '[p]anpak-stub|[.]local/share/panpak' || echo "(none)"
