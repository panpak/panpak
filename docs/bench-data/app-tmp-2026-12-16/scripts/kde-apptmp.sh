#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Fedora 45 KDE (snapshot base-kde-sudo): M1 and M4 in the view after the shared /tmp of each app (branch view/app-tmp, 2c0cd05). (docs/bench-data/app-tmp-2026-12-16)
# common.sh: docs/bench-data/noview-converted-2026-12-15/scripts/common.sh.
# Writes only under ~/panpak-bench/nv; stops only the process groups it started.
source ~/panpak-bench/nv/common.sh
B=$W/bin-2c0cd05
APP=org.panpaktest.LibreOffice
step "system"
run date -Is; run uname -r; cat /etc/fedora-release; abi
run rpm -q libreoffice-core plasma-workspace kwin libxcb
(cd $B && sha256sum panpak panpak-stub; cat COMMIT)
session_env plasmashell
count() { echo "soffice.bin processes: $(ps -eo args | grep -c '[s]office.bin')"; ps -eo pid,sid,args | grep '[s]office.bin' | cut -c1-160; }
windows() { # the windows of LibreOffice, from KWin (a script that prints them in the journal of the session)
  local js=$W/kwin-list.js since id
  echo 'for (const w of workspace.windowList()) { if (/office/i.test(w.resourceClass + " " + w.resourceName)) print("window: " + w.resourceClass + " | " + w.caption + " | pid " + w.pid); }' > $js
  since=$(date '+%Y-%m-%d %H:%M:%S'); sleep 1
  id=$(dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript string:$js string:panpak-list-$RANDOM | awk '/int32/ {print $2}')
  dbus-send --session --print-reply --dest=org.kde.KWin /Scripting/Script$id org.kde.kwin.Script.run > /dev/null 2>&1
  sleep 2
  dbus-send --session --print-reply --dest=org.kde.KWin /Scripting/Script$id org.kde.kwin.Script.stop > /dev/null 2>&1
  echo "--- windows of LibreOffice (KWin script $id)"
  journalctl --user -b --since "$since" -o cat 2>/dev/null | grep -o 'window: .*' | sort -u
}
shared() { echo "--- the shared /tmp of the app, from the host"; ls -la /dev/shm/panpak-$U-tmp 2>&1 | head -5; ls -la /dev/shm/panpak-$U-tmp/$APP 2>&1 | head -12; }

newhome $B $W/h1
step "LibreOffice of the system in a package (no permission), installed"
mkdir -p $W/tree-$APP/bin
printf '#!/bin/sh\nexec /usr/bin/libreoffice "$@"\n' > $W/tree-$APP/bin/start; chmod 755 $W/tree-$APP/bin/start
pub=$(awk '/^key:/ {print $NF}' $W/h1/keygen.txt)
printf '[app]\nid = "%s"\nname = "LibreOffice test"\nversion = "1"\nentry = "bin/start"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n' $APP "$pub" > $W/tree-$APP/panpak.toml
P $B $W/h1 pack $W/tree-$APP --stub $B/panpak-stub --secret-file $W/h1/key -o $W/lo.panpak > $W/pack-lo.txt 2>&1; echo "[pack exit $?]"
P $B $W/h1 install --yes --trust-first-key --runtime $B/panpak-stub $W/lo.panpak 2>&1 | show_install
stubsum $W/h1
L=$W/h1/.local/bin/$APP

step "M1: a first start; after 30 s a second start (--writer) while the first runs"
setsid "${E[@]}" HOME=$W/h1 PATH=/usr/bin:/bin $L > $W/lo1.txt 2>&1 < /dev/null & LP1=$!
sleep 30; count
P1=$(pgrep -x soffice.bin | head -1)
echo "--- /tmp of the first copy (/proc/$P1/root/tmp), from the host"; ls -la /proc/$P1/root/tmp 2>&1 | head -10
echo "--- the mount of /tmp in the view of the first copy"; grep -E ' /tmp ' /proc/$P1/mountinfo | cut -c1-200
shared
t0=$(date +%s%N)
setsid "${E[@]}" HOME=$W/h1 PATH=/usr/bin:/bin $L --writer > $W/lo2.txt 2>&1 < /dev/null & LP2=$!
for i in $(seq 1 40); do kill -0 $LP2 2>/dev/null || break; sleep 1; done
if kill -0 $LP2 2>/dev/null; then echo "second start still running after 40 s"; else wait $LP2; rc=$?; echo "second start ended after $(( ($(date +%s%N) - t0) / 1000000 )) ms, exit $rc"; fi
sleep 5; count; windows

step "M4: a third start with a document of the app's home outside the granted folders, while the first runs"
echo "a letter outside the granted folders" > $W/h1/Documenti/m4-letter.txt
t0=$(date +%s%N)
setsid "${E[@]}" HOME=$W/h1 PATH=/usr/bin:/bin $L $W/h1/Documenti/m4-letter.txt > $W/lo3.txt 2>&1 < /dev/null & LP3=$!
for i in $(seq 1 40); do kill -0 $LP3 2>/dev/null || break; sleep 1; done
if kill -0 $LP3 2>/dev/null; then echo "third start still running after 40 s"; else wait $LP3; rc=$?; echo "third start ended after $(( ($(date +%s%N) - t0) / 1000000 )) ms, exit $rc"; fi
sleep 8; count; windows
echo "--- files of the first copy that name the letter"; ls -l /proc/$P1/fd 2>/dev/null | grep -i m4-letter | cut -c40-220
for f in lo1 lo2 lo3; do echo "--- $f output"; head -8 $W/$f.txt | cut -c1-220; done

step "end: the process groups started here get TERM, then the last copy should empty the shared /tmp"
for g in $LP3 $LP2 $LP1; do kill -TERM -- -$g 2>/dev/null; done
for i in $(seq 1 30); do [ "$(ps -eo args | grep -c '[s]office.bin')" = 0 ] && break; sleep 1; done
count; sleep 3; shared
for g in $LP3 $LP2 $LP1; do kill -KILL -- -$g 2>/dev/null; done; sleep 1; count
