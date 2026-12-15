#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Removes what install-helper-acl.sh put on the system (the ACL goes with the folder). Run as: sudo bash uninstall-helper-acl.sh
set -uo pipefail
[ "$(id -u)" = 0 ] || { echo "run it with sudo" >&2; exit 1; }
apparmor_parser -R /etc/apparmor.d/panpak-sandbox-helper
rm -f /etc/apparmor.d/panpak-sandbox-helper /usr/libexec/panpak/sandbox-helper
rmdir /usr/libexec/panpak
find /var/cache/apparmor -name panpak-sandbox-helper -type f -print -delete
ls -ld /usr/libexec/panpak /etc/apparmor.d/panpak-sandbox-helper 2>&1
echo "removed"
