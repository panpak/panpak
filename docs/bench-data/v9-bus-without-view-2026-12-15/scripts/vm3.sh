#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Third measurement on the VM: every socket under /run/user/UID and /tmp, from inside the sandbox without the view. Deletes nothing.
set -u
cd ~/panpak-bench/v9bus
W=$PWD; B=$W/bin; U=$(id -u); RT=/run/user/$U; ID=org.panpaktest.V9Socks
H=$W/home
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
E=(env -i PATH=/usr/bin:/bin HOME=$H XDG_RUNTIME_DIR=$RT DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus LANG=C.UTF-8)
mkdir -p $W/tree3/bin; cp $W/sockprobe.py $W/tree3/bin/probe; chmod 755 $W/tree3/bin/probe
PUB=$(awk '/^key:/ {print $NF}' $W/keygen.txt)
printf '[app]\nid = "%s"\nname = "V9 sockets probe"\nversion = "1"\nentry = "bin/probe"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n' "$ID" "$PUB" > $W/tree3/panpak.toml
run "${E[@]}" $B/panpak pack $W/tree3 --stub $B/panpak-stub --secret-file $W/key -o $W/sockprobe.panpak
ORIG=$(cat /proc/sys/user/max_user_namespaces)
run sudo -n sysctl -w user.max_user_namespaces=0
"${E[@]}" $B/panpak install --yes --trust-first-key --runtime $B/panpak-stub $W/sockprobe.panpak 2>&1 | grep -E '^(isolation layers|NOTE: no isolated view|session bus|installed)'
echo "\$ $H/.local/bin/$ID   (inside the sandbox, no view)"
"${E[@]}" $H/.local/bin/$ID 2>&1; echo "[exit $?]"
run sudo -n sysctl -w user.max_user_namespaces=$ORIG
echo "\$ python3 sockprobe.py   (control: host shell, outside the sandbox)"
python3 $W/sockprobe.py 2>&1; echo "[exit $?]"
