#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Test of 15/12, second round: a descriptor of the sandbox helper passed to another account, the same entry on the file as a remedy, the
# folder with mode 0700, the remedy kept by a package update, and the install script of the manual test with Brave. Runs in ~/panpak-bench/acl.
set -u
export LC_ALL=C
cd ~/panpak-bench/acl || exit 1
S="sudo -n"; H=/usr/libexec/panpak/sandbox-helper; F=/usr/libexec/panpak
U() { systemd-run --user --quiet --pipe --wait --collect "$@"; }
step() { echo; echo "===== $*"; }
show() { ls -ld $F; getfacl -p $F 2>&1 | grep -E '^(user|group|mask|other)'; ls -l $H 2>&1; getfacl -p $H 2>&1 | grep -E '^(user|group|mask|other)'; }
pass() { # the user's old session opens and sends, the account other receives and executes
  echo "\$ [user -> other] descriptor passed, execveat"
  U -p WorkingDirectory=/tmp python3 /tmp/fdpass.py send $H "pp$1" & sp=$!
  sleep 1; $S -u other sh -c "cd /tmp; python3 /tmp/fdpass.py recv pp$1 --version; echo \"  -> rc=\$?\"" 2>&1; wait $sp; }
own() { echo "\$ [user, old session] helper --version"; U sh -c "$H --version; echo \"  -> rc=\$?\"" 2>&1; }
direct() { echo "\$ [other] helper --version"; $S -u other sh -c "$H --version; echo \"  -> rc=\$?\"" 2>&1; }
keep() { echo "\$ [user, old session] descriptor kept while the entry is removed ($1)"
  U -p WorkingDirectory=/tmp python3 /tmp/fdpass.py keep $H 4 --version & kp=$!
  sleep 2; $S setfacl -x u:$USER $F; [ "$1" = both ] && $S setfacl -x u:$USER $H; echo "  entry removed"; wait $kp; echo "  -> rc=$?"
  $S setfacl -m u:$USER:x $F; [ "$1" = both ] && $S setfacl -m u:$USER:x $H; true; }
cp fdpass.py /tmp/fdpass.py; chmod 0644 /tmp/fdpass.py

step "R0 $(date -Is)"; grep -E '^VERSION=' /etc/os-release; uname -r; findmnt -no FSTYPE -T /usr; command -v newgrp sg || echo "newgrp, sg: absent"
$S useradd -m -s /bin/bash other && echo "  account other created"

step "R1 the form of the specification: folder 0750 with the entry, file 0755"
$S apt-get install -y -q ./panpak-acltest_1_amd64.deb >/dev/null 2>&1; echo "  installed rc=$?"
$S setfacl -m u:$USER:x $F; show; own; direct; pass 1; keep folder

step "R2 the remedy: the same entry on the file, file 0750"
$S chmod 0750 $H; $S setfacl -m u:$USER:x $H; show; own; direct; pass 2; keep both

step "R3 folder 0700 before the entry"
$S setfacl -b $F; $S chmod 0700 $F; $S setfacl -m u:$USER:x $F; show; own
echo "\$ [a member of group root] ls the folder"; $S useradd -M -N -g root -s /bin/sh rootgroup; $S -u rootgroup ls $F 2>&1; echo "  -> rc=$?"

step "R4 update with dpkg: the package ships the file 0750 and its postinst copies the ACL of the folder to the file"
$S apt-get install -y -q ./panpak-acltest_4_amd64.deb >/dev/null 2>&1; echo "  installed rc=$?"; show; own; direct; pass 4
echo "  postinst lines:"; dpkg-deb -I ./panpak-acltest_4_amd64.deb postinst

step "R5 the manual install script, from nothing, and Brave in the old session"
$S apt-get purge -y -q panpak-acltest >/dev/null 2>&1; ls -ld $F 2>&1
$S bash ~/panpak-bench/kt/install-helper-acl.sh ~/panpak-bench/kt/bin $USER 2>&1
( cd ~/panpak-bench/kt && python3 kt.py setup 2>&1 | tail -4 )
U -p RuntimeMaxSec=300 -E KT_DEBUG=1 -p WorkingDirectory=$HOME/panpak-bench/kt python3 kt.py run brave panpak 2>&1 | grep -E 'devtools up|video playing|chrome://sandbox|stub running|exit status|label .*bwrap' | cut -c1-300 | head -12
grep -E 'E20|own sandbox' ~/panpak-bench/kt/logs/brave-panpak.stderr | head -3 | cut -c1-200
direct
step "R6 the removal script"
$S bash ~/panpak-bench/kt/uninstall-helper-acl.sh 2>&1; find /var/cache/apparmor -name 'panpak*' 2>/dev/null
echo; echo "===== end $(date -Is)"
