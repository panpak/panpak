#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# 2026-12-10, VM with sudo without password. Installs the door (/usr/libexec/panpak/door) and loads one profile file as
# /etc/apparmor.d/panpak-door (an install over the file before, never a deletion). No private copy of bwrap.
# Usage: profilo-door.sh <profile file> | profilo-door.sh --remove (apparmor_parser -R; the file stays, so a reboot loads it again)
set -euo pipefail
export LC_ALL=C
B=/home/user/panpak-bench/chiave
show() {
  for d in /sys/kernel/security/apparmor/policy/profiles/panpak-*; do
    [ -e "$d" ] && echo "loaded: $(cat $d/name) ($(cat $d/mode)) [$(basename $d)]"
  done
  ls /sys/kernel/security/apparmor/policy/profiles | grep -q '^panpak-' || echo "no profile named panpak-* loaded"
}
if [ "${1:-}" = "--remove" ]; then
  echo "+ sudo apparmor_parser -R /etc/apparmor.d/panpak-door"; sudo -n apparmor_parser -R /etc/apparmor.d/panpak-door
  show; exit 0
fi
P=$1
for c in \
  "install -d -o root -g root -m 0755 /usr/libexec/panpak" \
  "install -o root -g root -m 0755 $B/bin/door /usr/libexec/panpak/door" \
  "install -o root -g root -m 0644 $P /etc/apparmor.d/panpak-door" \
  "apparmor_parser -r /etc/apparmor.d/panpak-door"; do
  echo "+ sudo $c"
  sudo -n $c
done
ls -l /usr/libexec/panpak/door /etc/apparmor.d/panpak-door
sha256sum /usr/libexec/panpak/door /etc/apparmor.d/panpak-door
show
