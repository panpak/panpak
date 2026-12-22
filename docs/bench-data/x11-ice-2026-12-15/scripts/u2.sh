#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Ubuntu 24.04, D-N6 b again: gnome-shell has no DISPLAY in its environment (Xwayland on demand); an app started from the menu gets DISPLAY and
# XAUTHORITY from the environment of the systemd user manager, so they are taken from there. Packages of u1.sh, already installed.
source ~/panpak-bench/dn6/common.sh
session_env gnome-shell
SD=$(systemctl --user show-environment)
DSP=$(sed -n 's/^DISPLAY=//p' <<< "$SD"); XA=$(sed -n 's/^XAUTHORITY=//p' <<< "$SD")
echo "\$ systemctl --user show-environment: DISPLAY=$DSP XAUTHORITY=$XA"
E+=(DISPLAY=$DSP XAUTHORITY=$XA); HOSTX=(env DISPLAY=$DSP XAUTHORITY=$XA)
echo '$ the X server answers the host (control):'; "${HOSTX[@]}" xwininfo -root | grep 'Window id'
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
