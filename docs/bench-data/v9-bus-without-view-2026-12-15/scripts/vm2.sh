#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Second measurement on the VM: X11 setup from inside the sandbox without the view. Deletes nothing.
set -u
cd ~/panpak-bench/v9bus
W=$PWD; B=$W/bin; U=$(id -u); RT=/run/user/$U; ID=org.panpaktest.V9X11
H=$W/home
step() { echo; echo "===== $*"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
E=(env -i PATH=/usr/bin:/bin HOME=$H XDG_RUNTIME_DIR=$RT DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus LANG=C.UTF-8)
step "the stub files of the isolated home"
run ls -l $H/.local/share/panpak/runtimes
run sha256sum $H/.local/share/panpak/runtimes/2/panpak-stub $H/.local/share/panpak/bin/panpak-stub $B/panpak-stub
step "X11 servers and cookies on the host (outside the sandbox)"
run ls -l /tmp/.X11-unix
run sh -c "ls -l $RT | grep -i xauth"
run sh -c 'ps -eo pid,args | grep "[X]wayland"'
step "package 2 (X11 probe)"
mkdir -p $W/tree2/bin; cp $W/x11probe.py $W/tree2/bin/probe; chmod 755 $W/tree2/bin/probe
PUB=$(awk '/^key:/ {print $NF}' $W/keygen.txt)
printf '[app]\nid = "%s"\nname = "V9 X11 probe"\nversion = "1"\nentry = "bin/probe"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n' "$ID" "$PUB" > $W/tree2/panpak.toml
run "${E[@]}" $B/panpak pack $W/tree2 --stub $B/panpak-stub --secret-file $W/key -o $W/x11probe.panpak
step "CASE 1 again: no isolated view (sudo sysctl -w user.max_user_namespaces=0)"
ORIG=$(cat /proc/sys/user/max_user_namespaces)
run sudo -n sysctl -w user.max_user_namespaces=0
run "${E[@]}" $B/panpak install --yes --trust-first-key --runtime $B/panpak-stub $W/x11probe.panpak
echo "\$ $H/.local/bin/$ID"
"${E[@]}" $H/.local/bin/$ID 2>&1; echo "[exit $?]"
run sudo -n sysctl -w user.max_user_namespaces=$ORIG
step "control: the same setup from outside the sandbox (host shell)"
run python3 $W/x11probe.py
