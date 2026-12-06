#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# glibc family, gconv as a folder mount: the gconv folder of the family is bound read-only over the path compiled in the libc of the family
# (/usr/lib/x86_64-linux-gnu/gconv for a Debian family), and created in the view where the system does not have it. No GCONV_PATH.
# Runs in the Ubuntu 24.04 toolbox (the path exists) and on the Fedora host of VM A (the path does not exist). Local file, not in the repository.
# Usage: gconvb.sh [step ...]   steps: prep check cost (default: all)
set -u
export LC_ALL=C
B=$HOME/panpak-bench/glibc; FAM=$B/d14; T=$B/t; TREE=$B/apptree; OUT=$B/gbout; CACHE=$OUT/ld.so.cache
SYSLIBC=$(realpath /lib64/libc.so.6 2>/dev/null || realpath /usr/lib/x86_64-linux-gnu/libc.so.6); LIBDIR=$(dirname "$SYSLIBC")
STEPS=${*:-prep check cost}
run() { echo "\$ $*"; "$@"; echo "[rc=$?]"; }
VIEW=(bwrap --unshare-user --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin --symlink usr/sbin /sbin
      --ro-bind /etc /etc --proc /proc --dev /dev --tmpfs /tmp --ro-bind "$B" "$B" --ro-bind "$TREE" /t)
S2=(--ro-bind "$TREE/glibc/ld-linux-x86-64.so.2" /lib64/ld-linux-x86-64.so.2 --ro-bind "$CACHE" /etc/ld.so.cache)
FAMGC=$(grep -a -o '/usr/lib[a-z0-9_/-]*/gconv' "$FAM/lib/libc.so.6" | sort -u | head -1)
# The nearest folder of the compiled path that the system has, and what is missing below it.
ANC=$FAMGC; while [ ! -d "$ANC" ]; do ANC=$(dirname "$ANC"); done
echo "== facts $(date -Is)"; grep -E '^(NAME|VERSION_ID)=' /etc/os-release | tr '\n' ' '; echo; ldd --version | head -1; uname -r; bwrap --version; cat /proc/loadavg
echo "system libc: $SYSLIBC (folder $LIBDIR); gconv path compiled in the family libc: $FAMGC; on this system: $([ -d "$FAMGC" ] && echo exists || echo "missing; nearest folder $ANC ($(ls -A "$ANC" | wc -l) entries)")"
echo "system gconv folder: $(ls -d /usr/lib64/gconv /usr/lib/x86_64-linux-gnu/gconv /usr/lib/gconv 2>/dev/null | tr '\n' ' ')"
# The ways to put the family gconv at FAMGC.
if [ -d "$FAMGC" ]; then
  declare -A WAYS=([bind]="--ro-bind $TREE/glibc/gconv $FAMGC")
