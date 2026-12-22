#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Measurement on the VM (docs/bench-data/v9-bus-without-view-2026-12-15). Runs in ~/panpak-bench/v9bus; deletes nothing.
set -u
cd ~/panpak-bench/v9bus
W=$PWD; B=$W/bin; U=$(id -u); RT=/run/user/$U; ID=org.panpaktest.V9Probe
H=$W/home
step() { echo; echo "===== $*"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
E=(env -i PATH=/usr/bin:/bin HOME=$H XDG_RUNTIME_DIR=$RT DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus LANG=C.UTF-8)

step "system"
run date -Is
run sh -c '. /etc/os-release; echo "$PRETTY_NAME"'
run uname -r
run cat /sys/kernel/security/lsm
echo '$ landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION) via syscall 444'
python3 -c 'import ctypes;l=ctypes.CDLL(None,use_errno=True);l.syscall.restype=ctypes.c_long;v=l.syscall(ctypes.c_long(444),ctypes.c_void_p(None),ctypes.c_size_t(0),ctypes.c_uint32(1));print("landlock ABI:",v,"errno:",ctypes.get_errno())'
run /usr/bin/bwrap --version
run cat /proc/sys/user/max_user_namespaces
ORIG=$(cat /proc/sys/user/max_user_namespaces)
run ls -l $RT/bus /tmp/.X11-unix
echo "host namespaces: user=$(readlink /proc/self/ns/user) mnt=$(readlink /proc/self/ns/mnt) net=$(readlink /proc/self/ns/net)"
(cd $B && run sha256sum panpak panpak-stub && cat COMMIT)

step "listeners on unlisted sockets, outside the sandbox"
for p in /tmp/panpak-v9probe.sock /var/tmp/panpak-v9probe.sock; do
  python3 -c '
import socket, sys
p = sys.argv[1]
s = socket.socket(socket.AF_UNIX); s.bind(p); s.listen(8)
while True:
    c, _ = s.accept(); c.sendall(("hello from " + p).encode()); c.close()
' "$p" &
  echo "listener $p pid $!"
  LPIDS="${LPIDS:-} $!"
done
sleep 1
run ls -l /tmp/panpak-v9probe.sock /var/tmp/panpak-v9probe.sock

step "package"
mkdir -p $H $W/tree/bin
cp $W/probe.py $W/tree/bin/probe; chmod 755 $W/tree/bin/probe
"${E[@]}" $B/panpak keygen -o $W/key > $W/keygen.txt 2>&1; cat $W/keygen.txt
PUB=$(awk '/^key:/ {print $NF}' $W/keygen.txt)
printf '[app]\nid = "%s"\nname = "V9 probe"\nversion = "1"\nentry = "bin/probe"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n' "$ID" "$PUB" > $W/tree/panpak.toml
run cat $W/tree/panpak.toml
run "${E[@]}" $B/panpak pack $W/tree --stub $B/panpak-stub --secret-file $W/key -o $W/probe.panpak

probe_run() {
  echo "\$ $H/.local/bin/$ID 6   (the app sleeps 6 s after the report)"
  "${E[@]}" $H/.local/bin/$ID 6 > $W/run-$1.out 2> $W/run-$1.err &
  LP=$!
  sleep 3
  echo "processes of the stub while the app runs (ps, read only):"
  ps -eo pid,ppid,args | grep '[p]anpak-stub' | tee $W/stubs-$1.txt
  for f in $(grep -o '/[^ ]*runtimes/[^ ]*/panpak-stub' $W/stubs-$1.txt | sort -u); do sha256sum "$f"; done
  wait $LP; echo "[launcher exit $?]"
  echo "--- stdout (report of the app)"; cat $W/run-$1.out
  echo "--- stderr"; cat $W/run-$1.err
}

step "CASE 1: no isolated view (sudo sysctl -w user.max_user_namespaces=0)"
run sudo -n sysctl -w user.max_user_namespaces=0
echo '$ /usr/bin/bwrap --unshare-user --ro-bind / / /usr/bin/true'
/usr/bin/bwrap --unshare-user --ro-bind / / /usr/bin/true 2>&1; echo "[exit $?]"
run "${E[@]}" $B/panpak install --yes --trust-first-key --runtime $B/panpak-stub $W/probe.panpak
run "${E[@]}" $B/panpak inspect $W/probe.panpak
echo '$ panpak doctor (lines on Landlock, the view, sockets and the bus)'
"${E[@]}" $B/panpak doctor 2>&1 | grep -E -i 'landlock|isolated view|local sockets|path sockets|D-Bus filter|WARNING'
probe_run noview

step "CASE 2 (control): the isolated view back (sysctl restored to $ORIG)"
run sudo -n sysctl -w user.max_user_namespaces=$ORIG
run "${E[@]}" $B/panpak inspect $W/probe.panpak
echo '$ panpak doctor (lines on Landlock, the view, sockets and the bus)'
"${E[@]}" $B/panpak doctor 2>&1 | grep -E -i 'landlock|isolated view|local sockets|path sockets|D-Bus filter|WARNING'
probe_run view

step "end"
for p in $LPIDS; do kill "$p"; done
echo "listeners stopped by pid:$LPIDS"
run cat /proc/sys/user/max_user_namespaces
