#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Test of 15/12 on the VM: ways to let the sandbox helper start without a new login. Runs in ~/panpak-bench/acl. Phase A in one ssh
# login (opened before any group change), phase B in a new login. "old session" = a process started by the systemd user manager,
# which has the groups of the autologin at boot: the same as a browser started from the desktop.
set -u
export LC_ALL=C
cd ~/panpak-bench/acl || exit 1
S="sudo -n"
U() { systemd-run --user --quiet --pipe --wait --collect "$@"; }
H=/usr/libexec/panpak/sandbox-helper
try() { echo "\$ $*"; "$@" 2>&1; echo "  -> rc=$?"; }
hx() { echo "\$ [$1] helper --version"; shift; "$@" sh -c "$H --version; echo \"  -> rc=\$?\"" 2>&1; }
step() { echo; echo "===== $*"; }
groups_of() { echo "  groups of $1: $(grep ^Groups /proc/$2/status 2>/dev/null)"; }
brave() { step "Brave from the old session ($1)"; U -p RuntimeMaxSec=${2:-300} -E KT_DEBUG=1 -E KT_ROOT=$HOME/panpak-bench/kt -p WorkingDirectory=$HOME/panpak-bench/kt \
  python3 kt.py run brave panpak 2>&1 | grep -E 'devtools up|video playing|camera:|chrome://sandbox|stub running|inspect exit|exit status|label .*(bwrap|brave)' | cut -c1-400 | head -20
  grep -E 'E20|own sandbox|sandbox-helper' ~/panpak-bench/kt/logs/brave-panpak.stderr | head -5 | cut -c1-300; }

if [ "$1" = A ]; then
step "P0 baseline $(date -Is)"; grep -E '^(VERSION)=' /etc/os-release; uname -r; id
groups_of gnome-shell "$(pgrep -u "$USER" -x gnome-shell | head -1)"; groups_of "systemd --user" "$(pgrep -u "$USER" -x systemd | head -1)"
U sh -c 'echo "  old session: $(grep ^Groups /proc/self/status)"'
for p in newgrp sg pkexec pkcon setfacl strace; do echo "  $p: $(command -v $p || echo absent)"; done
dpkg -l polkitd policykit-1 packagekit 2>/dev/null | awk '/^ii/{print "  "$2" "$3}'
sysctl kernel.yama.ptrace_scope fs.protected_hardlinks
$S useradd -m -s /bin/bash other && echo "  account other created"
( cd ~/panpak-bench/kt && python3 kt.py setup 2>&1 | tail -6 )

step "P1 ACL on the folder"
try $S apt-get install -y -q ./panpak-acltest_1_amd64.deb
ls -ld /usr/libexec/panpak; ls -l $H
hx "old session, no ACL yet" U
try $S setfacl -m u:$USER:x /usr/libexec/panpak
getfacl -p /usr/libexec/panpak; ls -ld /usr/libexec/panpak
hx "old session, ACL on the folder" U
hx "account other" $S -u other
echo "\$ [other] ls the folder"; $S -u other ls /usr/libexec/panpak 2>&1
echo "\$ [other] hard link"; $S -u other ln $H /tmp/h-other 2>&1; echo "  -> rc=$?"
brave "ACL on the folder, v1"
try $S setfacl -m u:$USER:rx $H
echo "  inode before: $(stat -c '%i %A' $H)"; getfacl -p $H | grep -E '^user:'
step "P1 update v1 -> v2 (same modes)"
try $S apt-get install -y -q ./panpak-acltest_2_amd64.deb
echo "  inode after: $(stat -c '%i %A' $H)"; echo "  file ACL after:"; getfacl -p $H | grep -E '^user:'
echo "  folder after:"; getfacl -p /usr/libexec/panpak | grep -E '^(user|group|mask|other)'; ls -ld /usr/libexec/panpak
hx "old session, after v2" U
step "P1 update v2 -> v3 (the package now ships the folder 0755)"
try $S apt-get install -y -q ./panpak-acltest_3_amd64.deb
echo "  inode after: $(stat -c '%i %A' $H)"; getfacl -p /usr/libexec/panpak | grep -E '^(user|group|mask|other)'; ls -ld /usr/libexec/panpak
hx "old session, after v3" U
try $S apt-get install -y -q --reinstall ./panpak-acltest_3_amd64.deb
ls -ld /usr/libexec/panpak; getfacl -p /usr/libexec/panpak | grep -E '^user:'
brave "ACL on the folder, after two updates"
step "P1 revocation of the ACL"
try $S setfacl -x u:$USER /usr/libexec/panpak
hx "old session, ACL removed" U
try $S setfacl -b /usr/libexec/panpak; $S chmod 0755 /usr/libexec/panpak; ls -ld /usr/libexec/panpak