else
  LAYER=$B/layer; rm -rf "$LAYER"; mkdir -p "$LAYER${FAMGC#$ANC}"
  OV="--overlay-src $ANC --overlay-src $LAYER --ro-overlay $ANC --ro-bind $TREE/glibc/gconv $FAMGC"
  TB="--tmpfs $ANC"
  for e in "$ANC"/* "$ANC"/.[!.]*; do [ -e "$e" ] || [ -L "$e" ] || continue
    if [ -L "$e" ]; then TB+=" --symlink $(readlink "$e") $e"; else TB+=" --ro-bind $e $e"; fi
  done
  d=$ANC; for p in $(echo "${FAMGC#$ANC/}" | tr / ' '); do d=$d/$p; TB+=" --dir $d"; done
  TB+=" --ro-bind $TREE/glibc/gconv $FAMGC --remount-ro $ANC"
  declare -A WAYS=([overlay]="$OV" [tmpfs-binds]="$TB")
  echo "tmpfs-binds: $(echo "$TB" | grep -o -- '--ro-bind\|--symlink' | wc -l) binds and links"
fi
for s in $STEPS; do case $s in
prep)
  echo; echo "== prep: tree with the family; the cache made in the sandbox by the ldconfig of the family"
  rm -rf "$TREE" "$OUT"; mkdir -p "$TREE/glibc/sbin" "$OUT"
  cp -a "$FAM"/lib/. "$TREE/glibc/"; cp -a "$FAM/gconv-full" "$TREE/glibc/gconv"; cp -a "$FAM/ldconfig" "$TREE/glibc/sbin/ldconfig"; cp -a "$T" "$TREE/t"
  # The folder of the system libraries is named: the trusted folders compiled in a Debian ldconfig are not those of Fedora.
  printf '%s\n' /t/glibc 'include /etc/ld.so.conf.d/*.conf' "$LIBDIR" > "$OUT/ld.so.conf"; cat "$OUT/ld.so.conf"
  run "${VIEW[@]}" --unshare-pid --unshare-net --unshare-ipc --unshare-uts --cap-drop ALL --new-session --die-with-parent --bind "$OUT" /out \
      -- /t/glibc/sbin/ldconfig -X -C /out/ld.so.cache -f /out/ld.so.conf
  echo "cache $(stat -c %s "$CACHE") bytes; $("${VIEW[@]}" "${S2[@]}" -- /t/glibc/sbin/ldconfig -p -C /etc/ld.so.cache | head -1)"
  "${VIEW[@]}" "${S2[@]}" -- /t/glibc/sbin/ldconfig -p -C /etc/ld.so.cache | grep -E '\blibc\.so\.6 '
  ;;
check)
  for w in "${!WAYS[@]}"; do read -r -a M <<< "${WAYS[$w]}"
    echo; echo "== check, way: $w"
    for g in unset "/t/glibc/gconv" "$(ls -d /usr/lib64/gconv /usr/lib/x86_64-linux-gnu/gconv 2>/dev/null | head -1)"; do
      if [ "$g" = unset ]; then E=(env -u GCONV_PATH); else E=(env GCONV_PATH=$g); fi
      echo "-- GCONV_PATH=$g"
      run "${E[@]}" "${VIEW[@]}" "${S2[@]}" "${M[@]}" -- /t/t
      echo "   modules loaded (LD_DEBUG=files):"
      "${E[@]}" "${VIEW[@]}" "${S2[@]}" "${M[@]}" --setenv LD_DEBUG files -- /t/t 2>&1 >/dev/null | grep -o 'file=[^ ]*gconv[^ ]*' | sort -u | sed 's/^/     /'
      if command -v strace >/dev/null; then
        "${E[@]}" strace -f -qq -e trace=openat -o "$B/s.log" "${VIEW[@]}" "${S2[@]}" "${M[@]}" -- /t/t >/dev/null
        echo "   gconv lists and modules opened (strace, without ENOENT):"
        grep -E 'gconv' "$B/s.log" | grep -v -E 'ENOENT|newroot' | sed -E 's/^[0-9]+ +openat\(AT_FDCWD, "([^"]*)".*/\1/' | sort -u | sed 's/^/     /'
      fi
    done
    echo "-- what is at $FAMGC in the view: $("${VIEW[@]}" "${S2[@]}" "${M[@]}" -- ls -A "$FAMGC" | wc -l) entries; ISO8859-1.so"
    echo "   view   $("${VIEW[@]}" "${S2[@]}" "${M[@]}" -- sha256sum "$FAMGC/ISO8859-1.so" | cut -c1-16)  family $(sha256sum "$TREE/glibc/gconv/ISO8859-1.so" | cut -c1-16)  system $(sha256sum "$LIBDIR/gconv/ISO8859-1.so" 2>/dev/null | cut -c1-16)"
    echo "-- a program of the system that the view still sees under $ANC: $("${VIEW[@]}" "${M[@]}" -- ls "$ANC" | wc -l) entries (host $(ls "$ANC" | wc -l))"
    if python3 -c 'import gi' 2>/dev/null; then
      run env -u GCONV_PATH "${VIEW[@]}" "${S2[@]}" "${M[@]}" -- python3 -c '
from gi.repository import GLib
for enc, b in (("ISO-8859-1", b"\xe8"), ("SHIFT_JIS", b"\x82\xa0"), ("EUC-KR", b"\xb0\xa1"), ("GB18030", b"\xb0\xa1")):
    print("g_convert", enc, GLib.convert(b, "UTF-8", enc)[0].decode())'
    fi
  done
  ;;
cost)
  echo; echo "== cost: /t/t is not used; the program is /bin/true of the view, 30 starts per case after 5 warm-ups, alternated, 3 rounds. Load: $(cat /proc/loadavg)"
  SEP=$'\x1f'; export S2F=$(IFS=$SEP; echo "${S2[*]}"); NAMES=""
  for w in "${!WAYS[@]}"; do read -r -a M <<< "${WAYS[$w]}"; export "W_${w//-/_}=$(IFS=$SEP; echo "${S2[*]}${SEP}${M[*]}")"; NAMES+=" $w"; done
  for round in 1 2 3; do echo "-- round $round"
  NAMES=$NAMES python3 - "${VIEW[@]}" -- /bin/true <<'PY'
import os, subprocess, sys, time, statistics as st
a = sys.argv[1:]; k = a.index("--")
sp = lambda n: os.environ[n].split("\x1f")
cases = [("0 mounts", []), ("2 mounts", sp("S2F"))] + [("3 mounts, " + w, sp("W_" + w.replace("-", "_"))) for w in os.environ["NAMES"].split()]
r = {}
for i in range(35):
    for name, extra in cases:
        t = time.perf_counter(); p = subprocess.run(a[:k] + extra + a[k:]); d = (time.perf_counter() - t) * 1000
        assert p.returncode == 0, name
        if i >= 5: r.setdefault(name, []).append(d)
base = st.median(r["0 mounts"]); two = st.median(r["2 mounts"])
for n, v in r.items():
    print(f"{n:28s}: median {st.median(v):6.2f} ms stdev {st.stdev(v):5.2f} (n={len(v)}) vs 0: {st.median(v) - base:+.2f} ms, vs 2 mounts: {st.median(v) - two:+.2f} ms")
PY
  done; echo "load after: $(cat /proc/loadavg)"
  ;;
esac; done
echo; echo "== end $(date -Is)"
