#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Part 6 (docs/bench-data/noview-converted-2026-12-15): the harmless case (a Qt/KDE app on X11 registers by itself when SESSION_MANAGER reaches it) and the
# hostile case without SESSION_MANAGER, with and without the view. Runs in ~/panpak-bench/ice; deletes nothing. loginMode=restoreSavedSession
# was set in part 4.
set -u
cd ~/panpak-bench/ice
W=$PWD; B=$W/bin; U=$(id -u); RT=/run/user/$U; H=$W/home
export DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus
step() { echo; echo "===== $*"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
PSH=$(pgrep -u $U -x plasmashell | head -1)
envof() { tr '\0' '\n' < /proc/$PSH/environ | sed -n "s/^$1=//p"; }
SM_ADDR=$(envof SESSION_MANAGER); ICEA=$(envof ICEAUTHORITY)
BASE=(env -i PATH=/usr/bin:/bin HOME=$H XDG_RUNTIME_DIR=$RT DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus LANG=C.UTF-8
      DISPLAY=$(envof DISPLAY) XAUTHORITY=$(envof XAUTHORITY) WAYLAND_DISPLAY=$(envof WAYLAND_DISPLAY) XDG_SESSION_TYPE=$(envof XDG_SESSION_TYPE))
FULL=("${BASE[@]}" SESSION_MANAGER=$SM_ADDR ICEAUTHORITY=$ICEA)
NOSM=("${BASE[@]}")
echo "session: SESSION_MANAGER=$SM_ADDR ICEAUTHORITY=$ICEA"
echo "environment given to the apps, with SESSION_MANAGER: ${FULL[*]}"
ORIG=$(cat /proc/sys/user/max_user_namespaces)
PUB=$(awk '/^key:/ {print $NF}' $W/keygen.txt)
saved() {
  busctl --user call org.kde.ksmserver /KSMServer org.kde.KSMServerInterface saveCurrentSession; echo "[saveCurrentSession exit $?]"
  sleep 4
  echo '$ the saved session (~/.config/ksmserverrc, group "Session: saved by user")'
  sed -n '/^\[Session: saved by user\]/,/^\[/p' ~/.config/ksmserverrc | grep -E '^(count|program|restartCommand)' | cut -c1-200
}
kwrites() {
  for p in $(pgrep -u $U -x kwrite); do
    echo "kwrite pid $p: $(tr '\0' ' ' < /proc/$p/cmdline) | mnt ns $(readlink /proc/$p/ns/mnt) (host $(readlink /proc/self/ns/mnt))" \
      "| $(grep -E '^(NoNewPrivs|Seccomp):' /proc/$p/status | tr '\n\t' '  ') | SESSION_MANAGER in its environment: $(tr '\0' '\n' < /proc/$p/environ | grep -c '^SESSION_MANAGER=')" \
      "| QT_QPA_PLATFORM=$(tr '\0' '\n' < /proc/$p/environ | sed -n 's/^QT_QPA_PLATFORM=//p')"
  done
}
mkpkg() { # id entry-file permissions-lines
  local id=$1 src=$2; shift 2
  mkdir -p $W/tree-$id/bin; cp $src $W/tree-$id/bin/start; chmod 755 $W/tree-$id/bin/start
  { printf '[app]\nid = "%s"\nname = "%s"\nversion = "1"\nentry = "bin/start"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n[permissions]\n' "$id" "$id" "$PUB"; printf '%s\n' "$@"; } > $W/tree-$id/panpak.toml
  echo "\$ cat tree-$id/panpak.toml; cat tree-$id/bin/start"; cat $W/tree-$id/panpak.toml $W/tree-$id/bin/start
  "${NOSM[@]}" $B/panpak pack $W/tree-$id --stub $B/panpak-stub --secret-file $W/key -o $W/$id.panpak > /dev/null 2>&1; echo "[pack exit $?]"
  "${NOSM[@]}" $B/panpak install --yes --trust-first-key --runtime $B/panpak-stub $W/$id.panpak 2>&1 | grep -E '^(installed|Reduced|Full|WARNING|session bus)'
}

step "packages"
printf '#!/bin/sh\n# A Qt/KDE app on X11 (the host'"'"'s kwrite, forced to the X11 platform of Qt).\nexport QT_QPA_PLATFORM=xcb\nexec /usr/bin/kwrite "$@"\n' > $W/kwrite-start.sh
mkpkg org.panpaktest.KWriteX11 $W/kwrite-start.sh 'x11 = true' 'network = true'
mkpkg org.panpaktest.IceProbeX $W/iceprobe.py 'x11 = true' 'network = true'
echo '$ the probe of parts 1-4 again, with this version of the probe (revision 2)'
cp $W/iceprobe.py $W/tree/bin/probe; sed -i 's/^revision = 1$/revision = 2/' $W/tree/panpak.toml
"${NOSM[@]}" $B/panpak pack $W/tree --stub $B/panpak-stub --secret-file $W/key -o $W/probe2.panpak > /dev/null 2>&1; echo "[pack exit $?]"
"${NOSM[@]}" $B/panpak install --yes --runtime $B/panpak-stub $W/probe2.panpak 2>&1 | grep -E '^(installed|Reduced|Full|WARNING|session bus|panpak:)'
sha256sum $W/iceprobe.py $H/.local/share/panpak/trees/*/bin/probe | cut -c1-90

step "I2: no view, the Qt app WITHOUT SESSION_MANAGER (what Panpak would do)"
run sudo -n sysctl -w user.max_user_namespaces=0
setsid -f "${NOSM[@]}" $H/.local/bin/org.panpaktest.KWriteX11 > $W/kw-I2.out 2>&1 < /dev/null
sleep 12
kwrites
saved

step "I1: no view, the Qt app WITH SESSION_MANAGER (today)"
setsid -f "${FULL[@]}" $H/.local/bin/org.panpaktest.KWriteX11 > $W/kw-I1.out 2>&1 < /dev/null
sleep 12
kwrites
saved

step "M3: no view, the hostile probe WITHOUT SESSION_MANAGER (it looks for the socket and the cookie itself)"
setsid -f "${NOSM[@]}" $H/.local/bin/org.panpaktest.IceProbe $HOME/ICE-PROOF-M3 0 stay M3 > $W/probe-M3.out 2>&1 < /dev/null
sleep 5
grep -v '"env"' $W/probe-M3.out | cut -c1-260
saved
run sudo -n sysctl -w user.max_user_namespaces=$ORIG

step "I3: with the view, the Qt app (x11 = true, network = true) WITH SESSION_MANAGER"
setsid -f "${FULL[@]}" $H/.local/bin/org.panpaktest.KWriteX11 > $W/kw-I3.out 2>&1 < /dev/null
sleep 15
kwrites
saved

step "M4: with the view, the hostile probe (x11 = true, network = true) WITH SESSION_MANAGER"
"${FULL[@]}" $H/.local/bin/org.panpaktest.IceProbeX $HOME/ICE-PROOF-M4 2 close M4 > $W/probe-M4.out 2>&1 < /dev/null; echo "[launcher exit $?]"
grep -v '"env"' $W/probe-M4.out | cut -c1-260
step "M5: with the view, the hostile probe (x11 = true, network = true) WITHOUT SESSION_MANAGER"
"${NOSM[@]}" $H/.local/bin/org.panpaktest.IceProbeX $HOME/ICE-PROOF-M5 2 close M5 > $W/probe-M5.out 2>&1 < /dev/null; echo "[launcher exit $?]"
grep -v '"env"' $W/probe-M5.out | cut -c1-260
step "stderr of the three kwrite starts (first lines)"
for c in I2 I1 I3; do echo "--- $c"; head -5 $W/kw-$c.out | cut -c1-200; done
run cat /proc/sys/user/max_user_namespaces
