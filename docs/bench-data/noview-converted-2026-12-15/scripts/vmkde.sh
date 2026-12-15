#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Fedora 45 KDE (snapshot base-kde-sudo): 3b on Landlock V9 without the view; M1, M4 and M3 with the view. (docs/bench-data/noview-converted-2026-12-15)
source ~/panpak-bench/nv/common.sh
B6=$W/bin-6ee612b
shot() { spectacle -b -n -f -o $W/shots/$1.png > /dev/null 2>&1; echo "[screenshot $1: exit $?]"; }
mkdir -p $W/shots
step "system"
run date -Is; run uname -r; cat /etc/fedora-release; abi
run rpm -q libxcb xdpyinfo gvfs gvfs-fuse libreoffice-core plasma-workspace openssh-server
(cd $B6 && sha256sum panpak panpak-stub; cat COMMIT); sha256sum $W/probe.py $W/conv-files.squashfs
session_env plasmashell
ORIG=$(cat /proc/sys/user/max_user_namespaces)
step "packages missing for the measure, from the archive of Fedora (the VM is reverted at the end)"
command -v xdpyinfo > /dev/null || { sudo -n dnf -y -q install xdpyinfo > $W/dnf.txt 2>&1; echo "[dnf xdpyinfo exit $?]"; }
rpm -q gvfs-fuse > /dev/null || { sudo -n dnf -y -q install gvfs gvfs-fuse >> $W/dnf.txt 2>&1; echo "[dnf gvfs exit $?]"; }
run rpm -q xdpyinfo gvfs gvfs-fuse

step "the files: documents, a USB disk, a GVfs share"
files_setup /run/media/$UN

newhome $B6 $W/h6
step "3b on Landlock V9 (ABI above), without the view (user.max_user_namespaces=0): a converted app"
conv $B6 $W/h6 org.panpaktest.ConvFiles $W/conv-files.squashfs
stubsum $W/h6
run sudo -n sysctl -w user.max_user_namespaces=0
launch $W/h6 org.panpaktest.ConvFiles
step "M3 without the view: an app with x11 and network"
packed $B6 $W/h6 org.panpaktest.X11Net x11net 'x11 = true' 'network = true'
launch $W/h6 org.panpaktest.X11Net
run sudo -n sysctl -w user.max_user_namespaces=$ORIG

step "the same converted app with the view (control)"
launch $W/h6 org.panpaktest.ConvFiles
step "M3 with the view: the app with x11 and network"
launch $W/h6 org.panpaktest.X11Net
step "M3 with the view: an app with x11 and without network (control)"
packed $B6 $W/h6 org.panpaktest.X11Only x11net 'x11 = true'
launch $W/h6 org.panpaktest.X11Only

count() { echo "soffice.bin processes: $(ps -eo args | grep -c '[s]office.bin')"; ps -eo pid,sid,args | grep '[s]office.bin' | cut -c1-120; }
step "M1 with the view: LibreOffice of the system in a package, a second start while the first runs"
mkdir -p $W/tree-org.panpaktest.LibreOffice/bin
printf '#!/bin/sh\nexec /usr/bin/libreoffice "$@"\n' > $W/tree-org.panpaktest.LibreOffice/bin/start; chmod 755 $W/tree-org.panpaktest.LibreOffice/bin/start
pub=$(awk '/^key:/ {print $NF}' $W/h6/keygen.txt)
printf '[app]\nid = "org.panpaktest.LibreOffice"\nname = "LibreOffice test"\nversion = "1"\nentry = "bin/start"\n[release]\nrevision = 1\n[update]\nkey = "%s"\n' "$pub" > $W/tree-org.panpaktest.LibreOffice/panpak.toml
P $B6 $W/h6 pack $W/tree-org.panpaktest.LibreOffice --stub $B6/panpak-stub --secret-file $W/h6/key -o $W/lo.panpak > /dev/null 2>&1; echo "[pack exit $?]"
P $B6 $W/h6 install --yes --trust-first-key --runtime $B6/panpak-stub $W/lo.panpak 2>&1 | show_install
L=$W/h6/.local/bin/org.panpaktest.LibreOffice
setsid "${E[@]}" HOME=$W/h6 PATH=/usr/bin:/bin $L > $W/lo1.txt 2>&1 < /dev/null & LP1=$!
sleep 30; count
echo '--- sockets of soffice.bin (ss -xlp)'; ss -xlp 2>/dev/null | grep -E 'soffice' | cut -c1-200
echo '--- /tmp of the first copy, from the host'; P1=$(pgrep -x soffice.bin | head -1); ls -la /proc/$P1/root/tmp 2>&1 | head -8
shot M1-first
setsid "${E[@]}" HOME=$W/h6 PATH=/usr/bin:/bin $L --writer > $W/lo2.txt 2>&1 < /dev/null & LP2=$!
for i in $(seq 1 40); do kill -0 $LP2 2>/dev/null || break; sleep 1; done
if kill -0 $LP2 2>/dev/null; then echo "second start still running after 40 s"; else wait $LP2; echo "second start ended after ~$i s, exit $?"; fi
sleep 5; count; shot M1-second
step "M4 with the view, LibreOffice: a third start with a document outside the granted folders, while the others run"
echo "a letter outside the granted folders" > $W/h6/Documenti/m4-lettera.txt
setsid "${E[@]}" HOME=$W/h6 PATH=/usr/bin:/bin $L $W/h6/Documenti/m4-lettera.txt > $W/lo3.txt 2>&1 < /dev/null & LP3=$!
sleep 25; count; shot M4-lo
for f in lo1 lo2 lo3; do echo "--- $f output"; head -6 $W/$f.txt | cut -c1-200; done
for g in $LP3 $LP2 $LP1; do kill -TERM -- -$g 2>/dev/null; done; sleep 5; for g in $LP3 $LP2 $LP1; do kill -KILL -- -$g 2>/dev/null; done; sleep 2; count

step "M4 with the view, a probe: the first start waits; a second start gets a document outside the granted folders and writes the path it got in the app's home; the first tries to open it"
packed $B6 $W/h6 org.panpaktest.Mail mail
echo "a document outside the granted folders" > $W/h6/Documenti/m4-doc.txt
setsid "${E[@]}" HOME=$W/h6 PATH=/usr/bin:/bin $W/h6/.local/bin/org.panpaktest.Mail > $W/mail1.txt 2>&1 < /dev/null & MP=$!
sleep 6
launch $W/h6 org.panpaktest.Mail $W/h6/Documenti/m4-doc.txt
sleep 4; echo "--- the first start"; cat $W/mail1.txt | cut -c1-400
kill -TERM -- -$MP 2>/dev/null; sleep 2; kill -KILL -- -$MP 2>/dev/null

step "end"
timeout 20 gio mount -u sftp://localhost/ < /dev/null; echo "[gio unmount exit $?]"
sudo -n umount /run/media/$UN/PPUSB; echo "[umount exit $?]"; sudo -n losetup -d $LOOP; echo "[losetup -d exit $?]"
run cat /proc/sys/user/max_user_namespaces
