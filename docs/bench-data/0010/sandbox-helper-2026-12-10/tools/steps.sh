#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# The checks of the door, 2026-12-10, as the normal user (sudo only where written). Usage: porta.sh <step>
# Steps: f11 f1 f2 f4 f5 f8 f6 ptrace f10 boot. Each prints its commands, their output and the kernel log of AppArmor of its own time.
export LC_ALL=C
B=/home/user/panpak-bench/chiave
BL=$B/bin/blocco
M=$B/bin/mnt2
D=/usr/libexec/panpak/door
V="--ro-bind / / --proc /proc --dev /dev --tmpfs /tmp --tmpfs /mnt"
T0=$(date +%s); sleep 1
run() { echo "\$ $*"; "$@"; echo "[exit $?]"; }
klog() {
  sleep 1
  echo "=== kernel log (AppArmor, audit suppression) since the start of the step"
  journalctl -k --no-pager -o short-iso --since "@$T0" -g 'apparmor|suppressed' | sed -E 's/^.*audit\([0-9.:]+\): //' | cut -c1-260
}
case "$1" in
f11)
  run sysctl kernel.apparmor_restrict_unprivileged_userns kernel.apparmor_restrict_unprivileged_unconfined
  ;;
f1)
  run apparmor_parser -V
  run ls /etc/apparmor.d/abi/
  # PORTA_FILES: the profile files to check (default: the three of the first round); the first one is also compiled to a hash.
  FILES=${PORTA_FILES:-panpak-door panpak-door-ptrace-allow panpak-door-ptrace-none}
  for f in $FILES; do
    run apparmor_parser -Q -K --warn=all $B/apparmor/$f
  done
  F0=${FILES%% *}
  echo "\$ apparmor_parser -Q -K -S $F0 | sha256sum (compiled form)"; apparmor_parser -Q -K -S $B/apparmor/$F0 | sha256sum
  ;;
f2)
  echo "=== the door with a child that prints its label and status, and the host reading the bwrap process meanwhile"
  echo "\$ $D $V --unshare-user --unshare-pid --unshare-net /bin/sh -c '$BL calls > /dev/null; ... ; sleep 4' &"
  $D $V --unshare-user --unshare-pid --unshare-net /bin/sh -c "printf 'child '; cat /proc/self/attr/apparmor/current; grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/self/status; sleep 4" &
  P=$!
  sleep 1.5
  echo "--- host: the process $P (the door, now bwrap)"
  echo "exe: $(readlink /proc/$P/exe)"
  echo "label: $(cat /proc/$P/attr/apparmor/current)"
  grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/$P/status
  for c in $(cat /proc/$P/task/*/children); do
    echo "--- host: child $c ($(readlink /proc/$c/exe))"
    echo "label: $(cat /proc/$c/attr/apparmor/current)"
    grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/$c/status
    for g in $(cat /proc/$c/task/*/children 2>/dev/null); do
      echo "--- host: grandchild $g ($(readlink /proc/$g/exe))"
      echo "label: $(cat /proc/$g/attr/apparmor/current)"
      grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/$g/status
    done
  done
  wait $P; echo "[door exit $?]"
  echo "=== the same through /usr/bin/bwrap (no door), for comparison"
  /usr/bin/bwrap $V --unshare-user --unshare-pid --unshare-net /bin/sh -c "printf 'child '; cat /proc/self/attr/apparmor/current; grep -E 'NoNewPrivs|Seccomp' /proc/self/status; sleep 3" &
  P=$!; sleep 1.5
  echo "--- host: /usr/bin/bwrap $P label: $(cat /proc/$P/attr/apparmor/current)"; grep -E 'NoNewPrivs|Seccomp' /proc/$P/status
  wait $P; echo "[bwrap exit $?]"
  klog
  ;;
f4)
  echo "=== (b') the door, --unshare-user --unshare-net, then unshare -Urm --propagation unchanged: a new user and mount namespace"
  run $D $V --unshare-user --unshare-net /usr/bin/unshare -Urm --propagation unchanged /bin/sh -c "$BL calls; echo \"[blocco exit \$?]\"; $M /mnt; echo \"[mnt2 exit \$?]\"; mount -t tmpfs none /mnt; echo \"[mount -t tmpfs: exit \$?]\"; umount /mnt; echo \"[umount /mnt: exit \$?]\""
  echo "=== (a) the door, --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL, --tmpfs /mnt: uid 0, so bwrap makes no second user"
  echo "    namespace and the capabilities count for the mount and network namespaces; --tmpfs /mnt is a mount of the same user namespace,"
  echo "    not locked. Attempts 6 s apart (the kernel rate-limits audit lines)."
  run $D $V --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL /bin/sh -c "$BL calls > /dev/null; echo \"[blocco calls exit \$?]\"; sleep 6; ip link add pk0 type dummy; echo \"[ip link add: exit \$?]\"; sleep 6; mount -t tmpfs none /mnt; echo \"[mount -t tmpfs: exit \$?]\"; sleep 6; umount /mnt; echo \"[umount /mnt: exit \$?]\"; sleep 6; $M /mnt; echo \"[mnt2 exit \$?]\""
  klog
  ;;
