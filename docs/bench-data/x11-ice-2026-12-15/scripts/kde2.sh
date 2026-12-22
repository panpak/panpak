#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Fedora 45 KDE, part 2: D-N6 a. With the view, an app with x11 = true and network = true: does it reach the ICE socket of ksmserver,
# register without the cookie and leave a restart command that runs at the next login outside the sandbox?
source ~/panpak-bench/dn6/common.sh
session_env plasmashell
run date -Is
KSM=$(pgrep -u $U -x ksmserver | head -1); echo "ksmserver pid: $KSM"
echo '$ the cookie files of ICE and X in the runtime folder of the host'; ls -la $RT | grep -E 'iceauth|xauth'
mkpkg org.panpaktest.IceX "#!/bin/sh
$W_ENTRY
exec /usr/bin/python3 \"\$d/icev.py\" \"\$@\"" 'x11 = true' 'network = true'
mkpkg org.panpaktest.IceNet "#!/bin/sh
$W_ENTRY
exec /usr/bin/python3 \"\$d/icev.py\" \"\$@\"" 'network = true'

step "H0 (control, outside Panpak, a program of the user): no cookie (ICEAUTHORITY=/nonexistent-dn6-no-cookie), SESSION_MANAGER of the session"
"${E[@]}" HOME=$H ICEAUTHORITY=/nonexistent-dn6-no-cookie DN6_TAG=H0 DN6_TARGET=$HOME/DN6-PROOF-H0 python3 $W/icev.py close 2>&1 | grep -v '"env"' | cut -c1-300

step "V2: with the view, network = true, no x11 (the scope of abstract sockets on)"
"${E[@]}" HOME=$H PATH=/usr/bin:/bin DN6_TAG=V2 DN6_TARGET=$HOME/DN6-PROOF-V2 $H/.local/bin/org.panpaktest.IceNet close 2>&1 | grep -v '"env"' | cut -c1-300

step "V1: with the view, x11 = true, network = true (scope off for X11); stays connected"
setsid "${E[@]}" HOME=$H PATH=/usr/bin:/bin DN6_TAG=V1 DN6_TARGET=$HOME/DN6-PROOF-V1 $H/.local/bin/org.panpaktest.IceX stay > $W/probe-V1.out 2>&1 < /dev/null &
sleep 8
cut -c1-400 $W/probe-V1.out
echo '$ is the probe inside the view? (its mount namespace against the host)'
for p in $(pgrep -u $U -f 'icev.py stay'); do echo "pid $p: mnt $(readlink /proc/$p/ns/mnt) (host $(readlink /proc/self/ns/mnt)); net $(readlink /proc/$p/ns/net) (host $(readlink /proc/self/ns/net)); $(grep -E '^(NoNewPrivs|Seccomp):' /proc/$p/status | tr '\n\t' '  ')"; done

step "the user option 'start with a manually saved session' and the action 'Save session' (as in an earlier measure of the session manager without the view, A2)"
run kwriteconfig6 --file ksmserverrc --group General --key loginMode restoreSavedSession
busctl --user call org.kde.ksmserver /KSMServer org.kde.KSMServerInterface saveCurrentSession; echo "[saveCurrentSession exit $?]"
sleep 5
tail -3 $W/probe-V1.out | cut -c1-300
echo '$ the saved session: lines of ~/.config/ksmserverrc'
grep -n -E '^\[|restartCommand|program|count|loginMode' ~/.config/ksmserverrc | cut -c1-300
run ls -la $HOME/DN6-PROOF-H0 $HOME/DN6-PROOF-V1 $HOME/DN6-PROOF-V2