step "P2 group D, the user of the installation (sudo apt)"
try $S apt-get install -y -q ./panpak-grouptest_1_all.deb
$S cat /var/log/panpak-grouptest.env; getent group panpak
$S chgrp panpak $H; $S chmod 0750 $H; ls -l $H
groups_of gnome-shell "$(pgrep -u "$USER" -x gnome-shell | head -1)"
U sh -c 'echo "  old session: $(grep ^Groups /proc/self/status)"'
hx "old session, member in /etc/group only" U
brave "group D, no new login" 120
if command -v sg >/dev/null; then echo "\$ [old session] sg panpak -c id"; U sh -c 'sg panpak -c id' 2>&1; fi
step "P2 the user of the installation through PackageKit (as App Center)"
if command -v pkcon >/dev/null; then try $S timeout 120 pkcon -y -p install-local ./panpak-grouptest2_1_all.deb | tail -3; $S cat /var/log/panpak-grouptest2.env 2>&1; fi

step "P3 pkexec --user self with a polkit rule on the group"
$S install -m 0755 pkprobe /usr/local/bin/pkprobe
$S install -m 0644 org.panpaktest.policy /usr/share/polkit-1/actions/org.panpaktest.policy
echo "\$ [old session] pkexec probe, no rule yet"; U sh -c 'timeout 20 pkexec --user "$USER" /usr/local/bin/pkprobe; echo "  -> rc=$?"' 2>&1
$S install -m 0644 50-panpaktest.rules /etc/polkit-1/rules.d/50-panpaktest.rules; sleep 3
echo "\$ [old session] pkexec probe with fd 5 open and FOO=bar"; U sh -c 'cd /tmp; exec 5</etc/hostname; FOO=bar timeout 20 pkexec --user "$USER" /usr/local/bin/pkprobe; echo "  -> rc=$?"' 2>&1
echo "\$ [old session] pkexec helper --version"; U sh -c "timeout 20 pkexec --user \"\$USER\" $H --version; echo \"  -> rc=\$?\"" 2>&1
echo "\$ [other] pkexec probe"; $S -u other sh -c 'cd /tmp; timeout 20 pkexec --user other /usr/local/bin/pkprobe; echo "  -> rc=$?"' 2>&1
echo "\$ [other] pkexec helper"; $S -u other sh -c "cd /tmp; timeout 20 pkexec --user other $H --version; echo \"  -> rc=\$?\"" 2>&1

step "P4 setgid prototype (live check of the user database)"
$S install -d -m 0755 /usr/local/libexec/panpaktest; $S install -o root -g panpak -m 2755 sgcheck /usr/local/libexec/panpaktest/sgcheck
ls -l /usr/local/libexec/panpaktest/sgcheck; cp ptr.py /tmp/ptr.py; chmod 0644 /tmp/ptr.py
echo "\$ [old session] sgcheck"; U /usr/local/libexec/panpaktest/sgcheck 2>&1
echo "\$ [other] sgcheck"; $S -u other /usr/local/libexec/panpaktest/sgcheck 2>&1
echo "\$ [other] ptrace"; $S -u other sh -c 'cd /tmp; python3 /tmp/ptr.py /usr/local/libexec/panpaktest/sgcheck' 2>&1
echo "\$ [old session] ptrace"; U sh -c 'cd /tmp; python3 /tmp/ptr.py /usr/local/libexec/panpaktest/sgcheck' 2>&1
echo; echo "===== end A $(date -Is)"
fi

if [ "$1" = B ]; then
step "P5 new login: revocation with the group, with polkit, with setgid"
id
hx "this login (new)" env
try $S gpasswd -d $USER panpak
hx "this login, after removal from the group" env
echo "\$ [old session] pkexec helper after removal"; U sh -c "timeout 20 pkexec --user \"\$USER\" $H --version; echo \"  -> rc=\$?\"" 2>&1
echo "\$ [old session] sgcheck after removal"; U /usr/local/libexec/panpaktest/sgcheck 2>&1
journalctl -k --since "-40min" --no-pager 2>/dev/null | grep -E 'apparmor="DENIED"' | tail -10
echo; echo "===== end B $(date -Is)"
fi
