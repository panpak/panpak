#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Ubuntu 24.04, D-N6 b: the forms of DISPLAY that libxcb 1.15 accepts, with the scope of abstract sockets on (a program of the user, outside
# Panpak: the scope is the only thing that matters here). And every abstract socket listening on this desktop.
source ~/panpak-bench/dn6/common.sh
SD=$(systemctl --user show-environment); XA=$(sed -n 's/^XAUTHORITY=//p' <<< "$SD")
for d in ':0' 'unix:0' 'unix/:0' 'unix/unix:0' '/tmp/.X11-unix/X0' 'unix:/tmp/.X11-unix/X0'; do
  for c in A B; do
    r=$(env -i PATH=/usr/bin:/bin DISPLAY="$d" XAUTHORITY=$XA python3 $W/xwrap.py $c /usr/bin/xwininfo -root 2>&1 | grep -E 'Window id|error' | cut -c1-90)
    echo "DISPLAY='$d' case $c: $r"
  done
done
echo '$ every abstract Unix socket listening (/proc/net/unix, state 01)'; awk '$6=="01" && $8 ~ /^@/ {print $8}' /proc/net/unix | sort -u
