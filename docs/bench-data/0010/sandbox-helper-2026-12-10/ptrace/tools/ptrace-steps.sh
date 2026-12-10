#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# The tracer check of 2026-12-10 on a test VM, as the normal user (sudo only where written). Usage: ptrace.sh <step> [file]
#   load <profile file>  install the sandbox helper and the profile file as /etc/apparmor.d/panpak-sandbox-helper, load it
#   facts                the system facts that the check depends on
#   tracer-helper        the tracer on the sandbox helper (1 and 2 exec stops), from this shell (unconfined)
#   control-helper       the same with a confined tracer (profile test-tracer, loaded here and removed after)
#   f1 <files...>        apparmor_parser -Q -K --warn=all on each file
#   f2 | f5 | yama       the checks of steps.sh of the door round, with the new name
export LC_ALL=C
B=/home/user/panpak-bench/chiave
BL=$B/bin/blocco
TR=$B/bin/tracer
H=/usr/libexec/panpak/sandbox-helper
V="--ro-bind / / --proc /proc --dev /dev --tmpfs /tmp --tmpfs /mnt"
T0=$(date +%s); sleep 1
run() { echo "\$ $*"; "$@"; echo "[exit $?]"; }
klog() {
  sleep 1
  echo "=== kernel log (AppArmor, audit suppression) since the start of the step"
  journalctl -k --no-pager -o short-iso --since "@$T0" -g 'apparmor|suppressed' | sed -E 's/^.*audit\([0-9.:]+\): //' | cut -c1-300
}
show() {
  for d in /sys/kernel/security/apparmor/policy/profiles/panpak-*; do
    [ -e "$d" ] && echo "loaded: $(cat $d/name) ($(cat $d/mode)) [$(basename $d)]"
  done
}
helper_traces() {
  run $TR $H
  run $TR --stops 2 $H $V --unshare-user --unshare-pid --unshare-net /bin/true
}
case "$1" in
load)
  P=$2
  for c in \
    "install -d -o root -g root -m 0755 /usr/libexec/panpak" \
    "install -o root -g root -m 0755 $B/bin/sandbox-helper $H" \
    "install -o root -g root -m 0644 $P /etc/apparmor.d/panpak-sandbox-helper" \
    "apparmor_parser -r /etc/apparmor.d/panpak-sandbox-helper"; do
    echo "+ sudo $c"; sudo -n $c || { echo "[failed]"; exit 1; }
  done
  ls -l $H /etc/apparmor.d/panpak-sandbox-helper
  sha256sum $H /etc/apparmor.d/panpak-sandbox-helper
  show
  ;;
facts)
  run uname -r
  run sysctl kernel.apparmor_restrict_unprivileged_userns kernel.apparmor_restrict_unprivileged_unconfined kernel.yama.ptrace_scope
  run apparmor_parser -V
  echo "\$ cat /proc/self/attr/apparmor/current"; cat /proc/self/attr/apparmor/current
  echo "--- the shell of the session (parent of sshd is not the session; read the label of gnome-shell too)"
  for p in $(pgrep -u "$(id -u)" -x gnome-shell); do echo "gnome-shell $p: $(cat /proc/$p/attr/apparmor/current)"; done
  for d in /sys/kernel/security/apparmor/policy/profiles/bwrap.* /sys/kernel/security/apparmor/policy/profiles/unpriv_bwrap.*; do
    [ -e "$d" ] && echo "loaded: $(cat $d/name) ($(cat $d/mode))"
  done
  show
  run ls -l $H /usr/bin/bwrap $TR
  sha256sum $TR $B/bin/sandbox-helper
  ;;
tracer-helper)
  echo "=== an unconfined tracer (this shell): the sandbox helper only"
  helper_traces
  klog
  ;;
control-helper)
  echo "+ sudo apparmor_parser -r $B/apparmor/${TRACER_PROFILE:-test-tracer}"; sudo -n apparmor_parser -r $B/apparmor/${TRACER_PROFILE:-test-tracer}
  show
  echo "=== the confined tracer: its own label first, then the sandbox helper only"
  run $TR /usr/bin/cat /proc/self/attr/apparmor/current
  helper_traces
  echo "+ sudo apparmor_parser -R $B/apparmor/${TRACER_PROFILE:-test-tracer}"; sudo -n apparmor_parser -R $B/apparmor/${TRACER_PROFILE:-test-tracer}
  show
  klog
  ;;
f1)
  shift
  run apparmor_parser -V
  for f in "$@"; do
    run apparmor_parser -Q -K --warn=all $f
    echo "\$ apparmor_parser -Q -K -S $f | sha256sum (compiled form)"; apparmor_parser -Q -K -S $f | sha256sum
  done
  ;;
f2)
  echo "=== the sandbox helper with a child that prints its label and status, and the host reading the bwrap process meanwhile"
  $H $V --unshare-user --unshare-pid --unshare-net /bin/sh -c "printf 'child '; cat /proc/self/attr/apparmor/current; grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/self/status; sleep 4" &
  P=$!
  sleep 1.5
  echo "--- host: the process $P (the sandbox helper, now bwrap)"
  echo "exe: $(readlink /proc/$P/exe)"
  echo "label: $(cat /proc/$P/attr/apparmor/current)"
  grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/$P/status
  for c in $(cat /proc/$P/task/*/children); do
    echo "--- host: child $c ($(readlink /proc/$c/exe))"
    echo "label: $(cat /proc/$c/attr/apparmor/current)"
    grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/$c/status
  done
  wait $P; echo "[sandbox helper exit $?]"
  klog
  ;;
f5)
  echo "=== the program mounted over /usr/bin/bwrap inside the view and run there (--uid 0 --gid 0 --cap-add ALL)"
  run $H $V --ro-bind $BL /usr/bin/bwrap --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL /usr/bin/bwrap all
  sleep 6
  echo "=== from inside the view: /usr/bin/bwrap (the program) started by a shell that already runs in panpak-inner"
  run $H $V --ro-bind $BL /usr/bin/bwrap --unshare-user --uid 0 --gid 0 --unshare-net --cap-add ALL /bin/sh -c 'printf "shell: "; cat /proc/self/attr/apparmor/current; /usr/bin/bwrap caps'
  klog
  ;;
yama)
  echo "=== Yama inside the view of the sandbox helper and of /usr/bin/bwrap"
  run $H $V --unshare-user --unshare-pid --unshare-net /bin/cat /proc/sys/kernel/yama/ptrace_scope
  run /usr/bin/bwrap $V --unshare-user --unshare-pid --unshare-net /bin/cat /proc/sys/kernel/yama/ptrace_scope
  run cat /proc/sys/kernel/yama/ptrace_scope
  ;;
*) echo "unknown step $1"; exit 2;;
esac
