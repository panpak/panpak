#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Fedora 45 KDE, part 1: the system, the packages, and D-N6 b (scope of abstract sockets + DISPLAY as a path) with and without the view.
source ~/panpak-bench/dn6/common.sh
step "system"
run date -Is; run uname -r; run sh -c '. /etc/os-release; echo "$PRETTY_NAME"'; abi
run rpm -q kernel plasma-workspace libICE libSM libxcb libX11 qt6-qtbase gtk4 gtk3 zenity kwrite xwininfo bubblewrap
run cat /proc/sys/user/max_user_namespaces
(cd $B && sha256sum panpak panpak-stub && cat COMMIT); sha256sum $W/xwrap.py $W/icev.py
echo '$ ldd /usr/bin/xwininfo (a pure xcb program: no libX11)'; ldd /usr/bin/xwininfo | awk '{print $1}' | grep -E 'xcb|X11' | tr '\n' ' '; echo
session_env plasmashell
echo '$ abstract X and ICE sockets listening (/proc/net/unix)'; awk '$6=="01" && $8 ~ /^@\/tmp\/\.(X11|ICE)/ {print $8}' /proc/net/unix | sort -u
setup_home
mkpkg org.panpaktest.XQt "#!/bin/sh
$W_ENTRY
exec /usr/bin/python3 \"\$d/xwrap.py\" \"\$1\" env QT_QPA_PLATFORM=xcb /usr/bin/kwrite" 'x11 = true' 'network = true'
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
    gui_case kde-$v-qt-$c org.panpaktest.XQt $c 'kwrite' '/usr/bin/kwrite'
    gui_case kde-$v-gtk-$c org.panpaktest.XGtk $c 'DN6GTK' 'zenity --info --title=DN6GTK'
    xcb_case kde-$v-xcb-$c org.panpaktest.XXcb $c
  done
  [ $v = noview ] && run sudo -n sysctl -w user.max_user_namespaces=$ORIG
done
