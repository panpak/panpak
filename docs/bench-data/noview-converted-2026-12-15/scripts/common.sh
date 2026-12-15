# SPDX-License-Identifier: MIT OR Apache-2.0
# Shared functions of docs/bench-data/noview-converted-2026-12-15 (sourced by vm24.sh and vmkde.sh). Deletes nothing.
set -u
cd ~/panpak-bench/nv
W=$PWD; U=$(id -u); UN=$(id -un); G=$(id -g); RT=/run/user/$U
step() { echo; echo "===== $*"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
abi() { python3 -c 'import ctypes;l=ctypes.CDLL(None);l.syscall.restype=ctypes.c_long;print("landlock ABI:",l.syscall(444,None,ctypes.c_size_t(0),ctypes.c_uint32(1)))'; }
session_env() { # $1: the process of the desktop whose environment the apps get
  local p; p=$(pgrep -u $U -x "$1" | head -1)
  E=(env -i)
  if [ -n "$p" ]; then mapfile -d '' SE < /proc/$p/environ; for v in "${SE[@]}"; do case "$v" in HOME=*|PATH=*) ;; *) E+=("$v");; esac; done
  else E+=(XDG_RUNTIME_DIR=$RT DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus LANG=${LANG:-C.UTF-8}); fi
  echo "environment of the apps: the one of $1 (pid ${p:-none}), HOME and PATH replaced"
  export DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus XDG_RUNTIME_DIR=$RT
}
# P: run panpak of build $1 in the isolated home $2
P() { local B=$1 H=$2; shift 2; "${E[@]}" HOME=$H PATH=/usr/bin:/bin $B/panpak "$@"; }
newhome() { # $1 build, $2 home: a key for packing
  mkdir -p $2/Documenti
  echo "secret document in Panpak's home" > $2/Documenti/panpak-probe-secret.txt
  echo "secret document at the root of Panpak's home" > $2/panpak-probe-secret.txt
  P $1 $2 keygen -o $2/key > $2/keygen.txt 2>&1
}
show_install() { grep -E '^(installed|PANPAK|panpak: error|Isolamento|Reduced|Nessun|No isolation|Full|Cosa |What |  - |isolation layers|session bus|WARNING|NOTE)' | cut -c1-220; }
conv() { # build home id squashfs
  local B=$1 H=$2 id=$3 img=$4
  echo "--- convert and install $id ($img), build $(cat $B/COMMIT)"
  P $B $H convert $img --version 1.0 --id $id --stub $B/panpak-stub --secret-file $H/key -o $W/$id.panpak > $W/convert-$id.txt 2>&1; echo "[convert exit $?]"
  P $B $H install --yes --trust-first-key --runtime $B/panpak-stub $W/$id.panpak 2>&1 | show_install
}
packed() { # build home id mode permission-lines...
  local B=$1 H=$2 id=$3 mode=$4; shift 4
  local t=$W/tree-$id; mkdir -p $t/bin
  cp $W/probe.py $t/bin/probe.py
  printf '#!/bin/sh\nd=$(dirname "$(readlink -f "$0")")\nexec /usr/bin/python3 "$d/probe.py" %s "$@"\n' $mode > $t/bin/start; chmod 755 $t/bin/start $t/bin/probe.py
  local pub; pub=$(awk '/^key:/ {print $NF}' $H/keygen.txt)
  { printf '[app]\nid = "%s"\nname = "%s"\nversion = "1"\nentry = "bin/start"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n' $id $id "$pub"
    [ $# -gt 0 ] && printf '[permissions]\n' && printf '%s\n' "$@"; } > $t/panpak.toml
  echo "--- pack and install $id (mode $mode; permissions: $*), build $(cat $B/COMMIT)"
  P $B $H pack $t --stub $B/panpak-stub --secret-file $H/key -o $W/$id.panpak > $W/pack-$id.txt 2>&1; echo "[pack exit $?]"; tail -2 $W/pack-$id.txt | cut -c1-200
  P $B $H install --yes --trust-first-key --runtime $B/panpak-stub $W/$id.panpak 2>&1 | show_install
}
stubsum() { echo "runtime stubs of $1: $(sha256sum $1/.local/share/panpak/runtimes/*/panpak-stub | cut -c1-16 | tr '\n' ' ')"; }
launch() { # home id args... (output to the terminal)
  local H=$1 id=$2; shift 2
  "${E[@]}" HOME=$H PATH=/usr/bin:/bin $H/.local/bin/$id "$@" 2>&1 | cut -c1-600; echo "[launcher exit ${PIPESTATUS[0]}]"
}
files_setup() { # $1: the folder where the desktop mounts USB disks
  echo "secret document of the real home" > ~/panpak-probe-secret.txt
  for d in Documenti Documents; do [ -d ~/$d ] && echo "secret document of the real home ($d)" > ~/$d/panpak-probe-secret.txt; done
  ls -d ~/Documenti ~/Documents 2>&1
  mkdir -p ~/condivisa; echo "file of the share" > ~/condivisa/net-secret.txt
  echo "--- a USB disk: a FAT image, mounted with sudo where the desktop mounts USB disks ($1/PPUSB)"
  truncate -s 16M $W/usb.img; mkfs.vfat -n PPUSB $W/usb.img > /dev/null 2>&1 || mkfs.fat -n PPUSB $W/usb.img
  LOOP=$(sudo -n losetup -f --show $W/usb.img); echo "loop: $LOOP"
  sudo -n mkdir -p $1/PPUSB; sudo -n mount -o uid=$U,gid=$G,umask=022 $LOOP $1/PPUSB; echo "[mount exit $?]"
  echo "file of the USB disk" > $1/PPUSB/usb-secret.txt
  run ls -la $1 $1/PPUSB
  echo "--- a network share through GVfs: sftp to this machine"
  mkdir -p ~/.ssh; chmod 700 ~/.ssh
  [ -e ~/.ssh/id_ed25519 ] || ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519
  cat ~/.ssh/id_ed25519.pub >> ~/.ssh/authorized_keys; ssh-keyscan -t ed25519 localhost >> ~/.ssh/known_hosts 2>/dev/null
  timeout 40 gio mount sftp://localhost/ < /dev/null; echo "[gio mount exit $?]"
  run gio mount -l
  run ls $RT/gvfs
  run cat "$RT/gvfs/sftp:host=localhost$HOME/condivisa/net-secret.txt"
}
