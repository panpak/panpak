#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# The window of the Panpak app (gui/) on a display of its own: a headless Sway, with nothing of the session of the person. It needs GTK 4.14, libadwaita 1.5 and
# their development files, sway, dbus-daemon and python3. Two tests of gui/src/window_tests.rs: `every_page` reads the pages
# through their widgets, with a `panpak` made of the examples of conformance/json; the other one clicks on what is announced to a screen reader.
set -euo pipefail
cd "$(dirname "$0")/../gui"
for t in sway cargo dbus-run-session dbus-daemon python3; do command -v "$t" >/dev/null || { echo "window.sh: $t is missing" >&2; exit 1; }; done
# Built with the environment of who runs it; only the test itself runs in the one below.
bin=$(cargo test --locked --no-run --message-format=json | python3 -Ic 'import json, sys
for l in sys.stdin:
    d = json.loads(l)
    if d.get("executable") and d.get("profile", {}).get("test"):
        print(d["executable"])')
[ -x "$bin" ] || { echo "window.sh: no test program" >&2; exit 1; }
dir=$(mktemp -d /tmp/panpak-window.XXXXXX)
chmod 700 "$dir"
sway_pid=
bus_pid=
trap 'exec 4>&-; [ -z "$sway_pid" ] || kill "$sway_pid" 2>/dev/null || true; [ -z "$bus_pid" ] || kill "$bus_pid" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$dir"' EXIT
printf 'output HEADLESS-1 resolution 1000x800\ndefault_border none\nfor_window [app_id=".*"] floating enable\n' >"$dir/config"
# A bus that starts no service: nothing of the desktop (portals, their folders) comes to life for the test.
cat >"$dir/bus.conf" <<BUS
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:dir=$dir</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
BUS
clean=(env -i PATH="$PATH" HOME="$dir" XDG_RUNTIME_DIR="$dir" LC_ALL=C.UTF-8 TMPDIR="$dir")
"${clean[@]}" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1 sway -c "$dir/config" >"$dir/sway.log" 2>&1 &
sway_pid=$!
display=
for _ in $(seq 100); do
  for s in "$dir"/wayland-?; do if [ -S "$s" ]; then display=${s##*/}; fi; done
  [ -z "$display" ] || break
  sleep 0.1
done
[ -n "$display" ] || { echo "window.sh: sway did not start" >&2; cat "$dir/sway.log" >&2; exit 1; }
# Once in English, and once in Italian in the narrowest window. (GTK says that it does not know the locale where Italian is not installed: the texts are ours.)
for how in "LC_ALL=C.UTF-8" "LC_ALL=it_IT.UTF-8 PANPAK_TEST_NARROW=1"; do
  # shellcheck disable=SC2086 # the variables are words
  "${clean[@]}" $how WAYLAND_DISPLAY="$display" ${PANPAK_TEST_PICTURES:+PANPAK_TEST_PICTURES="$PANPAK_TEST_PICTURES"} ${FONTCONFIG_FILE:+FONTCONFIG_FILE="$FONTCONFIG_FILE"} GDK_BACKEND=wayland GSK_RENDERER=cairo GSETTINGS_BACKEND=memory \
    timeout 120 dbus-run-session --config-file="$dir/bus.conf" -- "$bin" --ignored --exact window_tests::every_page --nocapture
  echo "window ($how) PASS"
done
# What a screen reader is told, with clicks of the compositor: without the bus of the screen readers, and with one (a bus where the test listens).
ipc=
for s in "$dir"/sway-ipc.*.sock; do ipc=$s; done
mkfifo "$dir/pointer" "$dir/address"
# The pointer stays as long as this script has its input open.
XDG_RUNTIME_DIR="$dir" WAYLAND_DISPLAY="$display" python3 -I ../tests/virtual_pointer.py <"$dir/pointer" >"$dir/pointer.log" 2>&1 &
exec 4>"$dir/pointer"
for _ in $(seq 50); do ! grep -q ready "$dir/pointer.log" || break; sleep 0.1; done
grep -q ready "$dir/pointer.log" || { echo "window.sh: no pointer" >&2; cat "$dir/pointer.log" >&2; exit 1; }
dbus-daemon --config-file="$dir/bus.conf" --nofork --print-address=3 3>"$dir/address" 2>>"$dir/sway.log" &
bus_pid=$!
read -r address <"$dir/address" || { echo "window.sh: no bus" >&2; cat "$dir/sway.log" >&2; exit 1; }
for a11y in "" "AT_SPI_BUS_ADDRESS=$address"; do
  # shellcheck disable=SC2086 # nothing, or a variable
  "${clean[@]}" LC_ALL=C.UTF-8 $a11y SWAYSOCK="$ipc" WAYLAND_DISPLAY="$display" GDK_BACKEND=wayland GSK_RENDERER=cairo GSETTINGS_BACKEND=memory \
    timeout 60 dbus-run-session --config-file="$dir/bus.conf" -- "$bin" --ignored --exact window_tests::what_is_announced_is_heard_and_ends_nothing --nocapture
  echo "announcements ($([ -n "$a11y" ] && echo with || echo without) the bus of the screen readers) PASS"
done
