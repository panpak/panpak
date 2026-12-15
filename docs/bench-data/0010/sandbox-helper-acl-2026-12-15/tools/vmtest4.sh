#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Test of 15/12, fourth round: the form of the specification (folder 0700 and file 0700, the entry on both, mask --x), Brave
# from the old session, another account directly and with a descriptor, then the removal script.
set -u
export LC_ALL=C
cd ~/panpak-bench/acl || exit 1
S="sudo -n"; H=/usr/libexec/panpak/sandbox-helper
U() { systemd-run --user --quiet --pipe --wait --collect "$@"; }
cp fdpass.py /tmp/fdpass.py; chmod 0644 /tmp/fdpass.py
echo "===== $(date -Is)"; $S useradd -m -s /bin/bash other && echo "  account other created"
$S bash ~/panpak-bench/acl/install-helper-acl-0700.sh ~/panpak-bench/kt/bin $USER 2>&1
( cd ~/panpak-bench/kt && python3 kt.py setup 2>&1 | tail -4 )
U -p RuntimeMaxSec=300 -E KT_DEBUG=1 -p WorkingDirectory=$HOME/panpak-bench/kt python3 kt.py run brave panpak 2>&1 | grep -E 'devtools up|video playing|chrome://sandbox|stub running|exit status|label .*bwrap' | cut -c1-420 | head -12
grep -E 'E20|own sandbox' ~/panpak-bench/kt/logs/brave-panpak.stderr | head -3 | cut -c1-200
echo "\$ [other] helper --version"; $S -u other sh -c "$H --version; echo \"  -> rc=\$?\"" 2>&1
echo "\$ [user -> other] descriptor passed, execveat"
U -p WorkingDirectory=/tmp python3 /tmp/fdpass.py send $H pp3 & sp=$!
sleep 1; $S -u other sh -c "cd /tmp; python3 /tmp/fdpass.py recv pp3 --version; echo \"  -> rc=\$?\"" 2>&1; wait $sp
$S useradd -M -N -g root -s /bin/sh rootgroup
echo "\$ [user -> rootgroup] descriptor passed, execveat"
U -p WorkingDirectory=/tmp python3 /tmp/fdpass.py send $H pp4 & sp=$!
sleep 1; $S -u rootgroup sh -c "cd /tmp; python3 /tmp/fdpass.py recv pp4 --version; echo \"  -> rc=\$?\"" 2>&1; wait $sp
$S bash ~/panpak-bench/kt/uninstall-helper-acl.sh 2>&1; find /var/cache/apparmor -name 'panpak*' 2>/dev/null
echo "===== end $(date -Is)"
