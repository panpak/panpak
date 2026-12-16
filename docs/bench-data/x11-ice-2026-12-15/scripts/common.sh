# SPDX-License-Identifier: MIT OR Apache-2.0
# Shared functions of docs/bench-data/x11-ice-2026-12-15 (sourced by the scripts). Deletes nothing outside ~/panpak-bench/dn6 of the VM.
set -u
cd ~/panpak-bench/dn6
W=$PWD; B=$W/bin; U=$(id -u); RT=/run/user/$U; H=$W/home
step() { echo; echo "===== $*"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
abi() { python3 -c 'import ctypes;l=ctypes.CDLL(None);l.syscall.restype=ctypes.c_long;print("landlock ABI:",l.syscall(444,None,ctypes.c_size_t(0),ctypes.c_uint32(1)))'; }
session_env() { # $1: the process of the desktop whose environment the apps get (as an app started from the menu)
  local p; p=$(pgrep -u $U -x "$1" | head -1)
  E=(env -i)
  mapfile -d '' SE < /proc/$p/environ
  for v in "${SE[@]}"; do case "$v" in HOME=*|PATH=*) ;; *) E+=("$v");; esac; done
  HOSTX=(env DISPLAY=$(tr '\0' '\n' < /proc/$p/environ | sed -n 's/^DISPLAY=//p') XAUTHORITY=$(tr '\0' '\n' < /proc/$p/environ | sed -n 's/^XAUTHORITY=//p'))
  echo "environment of the apps: the one of $1 (pid $p), HOME and PATH replaced; X for the checks: ${HOSTX[*]}"
  export DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus XDG_RUNTIME_DIR=$RT
}
P() { "${E[@]}" HOME=$H PATH=/usr/bin:/bin $B/panpak "$@"; }
setup_home() { mkdir -p $H; P keygen -o $H/key > $H/keygen.txt 2>&1; echo "[keygen exit $?]"; }
mkpkg() { # id, entry text, then permission lines
  local id=$1 entry=$2; shift 2
  local t=$W/tree-$id; mkdir -p $t/bin
  cp $W/xwrap.py $W/icev.py $t/bin/; printf '%s\n' "$entry" > $t/bin/start; chmod 755 $t/bin/start $t/bin/*.py
  local pub; pub=$(awk '/^key:/ {print $NF}' $H/keygen.txt)
  { printf '[app]\nid = "%s"\nname = "%s"\nversion = "1"\nentry = "bin/start"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n[permissions]\n' $id $id "$pub"; printf '%s\n' "$@"; } > $t/panpak.toml
  echo "--- $id: permissions: $*; entry: $(tail -1 $t/bin/start)"
  P pack $t --stub $B/panpak-stub --secret-file $H/key -o $W/$id.panpak > $W/pack-$id.txt 2>&1; echo "[pack exit $?]"
  P install --yes --trust-first-key --runtime $B/panpak-stub $W/$id.panpak 2>&1 | grep -E '^(installed|PANPAK|panpak: error|isolation layers|session bus|WARNING)' | cut -c1-200
}
W_ENTRY='d=$(dirname "$(readlink -f "$0")")'
# One GUI case: start the app, wait, look for its window on the X server of the session, end the process group, show its stderr.
gui_case() { # tag id case window-pattern
  local tag=$1 id=$2 c=$3 pat=$4 pid
  setsid "${E[@]}" HOME=$H PATH=/usr/bin:/bin $H/.local/bin/$id $c > $W/out-$tag.txt 2>&1 < /dev/null &
  pid=$!
  sleep 9
  local win; win=$("${HOSTX[@]}" xwininfo -root -tree 2>/dev/null | grep -i -E "$pat" | grep -v -i 'has no name' | head -2 | sed 's/^ *//' | cut -c1-110)
  echo "$tag: window on the X server: ${win:-none}"
  kill -TERM -- -$pid 2>/dev/null; sleep 2
  for p in $(pgrep -u $U -f "$5"); do echo "  left over: $p $(tr '\0' ' ' < /proc/$p/cmdline | cut -c1-80) -> kill $p"; kill $p; done
  sed 's/^/  | /' $W/out-$tag.txt | grep -v -E '^  \| *$' | head -8 | cut -c1-200
}
xcb_case() { # tag id case
  local tag=$1 id=$2 c=$3
  timeout 30 "${E[@]}" HOME=$H PATH=/usr/bin:/bin $H/.local/bin/$id $c > $W/out-$tag.txt 2>&1 < /dev/null
  local rc=$?
  echo "$tag: exit $rc; $(grep -c 'Window id' $W/out-$tag.txt) line(s) 'Window id'"
  sed 's/^/  | /' $W/out-$tag.txt | grep -E 'xwrap|xwininfo|Window id|error|rror|panpak:' | head -8 | cut -c1-200
}
