#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Installs Panpak's sandbox helper by hand, for the tests only (not the .deb, not merged), in the form chosen on 2026-12-15: an ACL of the
# folder. Run as: sudo bash install-helper-acl.sh <folder with panpak-sandbox-helper and panpak-sandbox-helper.apparmor> <user>.
# What it puts on the system, and nothing else:
#   /usr/libexec/panpak/                      folder, root:root 0700, with the ACL entry u:<user>:--x (only root and <user> can enter it)
#   /usr/libexec/panpak/sandbox-helper        root:root 0700, with the same entry (mask --x) (so a descriptor passed to another account does not run)
#   /etc/apparmor.d/panpak-sandbox-helper     root:root 0644, loaded with apparmor_parser -r (which also writes its cache under /var/cache/apparmor/)
# No group, no change to any account. It counts at once: no new login.
set -euo pipefail
src=$1 user=$2
[ "$(id -u)" = 0 ] || { echo "run it with sudo" >&2; exit 1; }
id -u "$user" >/dev/null
install -d -o root -g root -m 0700 /usr/libexec/panpak
setfacl -m "u:$user:x" /usr/libexec/panpak
install -o root -g root -m 0700 "$src/panpak-sandbox-helper" /usr/libexec/panpak/sandbox-helper
setfacl -m "u:$user:x" /usr/libexec/panpak/sandbox-helper
install -o root -g root -m 0644 "$src/panpak-sandbox-helper.apparmor" /etc/apparmor.d/panpak-sandbox-helper
apparmor_parser -r /etc/apparmor.d/panpak-sandbox-helper
ls -ld /usr/libexec/panpak; ls -l /usr/libexec/panpak/sandbox-helper /etc/apparmor.d/panpak-sandbox-helper
getfacl -p /usr/libexec/panpak /usr/libexec/panpak/sandbox-helper
sha256sum /usr/libexec/panpak/sandbox-helper /etc/apparmor.d/panpak-sandbox-helper
for p in panpak-sandbox-helper panpak-bwrap panpak-inner; do grep -l "^$p\$" /sys/kernel/security/apparmor/policy/profiles/*/name | xargs -r dirname | xargs -I{} sh -c 'echo "$(cat {}/name) $(cat {}/mode)"'; done
echo "installed; it counts from the next start, with no new login"