f5)
  echo "=== the program mounted over /usr/bin/bwrap inside the view and run there (--uid 0 --gid 0 --cap-add ALL: every capability of the"
  echo "    user namespace that owns the mount and network namespaces)"
  run $D $V --ro-bind $BL /usr/bin/bwrap --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL /usr/bin/bwrap all
  sleep 6
  echo "=== the same program by its own path, for comparison"
  run $D $V --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL $BL all
  sleep 6
  echo "=== from inside the view: /usr/bin/bwrap (the program) started by a shell that already runs in panpak-inner"
  run $D $V --ro-bind $BL /usr/bin/bwrap --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL /bin/sh -c 'printf "shell: "; cat /proc/self/attr/apparmor/current; /usr/bin/bwrap caps'
  klog
  ;;
f8)
  echo "=== LD_PRELOAD of a harmless library when the door is called"
  echo "\$ LD_PRELOAD=$B/bin/preload.so $D $V --unshare-user /bin/sh -c 'echo child LD_PRELOAD=[\${LD_PRELOAD-unset}]'"
  LD_PRELOAD=$B/bin/preload.so $D $V --unshare-user /bin/sh -c 'echo "child LD_PRELOAD=[${LD_PRELOAD-unset}]"'; echo "[exit $?]"
  echo "=== control: the same with /usr/bin/bwrap"
  echo "\$ LD_PRELOAD=$B/bin/preload.so /usr/bin/bwrap $V --unshare-user /bin/sh -c 'echo child LD_PRELOAD=[\${LD_PRELOAD-unset}]'"
  LD_PRELOAD=$B/bin/preload.so /usr/bin/bwrap $V --unshare-user /bin/sh -c 'echo "child LD_PRELOAD=[${LD_PRELOAD-unset}]"'; echo "[exit $?]"
  klog
  ;;
f6)
  echo "=== /usr/bin/bwrap run directly"
  /usr/bin/bwrap $V /bin/sh -c 'printf "child: "; cat /proc/self/attr/apparmor/current' &
  P=$!; sleep 0.3; echo "bwrap $P: $(cat /proc/$P/attr/apparmor/current 2>&1)"; wait $P; echo "[exit $?]"
  run /usr/bin/bwrap $V --unshare-user --unshare-net /bin/sh -c 'printf "child: "; cat /proc/self/attr/apparmor/current; unshare -Ur true; echo "[unshare -Ur in the child: exit $?]"'
  klog
  ;;
ptrace)
  echo "=== deny capability sys_ptrace: the read of a non-dumpable process (uid 0 in the user namespace, so the /proc file is its own), without the rule, with allow, with the profile as given"
  for f in panpak-door-ptrace-none panpak-door-ptrace-allow panpak-door; do
    echo "--- profile file $f"
    bash $B/profilo-door.sh $B/apparmor/$f | grep -v '^+ sudo install\|^-rw\|^-rwx\|^/usr\|sha256\|^[0-9a-f]\{64\}'
    sleep 6
    $D $V --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL $BL ptrace 2>&1 | grep -v '^  uid\|NoNewPrivs\|Seccomp'
  done
  klog
  ;;
f10)
  for v in default k68; do
    echo "=== bubblewrap main ($v) bind-mounted over /usr/bin/bwrap in a private mount namespace (sudo unshare -m), then the normal user (setpriv)"
    echo "\$ sudo unshare -m --propagation private sh -c 'mount --bind $B/bin/bwrap-main-$v /usr/bin/bwrap && exec setpriv --reuid=user --regid=user --init-groups bash $B/f10-inner.sh $v'"
    sudo -n unshare -m --propagation private sh -c "mount --bind $B/bin/bwrap-main-$v /usr/bin/bwrap && exec setpriv --reuid=user --regid=user --init-groups env HOME=/home/user bash $B/f10-inner.sh $v"
    echo "[exit $?]"
  done
  klog
  ;;
boot)
  echo "=== after the reboot, before any start of an app"
  run uptime
  for d in /sys/kernel/security/apparmor/policy/profiles/panpak-*; do echo "loaded: $(cat $d/name) ($(cat $d/mode))"; done
  run systemctl show apparmor.service -p ActiveEnterTimestamp -p Result
  run journalctl -b --no-pager -o short-iso -u apparmor.service
  echo "\$ journalctl -b -k -g 'profile_load.*panpak'"; journalctl -b -k --no-pager -o short-iso -g 'name="panpak-' | sed -E 's/audit\([0-9.:]+\): //' | cut -c1-200
  run loginctl show-user user -p Timestamp
  ;;
*) echo "unknown step $1"; exit 2;;
esac
