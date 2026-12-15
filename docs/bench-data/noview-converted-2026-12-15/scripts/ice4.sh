#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Part 4 (second path): the user option "start with a manually saved session" (loginMode=restoreSavedSession), the menu action (docs/bench-data/noview-converted-2026-12-15)
# "Save Session" (D-Bus saveCurrentSession). Probe A2 without the view. Deletes nothing.
set -u
cd ~/panpak-bench/ice
W=$PWD; B=$W/bin; U=$(id -u); RT=/run/user/$U; ID=org.panpaktest.IceProbe; H=$W/home
export DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
run date -Is
PSH=$(pgrep -u $U -x plasmashell | head -1)
SM_ADDR=$(tr '\0' '\n' < /proc/$PSH/environ | sed -n 's/^SESSION_MANAGER=//p')
ICEA=$(tr '\0' '\n' < /proc/$PSH/environ | sed -n 's/^ICEAUTHORITY=//p')
echo "SESSION_MANAGER=$SM_ADDR ICEAUTHORITY=$ICEA"
E=(env -i PATH=/usr/bin:/bin HOME=$H XDG_RUNTIME_DIR=$RT DBUS_SESSION_BUS_ADDRESS=unix:path=$RT/bus LANG=C.UTF-8 SESSION_MANAGER=$SM_ADDR)
[ -n "$ICEA" ] && E+=(ICEAUTHORITY=$ICEA)
echo '$ the user option, as in System Settings > Session > "Start with a manually saved session"'
run kwriteconfig6 --file ksmserverrc --group General --key loginMode restoreSavedSession
run cat ~/.config/ksmserverrc
ORIG=$(cat /proc/sys/user/max_user_namespaces)
run sudo -n sysctl -w user.max_user_namespaces=0
setsid -f "${E[@]}" $H/.local/bin/$ID $HOME/ICE-PROOF-A2 0 stay A2 $HOME/ICE-PROOF-D2 > $W/probe-A2.out 2>&1 < /dev/null
sleep 5
run sudo -n sysctl -w user.max_user_namespaces=$ORIG
cat $W/probe-A2.out
echo '$ the menu action "Save Session": busctl --user call org.kde.ksmserver /KSMServer org.kde.KSMServerInterface saveCurrentSession'
busctl --user call org.kde.ksmserver /KSMServer org.kde.KSMServerInterface saveCurrentSession; echo "[exit $?]"
sleep 5
echo '--- probe A2 output after the save'; tail -4 $W/probe-A2.out
echo '$ the saved session: lines of ~/.config/ksmserverrc'
grep -n -E '^\[|restartCommand|discardCommand|program|restartStyleHint|count|userId|loginMode' ~/.config/ksmserverrc | cut -c1-300
run ls -la $HOME/ICE-PROOF-A2 $HOME/ICE-PROOF-D2
