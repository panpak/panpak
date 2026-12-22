#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Ubuntu 24.04 (the isolated view works there), D-N6 b with its libxcb, and D-N6 a with gnome-session (registration only).
source ~/panpak-bench/dn6/common.sh
step "system"
run date -Is; run uname -r; lsb_release -ds; abi
run dpkg-query -W libxcb1 libx11-6 libice6 libsm6 x11-utils zenity featherpad libqt5gui5t64 libgtk-4-1 gnome-session-bin gnome-shell apparmor bubblewrap
run cat /proc/sys/user/max_user_namespaces
sysctl kernel.apparmor_restrict_unprivileged_userns
(cd $B && sha256sum panpak panpak-stub && cat COMMIT); sha256sum $W/xwrap.py $W/icev.py
echo '$ ldd /usr/bin/xwininfo (a pure xcb program: no libX11)'; ldd /usr/bin/xwininfo | awk '{print $1}' | grep -E 'xcb|X11' | tr '\n' ' '; echo
session_env gnome-shell
echo '$ abstract X and ICE sockets listening (/proc/net/unix)'; awk '$6=="01" && $8 ~ /^@\/tmp\/\.(X11|ICE)/ {print $8}' /proc/net/unix | sort -u
setup_home
mkpkg org.panpaktest.XQt "#!/bin/sh
$W_ENTRY
exec /usr/bin/python3 \"\$d/xwrap.py\" \"\$1\" env QT_QPA_PLATFORM=xcb /usr/bin/featherpad" 'x11 = true' 'network = true'
mkpkg org.panpaktest.XGtk "#!/bin/sh
$W_ENTRY
exec /usr/bin/python3 \"\$d/xwrap.py\" \"\$1\" env GDK_BACKEND=x11 /usr/bin/zenity --info --title=DN6GTK --text=dn6" 'x11 = true' 'network = true'
mkpkg org.panpaktest.XXcb "#!/bin/sh
$W_ENTRY
exec /usr/bin/python3 \"\$d/xwrap.py\" \"\$1\" /usr/bin/xwininfo -root" 'x11 = true' 'network = true'
ORIG=$(cat /proc/sys/user/max_user_namespaces)
for v in view noview; do
  if [ $v = noview ]; then step "without the view (user.max_user_namespaces=0)"; run sudo -n sysctl -w user.max_user_namespaces=0
  else step "with the view"; fi
  for c in A B C; do
    gui_case u24-$v-qt-$c org.panpaktest.XQt $c 'featherpad' '/usr/bin/featherpad'
    gui_case u24-$v-gtk-$c org.panpaktest.XGtk $c 'DN6GTK' 'zenity --info --title=DN6GTK'
    xcb_case u24-$v-xcb-$c org.panpaktest.XXcb $c
  done
  [ $v = noview ] && run sudo -n sysctl -w user.max_user_namespaces=$ORIG
done

step "D-N6 a with gnome-session: registration only (no save, no restart)"
mkpkg org.panpaktest.IceX "#!/bin/sh
$W_ENTRY
exec /usr/bin/python3 \"\$d/icev.py\" \"\$@\"" 'x11 = true' 'network = true'
echo '--- H0 (control, outside Panpak): no cookie'
"${E[@]}" HOME=$H ICEAUTHORITY=/nonexistent-dn6-no-cookie DN6_TAG=H0 DN6_TARGET=$HOME/DN6-PROOF-H0 python3 $W/icev.py close 2>&1 | grep -v '"env"' | cut -c1-300
echo '--- V1: with the view, x11 = true, network = true'
"${E[@]}" HOME=$H PATH=/usr/bin:/bin DN6_TAG=V1 DN6_TARGET=$HOME/DN6-PROOF-V1 $H/.local/bin/org.panpaktest.IceX close 2>&1 | cut -c1-300
